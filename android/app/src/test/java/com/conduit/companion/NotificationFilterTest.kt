package com.conduit.companion

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NotificationFilterTest {
    private val own = "com.conduit.companion"
    private val serviceId = CompanionService.NOTIFICATION_ID

    private fun relay(pkg: String, id: Int, flags: Int, key: String = "0|$pkg|$id|null|1") =
        NotificationFilter.shouldRelay(key, pkg, id, flags, own, serviceId)

    @Test
    fun dropsGroupSummaries() {
        assertFalse(relay("com.whatsapp", 5, NotificationFilter.FLAG_GROUP_SUMMARY))
        assertFalse(relay("com.whatsapp", 5, NotificationFilter.FLAG_GROUP_SUMMARY or NotificationFilter.FLAG_ONGOING_EVENT))
        assertTrue(relay("com.whatsapp", 5, 0))
    }

    @Test
    fun dropsOwnServiceRowOnly() {
        assertFalse(relay(own, serviceId, NotificationFilter.FLAG_ONGOING_EVENT))
        assertFalse(relay(own, serviceId, 0))
        assertFalse(relay(own, 99, NotificationFilter.FLAG_ONGOING_EVENT))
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
    fun constantsMatchAndroid() {
        assertTrue(NotificationFilter.FLAG_GROUP_SUMMARY == android.app.Notification.FLAG_GROUP_SUMMARY)
        assertTrue(NotificationFilter.FLAG_ONGOING_EVENT == android.app.Notification.FLAG_ONGOING_EVENT)
        assertTrue(NotificationFilter.VISIBILITY_SECRET == android.app.Notification.VISIBILITY_SECRET)
        assertTrue(NotificationFilter.VISIBILITY_PRIVATE == android.app.Notification.VISIBILITY_PRIVATE)
    }
}
