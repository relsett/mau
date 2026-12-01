package com.relsett.mau

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey

/** The sealed files' format, with a key of our own in place of the Keystore's. */
class SecretStoreTest {
    @get:Rule val tmp = TemporaryFolder()

    private fun key(): SecretKey = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
    private val k = key()
    private fun store(key: SecretKey = k) = SecretStore(File(tmp.root, "secrets"), SecretStore.AesGcm { key })

    @Test fun writesReadsAndRemoves() {
        val s = store()
        assertNull(s.read("phone-key"))
        val id = SecretStore.newKey()
        assertTrue(s.write(id, "phone-key"))
        assertEquals(id, s.read("phone-key"))
        assertEquals(id, store().read("phone-key"))
        assertTrue(s.write("", "phone-key"))
        assertNull(s.read("phone-key"))
        assertTrue(s.write("", "phone-key"))
    }

    @Test fun theFileHoldsNoPlainText() {
        val id = SecretStore.newKey()
        store().write(id, "phone-key")
        val bytes = File(tmp.root, "secrets/phone-key").readBytes()
        assertEquals(1, bytes[0].toInt())
        assertEquals(12, bytes[1].toInt())
        // Version, IV length, IV, 64 bytes sealed, 16 of tag.
        assertEquals(2 + 12 + 64 + 16, bytes.size)
        assertFalse(String(bytes, Charsets.ISO_8859_1).contains(id))
        // A new IV every time.
        store().write(id, "phone-key")
        assertNotEquals(bytes.toList(), File(tmp.root, "secrets/phone-key").readBytes().toList())
    }

    @Test fun aFileMovedToAnotherAccountDoesNotOpen() {
        store().write(SecretStore.newKey(), "phone-key")
        File(tmp.root, "secrets/phone-key").renameTo(File(tmp.root, "secrets/phone-key.next"))
        assertNull(store().read("phone-key.next"))
        assertFalse(File(tmp.root, "secrets/phone-key.next").exists())
    }

    /** The Keystore lost its key: what it sealed can never be read, so it is none (a new identity follows). */
    @Test fun anotherKeysFileIsNone() {
        store().write(SecretStore.newKey(), "phone-key")
        assertNull(store(key()).read("phone-key"))
        assertFalse(File(tmp.root, "secrets/phone-key").exists())
    }

    @Test fun aDamagedFileIsNone() {
        File(tmp.root, "secrets").mkdirs()
        File(tmp.root, "secrets/phone-key").writeBytes(byteArrayOf(9, 9, 9))
        assertNull(store().read("phone-key"))
    }

    /** Not "none": a store that cannot answer must not have a new identity written over it. */
    @Test fun aKeystoreThatFailsIsUnavailable() {
        store().write(SecretStore.newKey(), "phone-key")
        val broken = SecretStore(File(tmp.root, "secrets"), SecretStore.AesGcm { throw java.security.KeyStoreException("locked") })
        try {
            broken.read("phone-key")
            throw AssertionError("read without a key")
        } catch (e: SecretStore.Unavailable) {
        }
        assertTrue(File(tmp.root, "secrets/phone-key").exists())
    }

    @Test fun accountNamesAreFileNamesOnly() {
        try {
            store().write("x", "../escape")
            throw AssertionError("wrote outside")
        } catch (e: IllegalArgumentException) {
        }
    }

    @Test fun newKeysAre64Hex() {
        val a = SecretStore.newKey()
        assertTrue(a.matches(Regex("[0-9a-f]{64}")))
        assertNotEquals(a, SecretStore.newKey())
    }
}
