package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CallAlertTest {
    private val sent = mutableListOf<String>()
    private val learned = mutableListOf<Boolean>()
    private var lookups = 0
    private val alert = CallAlert(
        send = {
            sent += when (it) {
                is NotificationEvent.Added -> "added ${it.record.title}"
                is NotificationEvent.Updated -> "updated ${it.record.title}"
                is NotificationEvent.Removed -> "removed ${it.ref.key}"
                is NotificationEvent.ListenerState -> "listener"
            }
        },
        learn = learned::add,
    )

    private fun call(number: String?) = alert.call(number) {
        lookups++
        CallAlert.record(if (it == "5550142") "Ana" else it, "org.example.phone", "Phone", nowMs = 7)
    }

    @Test
    fun aCallIsAnAlertWhileItLasts() {
        call(null)
        assertTrue("Android first tells without the number", sent.isEmpty())
        call("5550142")
        assertEquals("Ana", alert.current?.title)
        call(null)
        call("5550142")
        assertEquals("told once, looked up once", listOf("added Ana") to 1, sent.toList() to lookups)
        alert.over(rang = true)
        assertNull(alert.current)
        assertEquals(listOf("added Ana", "removed ${CallAlert.KEY}"), sent)
        assertEquals("the phone kept it to itself", listOf(false), learned)
    }

    @Test
    fun aSecondCallTakesItsPlaceAndTheSameCallerCanCallAgain() {
        call("5550142")
        call("5550199")
        alert.over(rang = true)
        call("5550142")
        assertEquals(listOf("added Ana", "updated 5550199", "removed ${CallAlert.KEY}", "added Ana"), sent)
    }

    @Test
    fun thePhonesOwnAlertComesFirst() {
        call("5550142")
        alert.phoneSaid()
        assertNull(alert.current)
        call("5550199")
        assertEquals(listOf("added Ana", "removed ${CallAlert.KEY}"), sent)
        alert.over(rang = true)
        assertEquals("nothing left to take back, and the phone does say it", 2 to listOf(true), sent.size to learned.toList())
        call("5550142")
        assertEquals("the next call is judged anew", "added Ana", sent.last())
    }

    @Test
    fun aShortRingProvesNothing() {
        call("5550142")
        alert.over(rang = false)
        assertTrue(learned.isEmpty())
    }

    @Test
    fun turnedOffDuringACall() {
        call("5550142")
        alert.stop()
        alert.stop()
        assertEquals(listOf("added Ana", "removed ${CallAlert.KEY}"), sent)
        assertTrue(learned.isEmpty())
    }

    @Test
    fun whoHidesTheNumberStaysUnknown() {
        listOf("", " ", "-1", "-2", "unknown").forEach(::call)
        assertTrue(sent.isEmpty())
        assertEquals(0, lookups)
    }

    @Test
    fun itLooksLikeThePhonesOwn() {
        val r = CallAlert.record("Ana", "org.example.phone", "Phone", nowMs = 7)
        assertTrue(r.isCall && r.isOngoing)
        assertFalse(r.isSensitive || r.isAlerting)
        assertEquals("org.example.phone", r.packageName)
        assertTrue(r.actions.isEmpty())
    }

    @Test
    fun itIsOfferedOnlyWhereThePhoneDoesNotSayIt() {
        fun of(wanted: Boolean = false, log: Boolean = false, contacts: Boolean = false, says: Boolean? = null) =
            CallerLookup.of(wanted, log, contacts, says)
        assertEquals(CallerLookup.NotNeeded, of(says = true))
        assertEquals("before the first call nobody knows", CallerLookup.Off, of(says = null))
        assertEquals(CallerLookup.Off, of(says = false))
        assertEquals("Call logs was taken away again", CallerLookup.Off, of(wanted = true, contacts = true, says = false))
        assertEquals(CallerLookup.NumberOnly, of(wanted = true, log = true))
        assertEquals(CallerLookup.On, of(wanted = true, log = true, contacts = true))
        assertEquals("on, it can be turned off", CallerLookup.On, of(wanted = true, log = true, contacts = true, says = true))
    }
}
