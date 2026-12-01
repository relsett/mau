package com.relsett.mau

import org.junit.Assert.assertEquals
import org.junit.Test

class HostsFileTest {
    private val a = "mau1:" + "a".repeat(64)
    private val b = "mau1:" + "b".repeat(64) + "?relay=https%3A%2F%2Fr.example&token=x"

    @Test fun roundTrip() {
        val f = HostsFile(a, "MacBook", listOf(HostsFile.Extra(b, "Server"), HostsFile.Extra("mau1:" + "c".repeat(64), "Pi")))
        assertEquals(f, HostsFile.decode(f.encode()))
    }

    @Test fun onlyOtherComputers() {
        val f = HostsFile(null, null, listOf(HostsFile.Extra(b, "Server")))
        assertEquals(f, HostsFile.decode(f.encode()))
    }

    @Test fun namesLoseTabsAndLineBreaks() {
        val f = HostsFile(a, "Mac\nBook", listOf(HostsFile.Extra(b, "Ser\tver")))
        val back = HostsFile.decode(f.encode())
        assertEquals("Mac Book", back.primaryName)
        assertEquals("Ser ver", back.extras.single().name)
    }

    @Test fun anythingElseIsEmpty() {
        assertEquals(HostsFile(), HostsFile.decode(null))
        assertEquals(HostsFile(), HostsFile.decode(""))
        assertEquals(HostsFile(), HostsFile.decode("2\n$a\nname\n"))
        // A line that is not a computer is left out, the rest stays.
        assertEquals(HostsFile(a, "n", listOf(HostsFile.Extra(b, "s"))), HostsFile.decode("1\n$a\nn\ngarbage\n$b\ts\nmau1:x\ty\n"))
    }
}
