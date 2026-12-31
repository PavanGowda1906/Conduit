package com.conduit.companion

import com.conduit.companion.ui.MacThemeStore

/** What the phone side can do for clipboard, telemetry, media / call control and ringing. Failures throw [DeviceException]. */
interface DeviceBackend {
    fun setClipText(text: String)
    fun getClipText(): String
    fun setClipImage(mime: String, bytes: ByteArray)
    fun getClipImage(): ClipImage
    fun telemetry(includeArtwork: Boolean): TelemetrySnapshot
    fun mediaControl(action: Int)
    fun callControl(action: Int)

    /** [CallControls.NONE] while no call is up. */
    fun callControls(): CallControls

    /** 409 when the call is over, or it can't do this. */
    fun callCommand(command: CallCommand)

    /** The people whose name or number fits; without text the favourites. */
    fun findContacts(text: String, limit: Int): ContactsFound

    /** The playing app's own controls; [PlayerState.NONE] when nothing plays. */
    fun player(): PlayerState

    /** 409 when another app than the command's plays by now, or it no longer offers this. */
    fun playerCommand(command: PlayerCommand)

    /** White PNG of a button the playing app shows right now. 409 for every other icon, 404 when it is no use as one. */
    fun playerIcon(packageName: String, icon: Int): ByteArray
    fun playerArtwork(maxEdgePx: Int): PlayerArtwork

    /** Returns the effective duration after clamping to `1_000..=30_000` ms. */
    fun ringStart(durationMs: Long): Long
    fun ringStop()

    /** Material You palette; [PhoneTheme.UNAVAILABLE] below Android 12 or without a theme source. */
    fun theme(): PhoneTheme = PhoneTheme.UNAVAILABLE

    /** The Mac's palette, so the companion UI can match it. */
    fun setMacTheme(theme: MacTheme) = Unit

    /** No device features wired (tests, or before the service created them). */
    object Unavailable : DeviceBackend {
        private fun unavailable(): Nothing = throw DeviceException(Rpc.STATUS_UNAVAILABLE, "unavailable")
        override fun setClipText(text: String) = unavailable()
        override fun getClipText(): String = unavailable()
        override fun setClipImage(mime: String, bytes: ByteArray) = unavailable()
        override fun getClipImage(): ClipImage = unavailable()
        override fun telemetry(includeArtwork: Boolean): TelemetrySnapshot = unavailable()
        override fun mediaControl(action: Int) = unavailable()
        override fun callControl(action: Int) = unavailable()
        override fun callControls(): CallControls = unavailable()
        override fun callCommand(command: CallCommand) = unavailable()
        override fun findContacts(text: String, limit: Int): ContactsFound = unavailable()
        override fun player(): PlayerState = unavailable()
        override fun playerCommand(command: PlayerCommand) = unavailable()
        override fun playerIcon(packageName: String, icon: Int): ByteArray = unavailable()
        override fun playerArtwork(maxEdgePx: Int): PlayerArtwork = unavailable()
        override fun ringStart(durationMs: Long): Long = unavailable()
        override fun ringStop() = unavailable()
    }
}

class DefaultDeviceBackend(
    private val clipboard: ClipboardBridge,
    private val telemetry: TelemetryBridge,
    private val contacts: ContactsBridge,
) : DeviceBackend {
    override fun setClipText(text: String) = clipboard.setText(text)
    override fun getClipText() = clipboard.getText()
    override fun setClipImage(mime: String, bytes: ByteArray) = clipboard.setImage(mime, bytes)
    override fun getClipImage() = clipboard.getImage()
    override fun telemetry(includeArtwork: Boolean) = telemetry.snapshot(includeArtwork)
    override fun mediaControl(action: Int) = telemetry.media.control(action)
    override fun player() = telemetry.player()
    override fun playerCommand(command: PlayerCommand) = telemetry.media.command(command)
    override fun playerIcon(packageName: String, icon: Int) = telemetry.media.icon(packageName, icon)
    override fun playerArtwork(maxEdgePx: Int) = telemetry.media.artwork(maxEdgePx)

    override fun callControl(action: Int) = when (action) {
        DeviceCodec.CALL_ANSWER -> telemetry.call.answer()
        DeviceCodec.CALL_END -> telemetry.call.end()
        else -> throw ProtocolException("unknown call action")
    }

    override fun callControls() = telemetry.callControls.controls()
    override fun callCommand(command: CallCommand) = telemetry.callControls.run(command)

    override fun findContacts(text: String, limit: Int) = contacts.find(text, limit)

    override fun ringStart(durationMs: Long) = telemetry.ring.start(durationMs)
    override fun ringStop() {
        telemetry.ring.stop()
    }

    override fun theme() = telemetry.theme.current()

    override fun setMacTheme(theme: MacTheme) = MacThemeStore.update(theme)
}
