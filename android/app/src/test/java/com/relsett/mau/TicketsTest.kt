package com.relsett.mau

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TicketsTest {
    private val id = "ab".repeat(32)
    private val secret = "cd".repeat(16)

    @Test fun aTicketWithItsSecretAndName() {
        val code = Tickets.parse("mau1:$id-$secret#MacBook-Pro")!!
        assertEquals("mau1:$id-$secret", code.ticket)
        assertEquals("MacBook-Pro", code.name)
    }

    @Test fun aRelayOfItsOwnStaysInTheTicket() {
        val code = Tickets.parse("  mau1:$id?relay=https%3A%2F%2Frelay.example.com&token=t#srv extra words")!!
        assertEquals("mau1:$id?relay=https%3A%2F%2Frelay.example.com&token=t", code.ticket)
        assertEquals("srv", code.name)
    }

    @Test fun noNameIsNone() {
        assertNull(Tickets.parse("mau1:$id")!!.name)
        assertNull(Tickets.parse("mau1:$id#")!!.name)
        // At most 40 characters of it.
        assertEquals(40, Tickets.parse("mau1:$id#" + "n".repeat(60))!!.name!!.length)
    }

    @Test fun notACode() {
        for (text in listOf("", "mau1:abc", "mau2:$id", "mau1:" + "AB".repeat(32), "hello")) assertNull(text, Tickets.parse(text))
    }

    @Test fun theHostItNames() {
        assertEquals(id, Tickets.mac("mau1:$id-$secret"))
        assertEquals(id.take(16), Tickets.host("mau1:$id"))
        assertNull(Tickets.mac("mau1:abc"))
        assertNull(Tickets.mac("nothing"))
    }
}
