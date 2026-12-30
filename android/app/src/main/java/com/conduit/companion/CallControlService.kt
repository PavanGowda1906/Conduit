package com.conduit.companion

import android.os.Handler
import android.os.Looper
import android.telecom.Call
import android.telecom.CallAudioState
import android.telecom.InCallService

/**
 * The call itself, handed over by Android (12 and newer) while Conduit is allowed to manage ongoing calls, which only a
 * computer can allow, over adb. Used for mute, hold, the keypad and where the sound goes. The number and the name that
 * come with a call are never read here.
 */
@Suppress("DEPRECATION") // CallAudioState works on every version; its successor needs Android 14.
class CallControlService : InCallService(), CallLine {
    private val main = Handler(Looper.getMainLooper())

    /** Written on the main thread, read by all. */
    @Volatile
    private var now = CallControls.NONE

    private val watch = object : Call.Callback() {
        override fun onStateChanged(call: Call, state: Int) = look()
        override fun onDetailsChanged(call: Call, details: Call.Details) = look()
    }

    override fun onCallAdded(call: Call) {
        call.registerCallback(watch, main)
        look()
    }

    override fun onCallRemoved(call: Call) {
        call.unregisterCallback(watch)
        look()
    }

    override fun onCallAudioStateChanged(audioState: CallAudioState?) = look()

    override fun onDestroy() {
        if (current === this) current = null
        onChange?.invoke()
        super.onDestroy()
    }

    /** The one that is spoken in, else the one on hold. */
    private fun call(): Call? {
        val top = calls.filter { it.parent == null }
        return top.firstOrNull { it.state in TALKING } ?: top.firstOrNull { it.state == Call.STATE_HOLDING }
    }

    private fun look() {
        val call = call()
        val audio = callAudioState
        val isOnHold = call?.state == Call.STATE_HOLDING
        val routes = CallRoute.all(audio?.supportedRouteMask ?: 0)
        now = if (call == null) CallControls.NONE else CallControls(
            canMute = audio != null,
            canHold = isOnHold || (call.state == Call.STATE_ACTIVE && call.details.can(Call.Details.CAPABILITY_HOLD)),
            canKeypad = call.state == Call.STATE_ACTIVE || call.state == Call.STATE_DIALING,
            canRoute = routes.size > 1,
            isMuted = audio?.isMuted == true,
            isOnHold = isOnHold,
            route = audio?.let { CallRoute.of(it.route) },
            routes = routes,
        )
        current = if (call == null) null else this
        onChange?.invoke()
    }

    override fun controls() = now

    override fun run(command: CallCommand) {
        main.post {
            val call = call() ?: return@post
            when (command) {
                is CallCommand.Mute -> setMuted(command.on)
                is CallCommand.Hold -> if (command.on) call.hold() else call.unhold()
                is CallCommand.Route -> setAudioRoute(command.to.bit)
                is CallCommand.Key -> {
                    main.removeCallbacksAndMessages(TONE)
                    call.stopDtmfTone()
                    call.playDtmfTone(command.key)
                    main.postDelayed({ call.stopDtmfTone() }, TONE, TONE_MS)
                }
            }
        }
    }

    companion object {
        private val TALKING = setOf(Call.STATE_ACTIVE, Call.STATE_DIALING, Call.STATE_CONNECTING, Call.STATE_PULLING_CALL)
        private val TONE = Any()
        private const val TONE_MS = 160L

        /** The call that is up, if Android handed it over. */
        @Volatile
        var current: CallLine? = null
            private set

        @Volatile
        var onChange: (() -> Unit)? = null
    }
}
