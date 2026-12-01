package com.relsett.mau

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class HostIDTest {
    private val host = "0123456789abcdef"

    @Test fun thePrimaryKeepsItsIds() {
        assertEquals("tmux:%12", HostID.qualify("tmux:%12", null))
        assertEquals(null to "tmux:%12", HostID.split("tmux:%12"))
    }

    @Test fun anotherComputersIdsCarryIt() {
        val id = HostID.qualify("tmux:%12", host)
        assertEquals("~$host~tmux:%12", id)
        assertEquals(host to "tmux:%12", HostID.split(id))
        assertEquals(host, HostID.host(id))
        // A subagent and ids with a tilde of their own come back whole.
        assertEquals(host to "herdr:1#agent~x", HostID.split(HostID.qualify("herdr:1#agent~x", host)))
    }

    @Test fun whatOnlyLooksLikeOneIsTheIdItself() {
        for (id in listOf("~short~x", "~0123456789abcdeg~x", "~0123456789abcdef", "~~x", "x~$host~y")) {
            assertEquals(null to id, HostID.split(id))
        }
        assertNull(HostID.host("~nothex!!nothex!!~x"))
    }

    @Test fun shortIsTheFirst16HexLowercase() {
        assertEquals(host, HostID.short("0123456789ABCDEF" + "f".repeat(48)))
    }
}
