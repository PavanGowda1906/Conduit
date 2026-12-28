package com.conduit.companion

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattServer
import android.bluetooth.BluetoothGattServerCallback
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.bluetooth.le.BluetoothLeAdvertiser
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelUuid
import android.util.Log
import androidx.core.content.ContextCompat
import java.security.SecureRandom
import java.util.Arrays
import java.util.UUID

/**
 * Nearby link over Bluetooth LE, phone side (anywhere-link plan, Phase 1), the private version of
 * vivo Office Kit's "BLE hands the Mac the phone's IP". While Wireless Mode is on and the phone
 * is paired:
 *
 * - **Advert:** service data under Conduit's service UUID, `version | token`, a token that rotates
 *   every 15 minutes and only the paired Mac can recognise ([BleKeys.token]); the scan response
 *   lists the UUID. No device name, no stable identifier (Android also rotates the address).
 * - **GATT:** one characteristic. The Mac writes a fresh challenge, then reads the phone's
 *   current LAN addresses sealed with the pairing key and bound to that challenge. A stranger
 *   can do the same and gets ciphertext.
 *
 * Bluetooth carries only this bootstrap, never content; the Mac still has to pass the v3
 * handshake on one of the addresses. Needs "Nearby devices" (BLUETOOTH_ADVERTISE +
 * BLUETOOTH_CONNECT) on Android 12+; without it, or with Bluetooth off, it stays idle and
 * starts by itself once both are there. All Bluetooth calls run on the main thread.
 */
