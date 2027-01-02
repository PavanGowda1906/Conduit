package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NotificationFilterTest {
    private val own = "com.conduit.companion"
    private val serviceId = CompanionService.NOTIFICATION_ID

    private fun relay(pkg: String, id: Int, flags: Int, key: String = "0|$pkg|$id|null|1") =
        NotificationFilter.shouldRelay(key, pkg, flags, own)

    @Test
    fun dropsGroupSummaries() {
        assertFalse(relay("com.whatsapp", 5, NotificationFilter.FLAG_GROUP_SUMMARY))
        assertFalse(relay("com.whatsapp", 5, NotificationFilter.FLAG_GROUP_SUMMARY or NotificationFilter.FLAG_ONGOING_EVENT))
        assertTrue(relay("com.whatsapp", 5, 0))
    }

    @Test
    fun dropsEverythingOfConduitsOwn() {
        assertFalse(relay(own, serviceId, NotificationFilter.FLAG_ONGOING_EVENT))
        assertFalse(relay(own, serviceId, 0))
        assertFalse(relay(own, 99, NotificationFilter.FLAG_ONGOING_EVENT))
        // "Open link from your computer", "Tap to start the camera": the computer caused them.
        assertFalse(relay(own, 99, 0))
        // Other apps' ongoing rows are relayed (the Mac decides not to alert for them).
        assertTrue(relay("com.spotify.music", 1, NotificationFilter.FLAG_ONGOING_EVENT))
    }

    @Test
    fun dropsUnencodableIdentity() {
        assertFalse(relay("com.x.y", 1, 0, key = ""))
        assertFalse(relay("com.x.y", 1, 0, key = "k".repeat(NotificationCodec.MAX_KEY_LEN + 1)))
    }

    @Test
    fun sensitivity() {
        assertTrue(NotificationFilter.isSensitive(NotificationFilter.VISIBILITY_SECRET, false))
        assertTrue(NotificationFilter.isSensitive(NotificationFilter.VISIBILITY_SECRET, true))
        assertFalse(NotificationFilter.isSensitive(NotificationFilter.VISIBILITY_PRIVATE, false))
    }

    @Test
    fun privateRowWithPublicVersionIsNotSensitive() {
        // Shape of a WhatsApp chat row on the V2437 (vis=PRIVATE + publicVersion): must reach the Mac.
        assertFalse(NotificationFilter.isSensitive(NotificationFilter.VISIBILITY_PRIVATE, true))
        assertFalse(NotificationFilter.isSensitive(1 /* VISIBILITY_PUBLIC */, true))
    }

    @Test
    fun foregroundServiceRowsCountAsOngoing() {
        assertTrue(NotificationFilter.isOngoing(NotificationFilter.FLAG_ONGOING_EVENT))
        // WhatsApp's service row on the V2437: NO_CLEAR | FOREGROUND_SERVICE (0x60), no ONGOING_EVENT.
        assertTrue(NotificationFilter.isOngoing(0x60))
        assertFalse(NotificationFilter.isOngoing(0x10 /* AUTO_CANCEL */))
        assertFalse(NotificationFilter.isOngoing(0))
    }

    @Test
    fun lowImportanceRowsAreSilent() {
        // "USB debugging on" (android, importance 2), F-Droid's service row, SimpMusic's player.
        assertTrue(NotificationFilter.isSilent(2, null, null, false))
        assertTrue(NotificationFilter.isSilent(2, "status", null, false))
        assertTrue(NotificationFilter.isSilent(1, "transport", "android.app.Notification\$MediaStyle", false))
        assertTrue(NotificationFilter.isSilent(0, null, null, false))
        // Default and high importance alert.
        assertFalse(NotificationFilter.isSilent(3, null, null, false))
        assertFalse(NotificationFilter.isSilent(4, null, null, false))
        // Unknown ranking is never silent.
        assertFalse(NotificationFilter.isSilent(NotificationFilter.IMPORTANCE_UNSPECIFIED, null, null, false))
    }

    @Test
    fun conversationsAreNeverSilent() {
        // WhatsApp chat rows on the V2437 dropped to importance 2 after posting; they must still alert.
        assertFalse(NotificationFilter.isSilent(2, null, "android.app.Notification\$MessagingStyle", false))
        assertFalse(NotificationFilter.isSilent(2, NotificationFilter.CATEGORY_MESSAGE, null, false))
        assertFalse(NotificationFilter.isSilent(1, NotificationFilter.CATEGORY_CALL, null, false))
        assertFalse(NotificationFilter.isSilent(2, null, null, true))
    }

    @Test
    fun constantsMatchAndroid() {
        assertTrue(NotificationFilter.FLAG_FOREGROUND_SERVICE == android.app.Notification.FLAG_FOREGROUND_SERVICE)
        assertTrue(NotificationFilter.IMPORTANCE_LOW == android.app.NotificationManager.IMPORTANCE_LOW)
        assertTrue(NotificationFilter.IMPORTANCE_UNSPECIFIED == android.app.NotificationManager.IMPORTANCE_UNSPECIFIED)
        assertTrue(NotificationFilter.CATEGORY_MESSAGE == android.app.Notification.CATEGORY_MESSAGE)
        assertTrue(NotificationFilter.CATEGORY_CALL == android.app.Notification.CATEGORY_CALL)
        assertTrue(NotificationFilter.FLAG_GROUP_SUMMARY == android.app.Notification.FLAG_GROUP_SUMMARY)
        assertTrue(NotificationFilter.FLAG_ONGOING_EVENT == android.app.Notification.FLAG_ONGOING_EVENT)
        assertTrue(NotificationFilter.VISIBILITY_SECRET == android.app.Notification.VISIBILITY_SECRET)
        assertTrue(NotificationFilter.VISIBILITY_PRIVATE == android.app.Notification.VISIBILITY_PRIVATE)
    }

    @Test
    fun alertOnceUpdatesAreNotAlerting() {
        assertTrue(NotificationFilter.isAlerting(0))
        assertTrue(NotificationFilter.isAlerting(NotificationFilter.FLAG_ONGOING_EVENT))
        assertFalse(NotificationFilter.isAlerting(NotificationFilter.FLAG_ONLY_ALERT_ONCE))
    }

    /** F-28: a poster's unloadable Parcelable must skip the row, not crash the listener. */
    @Test
    fun guardedSkipsRowsWhoseExtrasThrow() {
        assertNull(NotificationFilter.guarded<String> { throw IllegalStateException("bad parcel") })
        assertEquals("ok", NotificationFilter.guarded { "ok" })
    }

    @Test
    fun onlyThePhonesOwnRunningCallIsItsCall() {
        val call = NotificationFilter.CATEGORY_CALL
        assertTrue(NotificationFilter.isPhoneCall(call, isOngoing = true, fillsScreen = true, isPhoneApp = true))
        assertTrue(NotificationFilter.isPhoneCall(call, isOngoing = false, fillsScreen = true, isPhoneApp = true))
        assertFalse("a missed call", NotificationFilter.isPhoneCall(call, isOngoing = false, fillsScreen = false, isPhoneApp = true))
        assertFalse("a chat app's call", NotificationFilter.isPhoneCall(call, isOngoing = true, fillsScreen = true, isPhoneApp = false))
        assertFalse(NotificationFilter.isPhoneCall("missed_call", isOngoing = true, fillsScreen = false, isPhoneApp = true))
        assertFalse(NotificationFilter.isPhoneCall(null, isOngoing = true, fillsScreen = true, isPhoneApp = true))
    }
}
