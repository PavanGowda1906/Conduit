package com.conduit.companion

import android.app.AppOpsManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.Process
import androidx.core.content.ContextCompat

/** Where a call is heard. The bits are Android's own (`CallAudioState`). */
enum class CallRoute(val bit: Int) {
    Earpiece(1), Bluetooth(2), Headset(4), Speaker(8);

    companion object {
        fun of(bit: Int) = entries.firstOrNull { it.bit == bit }
        fun all(bits: Int) = entries.filterTo(mutableSetOf()) { bits and it.bit != 0 }
    }
}

/** What the computer may do with the call that is up, and how the call stands. Never a number or a name. */
data class CallControls(
    val canMute: Boolean = false,
    val canHold: Boolean = false,
    val canKeypad: Boolean = false,
    val canRoute: Boolean = false,
    /** This Android hands the call itself to an app the computer allowed over adb, and Conduit isn't allowed yet. */
    val needsAllowing: Boolean = false,
    val isMuted: Boolean = false,
    val isOnHold: Boolean = false,
    val route: CallRoute? = null,
    val routes: Set<CallRoute> = emptySet(),
) {
    fun offers(command: CallCommand) = when (command) {
        is CallCommand.Mute -> canMute
        is CallCommand.Hold -> canHold
        is CallCommand.Key -> canKeypad
        is CallCommand.Route -> canRoute && command.to in routes
    }

    companion object {
        val NONE = CallControls()
    }
}

sealed class CallCommand {
    data class Mute(val on: Boolean) : CallCommand()
    data class Hold(val on: Boolean) : CallCommand()
    data class Key(val key: Char) : CallCommand()
    data class Route(val to: CallRoute) : CallCommand()
}

/** `crates/conduit-protocol/src/calls.rs`. */
object CallCodec {
    const val METHOD_CONTROLS = "call.controls"
    const val METHOD_COMMAND = "call.command"
    const val TOPIC_CONTROLS = "telemetry.call_controls"

    fun encodeControls(c: CallControls): ByteArray {
        val can = listOf(c.canMute to 1, c.canHold to 2, c.canKeypad to 4, c.canRoute to 8).sumOf { (on, bit) -> if (on) bit else 0 }
        return WireWriter().u8(can).bool(c.needsAllowing).bool(c.isMuted).bool(c.isOnHold)
            .u8(c.route?.bit ?: 0).u8(c.routes.sumOf { it.bit }).bytes()
    }

    fun decodeCommand(body: ByteArray): CallCommand {
        val r = WireReader(body)
        val code = r.u8()
        val command = when (code) {
            0 -> CallCommand.Mute(r.bool())
            1 -> CallCommand.Hold(r.bool())
            2 -> r.u8().toChar().let { if (it in "0123456789*#") CallCommand.Key(it) else throw ProtocolException("not a key of a phone") }
            3 -> CallCommand.Route(CallRoute.of(r.u8()) ?: throw ProtocolException("unknown place"))
            else -> throw ProtocolException("unknown call command")
        }
        r.finish()
        return command
    }
}

/** A call and the ways to work it. */
interface CallLine {
    fun controls(): CallControls
    fun run(command: CallCommand)
}

/**
 * Chooses the way to the call: the call itself where Android hands it over ([CallControlService], Android 12 and newer
 * once allowed), else the phone's microphone and speaker, which any app may switch ([PhoneAudioLine]).
 */
class CallControlsBridge(
    private val audio: PhoneAudioLine,
    private val state: () -> CallState,
    /** Allowed to be handed the call; null: this Android doesn't do that. */
    private val isAllowed: () -> Boolean?,
    private val handedOver: () -> CallLine?,
    private val push: (CallControls) -> Unit,
) {
    private var last: CallControls? = null
    private var hasTalked = false
    private var wasHandedOver = false

    fun controls(): CallControls {
        if (state().phase != CallPhase.OffHook) return CallControls.NONE
        return handedOver()?.controls() ?: audio.controls().copy(needsAllowing = isAllowed() == false)
    }

    /** In order, on the push thread. */
    fun changed() {
        when (state().phase) {
            CallPhase.Idle -> {
                last = null
                audio.callIsOver(isCertain = hasTalked)
                hasTalked = false
                wasHandedOver = false
            }
            CallPhase.Ringing -> Unit
            CallPhase.OffHook -> {
                hasTalked = true
                val isHandedOver = handedOver() != null
                // Taken back: the call has just ended, and Android says so in a moment.
                if (wasHandedOver && !isHandedOver) return
                wasHandedOver = isHandedOver
                val next = controls()
                if (next != last) push(next)
                last = next
            }
        }
    }

    /** Conduit stops: what it silenced comes back now. */
    fun letGo() = audio.callIsOver(isCertain = true)

    fun run(command: CallCommand) {
        val s = state()
        if (!s.enabled || !s.permissionGranted) throw DeviceException(Rpc.STATUS_FORBIDDEN, "call awareness is off")
        if (!controls().offers(command)) throw DeviceException(Rpc.STATUS_CONFLICT, "the call can't do that")
        (handedOver() ?: audio).run(command)
    }

    companion object {
        /** The name of the app-op behind MANAGE_ONGOING_CALLS; its constant is not public. */
        private const val OP = "android:manage_ongoing_calls"

        fun isAllowed(context: Context): Boolean? {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return null
            val ops = context.getSystemService(AppOpsManager::class.java) ?: return null
            // A phone that took it out throws.
            return runCatching { ops.unsafeCheckOpNoThrow(OP, Process.myUid(), context.packageName) == AppOpsManager.MODE_ALLOWED }.getOrNull()
        }
    }
}