class BleBeacon(
    context: Context,
    /** The paired 32-byte session secret, or null when not paired. The caller's copy is wiped. */
    private val loadSecret: () -> ByteArray?,
    /** The addresses the LAN listener answers on right now. */
    private val candidates: () -> List<BleCandidate>,
    /** [BleKeys.derive] for the paired beacon; [BleKeys.deriveForPairing] during a QR pairing. */
    private val deriveKeys: (ByteArray) -> BleKeys = BleKeys::derive,
) {
    private val ctx = context.applicationContext
    private val handler = Handler(Looper.getMainLooper())
    private val random = SecureRandom()
    private val manager: BluetoothManager? = ctx.getSystemService(BluetoothManager::class.java)

    private var wanted = false
    private var keys: BleKeys? = null
    private var advertiser: BluetoothLeAdvertiser? = null
    private var advertCallback: AdvertiseCallback? = null
    private var gattServer: BluetoothGattServer? = null
    /** Sealed answers by device address, for the long read that follows a challenge. */
    private val answers = HashMap<String, ByteArray>()
    private var stateReceiver: BroadcastReceiver? = null
    /** The slot the running advert's token belongs to. */
    private var advertisedSlot = -1L

    private val rotate = Runnable { if (wanted) restartAdvert() }

    /** Listener on the LAN ([enabled]) or not: the beacon follows it. Callable from any thread. */
    fun sync(enabled: Boolean) {
        handler.post {
            wanted = enabled
            if (enabled) start() else stopNow()
        }
    }

    /**
     * The rotation timer does not run while the CPU sleeps: on screen-on, restart the advert if
     * its slot has passed. Callable from any thread.
     */
    fun rotateIfDue() {
        handler.post {
            if (wanted && advertCallback != null && advertisedSlot != BleWire.slot(System.currentTimeMillis() / 1000)) {
                restartAdvert()
            }
        }
    }

    /** Stop and forget the keys (unpair, new pairing, service stop). Callable from any thread. */
    fun stop() {
        handler.post {
            wanted = false
            stopNow()
        }
    }

    private fun permitted(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return true
        return granted(ctx, Manifest.permission.BLUETOOTH_ADVERTISE) && granted(ctx, Manifest.permission.BLUETOOTH_CONNECT)
    }

    private fun adapter(): BluetoothAdapter? = manager?.adapter

    @SuppressLint("MissingPermission") // checked by permitted()
    private fun start() {
        watchBluetoothState()
        val adapter = adapter()
        if (!permitted() || adapter == null || !adapter.isEnabled) {
            stopRadio()
            return
        }
        if (keys == null) {
            val secret = loadSecret() ?: return
            keys = try {
                deriveKeys(secret)
            } catch (_: IllegalArgumentException) {
                null
            } finally {
                Arrays.fill(secret, 0)
            }
            keys ?: return
        }
        if (gattServer == null) openGattServer()
        if (advertCallback == null) restartAdvert()
    }

    @SuppressLint("MissingPermission")
    private fun openGattServer() {
        val server = runCatching { manager?.openGattServer(ctx, gattCallback) }.getOrNull() ?: return
        val service = BluetoothGattService(SERVICE_UUID, BluetoothGattService.SERVICE_TYPE_PRIMARY)
        service.addCharacteristic(
            BluetoothGattCharacteristic(
                CHAR_UUID,
                BluetoothGattCharacteristic.PROPERTY_READ or BluetoothGattCharacteristic.PROPERTY_WRITE,
                BluetoothGattCharacteristic.PERMISSION_READ or BluetoothGattCharacteristic.PERMISSION_WRITE,
            ),
        )
        if (runCatching { server.addService(service) }.getOrDefault(false)) {
            gattServer = server
        } else {
            runCatching { server.close() }
        }
    }

    /** (Re)starts the advert with the current slot's token, and schedules the next rotation. */
    @SuppressLint("MissingPermission")
    private fun restartAdvert() {
        handler.removeCallbacks(rotate)
        val k = keys ?: return
        val adv = adapter()?.takeIf { it.isEnabled }?.bluetoothLeAdvertiser ?: return
        advertCallback?.let { cb -> runCatching { adv.stopAdvertising(cb) } }
        val settings = AdvertiseSettings.Builder()
            // 250 ms interval. The big find-time win was moving the token into the advert (below);
            // LOW_POWER (1 s) with the token there is untested.
            .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_BALANCED)
            .setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_MEDIUM)
            .setConnectable(true)
            .setTimeout(0)
            .build()
        val uuid = ParcelUuid(SERVICE_UUID)
        val now = System.currentTimeMillis()
        advertisedSlot = BleWire.slot(now / 1000)
        // The token rides in the advert itself (flags 3 + service data 27 = 30 of 31 bytes): a
        // scan response reaches macOS only on some scan windows, which cost 36-56 s per find.
        val data = AdvertiseData.Builder()
            .addServiceData(uuid, BleWire.advertData(k, now / 1000))
            .setIncludeDeviceName(false)
            .setIncludeTxPowerLevel(false)
            .build()
        val response = AdvertiseData.Builder()
            .addServiceUuid(uuid)
            .setIncludeDeviceName(false)
            .setIncludeTxPowerLevel(false)
            .build()
        val cb = object : AdvertiseCallback() {
            override fun onStartFailure(errorCode: Int) {
                Log.i(TAG, "advert failed: $errorCode")
                if (advertCallback === this) advertCallback = null
            }
        }
        advertCallback = cb
        advertiser = adv
        if (runCatching { adv.startAdvertising(settings, data, response, cb) }.isFailure) advertCallback = null
        handler.postDelayed(rotate, BleBeaconTiming.untilNextSlotMs(now))
    }

    private val gattCallback = object : BluetoothGattServerCallback() {
        override fun onConnectionStateChange(device: BluetoothDevice, status: Int, newState: Int) {
            if (newState == BluetoothProfile.STATE_DISCONNECTED) {
                handler.post { answers.remove(device.address)?.let { Arrays.fill(it, 0) } }
            }
        }

        @SuppressLint("MissingPermission")
        override fun onCharacteristicWriteRequest(
            device: BluetoothDevice,
            requestId: Int,
            characteristic: BluetoothGattCharacteristic,
            preparedWrite: Boolean,
            responseNeeded: Boolean,
            offset: Int,
            value: ByteArray?,
        ) {
            handler.post {
                val ok = characteristic.uuid == CHAR_UUID && !preparedWrite && offset == 0 && value != null && answer(device, value)
                if (responseNeeded) {
                    val status = if (ok) BluetoothGatt.GATT_SUCCESS else BluetoothGatt.GATT_FAILURE
                    runCatching { gattServer?.sendResponse(device, requestId, status, 0, null) }
                }
            }
        }

        @SuppressLint("MissingPermission")
        override fun onCharacteristicReadRequest(
            device: BluetoothDevice,
            requestId: Int,
            offset: Int,
            characteristic: BluetoothGattCharacteristic,
        ) {
            handler.post {
                val slice = answers[device.address]?.let { BleBeaconTiming.readSlice(it, offset) }
                val status = if (slice != null) BluetoothGatt.GATT_SUCCESS else BluetoothGatt.GATT_INVALID_OFFSET
                runCatching { gattServer?.sendResponse(device, requestId, status, offset, slice) }
            }
        }
    }

    /** Seals the current addresses for this challenge. False for a malformed challenge. */
    private fun answer(device: BluetoothDevice, challenge: ByteArray): Boolean {
        val k = keys ?: return false
        val macNonce = try {
            BleWire.decodeChallenge(challenge)
        } catch (_: ProtocolException) {
            return false
        }
        val phoneNonce = ByteArray(BleWire.PHONE_NONCE_LEN).also(random::nextBytes)
        val sealed = runCatching { k.sealCandidates(macNonce, phoneNonce, candidates()) }.getOrNull() ?: return false
        if (answers.size >= MAX_PENDING && !answers.containsKey(device.address)) {
            answers.values.forEach { Arrays.fill(it, 0) }
            answers.clear()
        }
        answers.put(device.address, sealed)?.let { Arrays.fill(it, 0) }
        return true
    }

    @SuppressLint("MissingPermission")
    private fun stopRadio() {
        handler.removeCallbacks(rotate)
        advertCallback?.let { cb -> runCatching { advertiser?.stopAdvertising(cb) } }
        advertCallback = null
        advertiser = null
        gattServer?.let { runCatching { it.clearServices() }; runCatching { it.close() } }
        gattServer = null
        answers.values.forEach { Arrays.fill(it, 0) }
        answers.clear()
    }

    private fun stopNow() {
        stopRadio()
        keys?.close()
        keys = null
        stateReceiver?.let { runCatching { ctx.unregisterReceiver(it) } }
        stateReceiver = null
    }

    /** Bluetooth turned on or off: follow it while wanted. */
    private fun watchBluetoothState() {
        if (stateReceiver != null) return
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                if (!wanted) return
                when (intent?.getIntExtra(BluetoothAdapter.EXTRA_STATE, -1)) {
                    BluetoothAdapter.STATE_ON -> start()
                    BluetoothAdapter.STATE_TURNING_OFF, BluetoothAdapter.STATE_OFF -> stopRadio()
                }
            }
        }
        if (runCatching {
                ContextCompat.registerReceiver(
                    ctx, receiver, IntentFilter(BluetoothAdapter.ACTION_STATE_CHANGED), ContextCompat.RECEIVER_EXPORTED,
                )
            }.isSuccess
        ) {
            stateReceiver = receiver
        }
    }

    companion object {
        private const val TAG = "ConduitBle"
        private val SERVICE_UUID: UUID = UUID.fromString(BleWire.SERVICE_UUID)
        private val CHAR_UUID: UUID = UUID.fromString(BleWire.CANDIDATES_CHAR_UUID)
        /** Answers held at once (one per nearby central); more means someone is probing. */
        private const val MAX_PENDING = 4

        fun granted(context: Context, permission: String): Boolean =
            ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED

        /** "Nearby devices" is granted (always true before Android 12). */
        fun nearbyGranted(context: Context): Boolean =
            Build.VERSION.SDK_INT < Build.VERSION_CODES.S ||
                (granted(context, Manifest.permission.BLUETOOTH_ADVERTISE) && granted(context, Manifest.permission.BLUETOOTH_CONNECT))
    }
}

