package com.relsett.mau

import com.relsett.mau.core.Relay
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.net.URLDecoder
import java.net.URLEncoder
import javax.crypto.KeyGenerator

/** The relay list and the relays of tickets (RelaysTests on iOS), with the core's parts played here. */
class RelaysTest {
    @get:Rule val tmp = TemporaryFolder()

    private val key = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
    private val secrets by lazy { SecretStore(File(tmp.root, "secrets"), SecretStore.AesGcm { key }) }
    private val id = "c".repeat(64)
    private val secret = "d".repeat(32)

    /** As core/src/lib.rs: `https://host[:port]/`, and tickets with `?relay=…&token=…`. */
    private object Fake : RelayCore {
        override fun ours() = "https://relay.mau.example/"
        override fun normalize(url: String): String? {
            val u = url.trim().let { if ("://" in it) it else "https://$it" }
            if (' ' in u || !(u.startsWith("https://") || u.startsWith("http://"))) return null
            return if (u.endsWith("/")) u else "$u/"
        }
        override fun ticketRelay(ticket: String): Relay? {
            val q = ticket.substringAfter('?', "").ifEmpty { return null }
            val args = q.split('&').associate { it.substringBefore('=') to URLDecoder.decode(it.substringAfter('='), "UTF-8") }
            return args["relay"]?.let { Relay(it, args["token"]) }
        }
        override fun ticketWithRelay(ticket: String, relay: Relay?): String? {
            val base = ticket.substringBefore('?')
            if (relay == null) return base
            return "$base?relay=" + URLEncoder.encode(relay.url, "UTF-8") + (relay.token?.let { "&token=" + URLEncoder.encode(it, "UTF-8") } ?: "")
        }
    }

    @Test fun oursIsListedUntilTakenOut() {
        val list = RelayList(null, Fake)
        assertEquals(listOf(Fake.ours()), list.all.map { it.url })
        list.remove(list.ours)
        assertTrue(list.all.isEmpty())
        assertTrue(list.state.value.hidesOurs)
        assertTrue(list.add(Relay(list.ours, null)))
        assertEquals(listOf(Fake.ours()), list.all.map { it.url })
    }

    @Test fun ownRelaysAreKeptOnceByAddress() {
        val list = RelayList(null, Fake)
        assertTrue(list.add(Relay("relay.example.com:8443", " t1 ")))
        assertTrue(list.add(Relay("https://relay.example.com:8443/", "t2")))
        assertFalse(list.add(Relay("not a relay", null)))
        assertEquals(listOf(Relay("https://relay.example.com:8443/", "t2")), list.state.value.own)
        assertEquals("relay.example.com:8443", list.name("https://relay.example.com:8443/"))
        list.add(Relay("http://10.0.0.2:3340", ""))
        assertEquals(listOf(Fake.ours(), "https://relay.example.com:8443/", "http://10.0.0.2:3340/"), list.all.map { it.url })
        assertNull(list.relay("http://10.0.0.2:3340/")!!.token)
        list.remove("https://relay.example.com:8443/")
        assertEquals(listOf("http://10.0.0.2:3340/"), list.state.value.own.map { it.url })
    }

    @Test fun theListIsKeptSealedAndEveryLinkHearsOfIt() {
        val list = RelayList(secrets, Fake)
        var heard: List<Relay>? = null
        list.onChange = { heard = it }
        list.add(Relay("relay.example.com", "s3cret"))
        list.remove(list.ours)
        assertEquals(listOf(Relay("https://relay.example.com/", "s3cret")), heard)
        // Nothing of it in the clear on disk.
        assertFalse(File(tmp.root, "secrets/relays").readText(Charsets.ISO_8859_1).contains("s3cret"))
        val again = RelayList(secrets, Fake)
        assertEquals(list.state.value, again.state.value)
    }

    @Test fun anUnreadableStoreIsNotWrittenOver() {
        val broken = object : SecretStore.Sealer {
            override fun seal(plain: ByteArray, aad: ByteArray): Pair<ByteArray, ByteArray> = throw java.security.GeneralSecurityException("locked")
            override fun open(iv: ByteArray, sealed: ByteArray, aad: ByteArray): ByteArray = throw java.security.GeneralSecurityException("locked")
        }
        RelayList(secrets, Fake).add(Relay("relay.example.com", null))
        val store = SecretStore(File(tmp.root, "secrets"), broken)
        val list = RelayList(store, Fake)
        assertFalse(list.add(Relay("other.example.com", null)))
        assertEquals(listOf("https://relay.example.com/"), RelayList(secrets, Fake).state.value.own.map { it.url })
    }

    @Test fun theFormatReadsBackAndRefusesOthers() {
        val s = RelayList.State(listOf(Relay("https://a.example/", "t"), Relay("http://10.0.0.2:3340/", null)), hidesOurs = true)
        assertEquals(s, RelayList.decode(RelayList.encode(s)))
        assertEquals(RelayList.State(), RelayList.decode("2\n0\n"))
        assertEquals(RelayList.State(), RelayList.decode(null))
    }

    /** A code that names a relay of the list without its token takes the list's; one with its own keeps it. */
    @Test fun aCodeTakesItsRelaysTokenFromTheList() {
        val list = RelayList(null, Fake)
        list.add(Relay("relay.example.com", "s3cret"))
        val plain = "mau1:$id-$secret"
        val bare = Fake.ticketWithRelay(plain, Relay("https://relay.example.com/", null))!!
        assertEquals(Relay("https://relay.example.com/", "s3cret"), Fake.ticketRelay(list.complete(bare)))
        val own = Fake.ticketWithRelay(plain, Relay("https://relay.example.com/", "mine"))!!
        assertEquals(own, list.complete(own))
        assertEquals(plain, list.complete(plain))
        val elsewhere = Fake.ticketWithRelay(plain, Relay("https://other.example/", null))!!
        assertEquals(elsewhere, list.complete(elsewhere))
        assertEquals("https://relay.example.com/", list.relayOf(bare)?.url)
    }

    @Test fun theNetworkUnderAVPN() {
        val wifi = PhysicalIP.Candidate(wifi = true, cellular = false, ipv4 = listOf("169.254.1.2", "192.168.1.20"))
        val cell = PhysicalIP.Candidate(wifi = false, cellular = true, ipv4 = listOf("10.20.30.40"))
        assertEquals("192.168.1.20", PhysicalIP.pick(listOf(cell, wifi)))
        assertEquals("10.20.30.40", PhysicalIP.pick(listOf(cell, wifi.copy(ipv4 = emptyList()))))
        assertNull(PhysicalIP.pick(emptyList()))
    }
}
