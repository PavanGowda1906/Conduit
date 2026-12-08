package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NsdAdvertCoreTest {
    private class FakePort : NsdPort {
        val log = mutableListOf<String>()
        val live = mutableListOf<Any>()
        var next = 0

        override fun register(advert: NsdAdvert, events: NsdPort.Events): Any {
            val h = "h${next++}"
            log += "register:${advert.peerId}:$h"
            live += h
            return h
        }

        override fun unregister(handle: Any): Boolean {
            log += "unregister:$handle"
            return true
        }
    }

    private val a = NsdAdvert("peer-a", 27777)
    private val b = NsdAdvert("peer-b", 27777)

    @Test
    fun refreshWaitsForTheOldRecordToBeWithdrawn() {
        // R-62: re-registering before onServiceUnregistered collides with the old record.
        val port = FakePort()
        val core = NsdAdvertCore(port)
        core.sync(a)
        core.registered("h0")
        core.refresh(a)
        assertEquals(listOf("register:peer-a:h0", "unregister:h0"), port.log)
        core.unregistered("h0")
        assertEquals("register:peer-a:h1", port.log.last())
        assertEquals(a, core.current)
    }

    @Test
    fun aChangedAdvertWhileWithdrawingRegistersOnlyTheNewest() {
        val port = FakePort()
        val core = NsdAdvertCore(port)
        core.sync(a)
        core.sync(b) // withdraws a, b pending
        core.sync(a) // replaces the pending advert
        core.unregistered("h0")
        assertEquals(listOf("register:peer-a:h0", "unregister:h0", "register:peer-a:h1"), port.log)
    }

    @Test
    fun aFailedRegistrationIsRetriedOnce() {
        val port = FakePort()
        val core = NsdAdvertCore(port)
        core.sync(a)
        core.failed("h0")
        core.failed("h1")
        assertEquals(listOf("register:peer-a:h0", "register:peer-a:h1"), port.log)
        assertNull(core.current)
        // A later sync starts over (and may retry again).
        core.sync(a)
        assertEquals("register:peer-a:h2", port.log.last())
    }

    @Test
    fun stopDropsAPendingReRegister() {
        val port = FakePort()
        val core = NsdAdvertCore(port)
        core.sync(a)
        core.refresh(a)
        core.stop()
        core.unregistered("h0")
        assertEquals(listOf("register:peer-a:h0", "unregister:h0"), port.log)
        assertNull(core.current)
    }

    @Test
    fun syncWithTheSameAdvertIsANoOp() {
        val port = FakePort()
        val core = NsdAdvertCore(port)
        core.sync(a)
        core.sync(a)
        assertEquals(1, port.log.size)
    }
}