/** Pure timing and read helpers (unit-tested). */
object BleBeaconTiming {
    /** Milliseconds until one second past the next 15-minute slot boundary. */
    fun untilNextSlotMs(nowMs: Long): Long {
        val slotMs = BleWire.SLOT_SECONDS * 1000
        return slotMs - Math.floorMod(nowMs, slotMs) + 1000
    }

    /** The bytes a GATT read at [offset] returns, or null past the end (an invalid offset). */
    fun readSlice(answer: ByteArray, offset: Int): ByteArray? =
        if (offset < 0 || offset > answer.size) null else answer.copyOfRange(offset, answer.size)
}

/**
 * Reverse-dial QR pairing (plan 1.3): listen for the Mac and advertise this listener over
 * Bluetooth, sealed with keys from the scanned QR's one-time token, until the Mac dials in or the
 * window ends. Blocks; call off the main thread. [onListener] gets the listener so a cancel can
 * close it.
 */
object ReversePairing {
    /** Developer switch for live tests: `settings put global conduit_pair_force_reverse 1`. */
    fun forced(context: Context): Boolean =
        android.provider.Settings.Global.getInt(context.contentResolver, "conduit_pair_force_reverse", 0) == 1

    /** The forward dial failed because the Mac was not reachable, not because of a wrong QR. */
    fun unreachable(e: Throwable): Boolean =
        e is java.net.SocketTimeoutException || e is java.net.ConnectException ||
            e is java.net.NoRouteToHostException ||
            (e is ProtocolException && e.message?.contains("not on the same") == true)

    fun pair(
        context: Context,
        rawUri: String,
        deviceName: String,
        onListener: (ReversePairingListener?) -> Unit,
    ): PairedCredentials {
        val ctx = context.applicationContext
        val bluetoothOn = ctx.getSystemService(BluetoothManager::class.java)?.adapter?.isEnabled == true
        if (!BleBeacon.nearbyGranted(ctx) || !bluetoothOn) {
            throw ProtocolException(
                "your computer is on another network. Turn on Bluetooth and allow Nearby devices for Conduit, then scan again",
            )
        }
        val token = PairingUri.parse(rawUri).let { p -> p.token.copyOf().also { p.wipe() } }
        val listener = ReversePairingListener(rawUri, deviceName)
        onListener(listener)
        val beacon = BleBeacon(
            ctx,
            loadSecret = { token.copyOf() },
            candidates = { NetworkAddressHelper.lanReportIps().map { BleCandidate(it, listener.port) } },
            deriveKeys = BleKeys::deriveForPairing,
        )
        CompanionService.suspendPairedBeacon(true)
        beacon.sync(enabled = true)
        return try {
            listener.awaitPairing()
        } finally {
            beacon.stop()
            CompanionService.suspendPairedBeacon(false)
            listener.close()
            onListener(null)
            Arrays.fill(token, 0)
        }
    }
}