/** The phone's own microphone and speaker, as far as an ordinary app may switch them. */
interface PhoneAudio {
    var isMicrophoneMuted: Boolean
    var isSpeakerOn: Boolean

    /** Empty where an app can't move a call's sound: Android 12 and newer leave that to who has the call. */
    val routes: Set<CallRoute>

    /** A call is going on, whoever has it. */
    val isInCall: Boolean

    /** Kept on disk: what was switched off here must come back on after the call, whatever happens to the app. */
    var hasSilencedMicrophone: Boolean
}

class PhoneAudioLine(private val phone: PhoneAudio) : CallLine {
    private var hasMovedSound = false

    override fun controls(): CallControls {
        val routes = phone.routes
        return CallControls(
            canMute = true,
            canRoute = routes.size > 1,
            isMuted = phone.isMicrophoneMuted,
            route = if (routes.size < 2) null else if (phone.isSpeakerOn) CallRoute.Speaker else routes.first { it != CallRoute.Speaker },
            routes = routes,
        )
    }

    @Synchronized
    override fun run(command: CallCommand) {
        when (command) {
            is CallCommand.Mute -> {
                // First the note, then the deed.
                if (command.on) phone.hasSilencedMicrophone = true
                phone.isMicrophoneMuted = command.on
                if (!command.on) phone.hasSilencedMicrophone = false
            }
            is CallCommand.Route -> {
                phone.isSpeakerOn = command.to == CallRoute.Speaker
                hasMovedSound = phone.isSpeakerOn
            }
            is CallCommand.Hold, is CallCommand.Key -> Unit
        }
    }

    /**
     * Also asked at the start of the app, for a call that ended without it. Then it is not [isCertain]: a microphone
     * silenced in a call that still goes on stays silent.
     */
    @Synchronized
    fun callIsOver(isCertain: Boolean) {
        if (!isCertain && phone.isInCall) return
        if (phone.hasSilencedMicrophone) {
            phone.isMicrophoneMuted = false
            phone.hasSilencedMicrophone = false
        }
        if (hasMovedSound) phone.isSpeakerOn = false
        hasMovedSound = false
    }
}

class AndroidPhoneAudio(context: Context) : PhoneAudio {
    private val app = context.applicationContext
    private val audio = app.getSystemService(AudioManager::class.java)
    private val prefs = app.getSharedPreferences("conduit_prefs", Context.MODE_PRIVATE)

    override var isMicrophoneMuted: Boolean
        get() = audio.isMicrophoneMute
        set(v) {
            audio.isMicrophoneMute = v
        }

    @Suppress("DEPRECATION")
    override var isSpeakerOn: Boolean
        get() = audio.isSpeakerphoneOn
        set(v) {
            audio.isSpeakerphoneOn = v
        }

    override val routes: Set<CallRoute>
        get() {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) return emptySet()
            val kinds = audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS).map { it.type }
            val ear = when {
                kinds.any { it in WIRED } -> CallRoute.Headset
                AudioDeviceInfo.TYPE_BLUETOOTH_SCO in kinds -> CallRoute.Bluetooth
                AudioDeviceInfo.TYPE_BUILTIN_EARPIECE in kinds -> CallRoute.Earpiece
                else -> return emptySet()
            }
            return setOf(ear, CallRoute.Speaker)
        }

    override val isInCall get() = audio.mode == AudioManager.MODE_IN_CALL

    override var hasSilencedMicrophone: Boolean
        get() = prefs.getBoolean(KEY_SILENCED, false)
        set(v) {
            // At once: the app may be gone before a later write.
            if (v != hasSilencedMicrophone) prefs.edit().putBoolean(KEY_SILENCED, v).commit()
        }

    private companion object {
        const val KEY_SILENCED = "call_silenced_microphone"
        val WIRED = setOf(AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_USB_HEADSET)
    }
}

/** Tells when somebody else, the phone's own call page above all, mutes or switches the speaker. */
class PhoneAudioWatch(context: Context, private val onChange: () -> Unit) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private var isOn = false
    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = onChange()
    }

    fun set(on: Boolean) = main.post {
        if (on == isOn) return@post
        isOn = on
        if (on) {
            val changes = IntentFilter(AudioManager.ACTION_MICROPHONE_MUTE_CHANGED)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) changes.addAction(AudioManager.ACTION_SPEAKERPHONE_STATE_CHANGED)
            ContextCompat.registerReceiver(app, receiver, changes, ContextCompat.RECEIVER_EXPORTED)
        } else {
            runCatching { app.unregisterReceiver(receiver) }
        }
    }
}
