package com.relsett.mau

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/** What a computer pushes, sealed for this phone: its keys, opening it, and what it says. */
class PushTest {
    @get:Rule val tmp = TemporaryFolder()

    private val storeKey = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
    private fun store() = SecretStore(File(tmp.root, "secrets"), SecretStore.AesGcm { storeKey })

    private val mac = "0123456789abcdef"
    private val other = "fedcba9876543210"

    /** What host/src/seal.rs does: base64 of nonce | ciphertext | tag. */
    private fun seal(keyHex: String, plain: String): String {
        val key = ByteArray(32) { keyHex.substring(it * 2, it * 2 + 2).toInt(16).toByte() }
        val nonce = ByteArray(12).also(SecureRandom()::nextBytes)
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
        return Base64.getEncoder().encodeToString(nonce + c.doFinal(plain.toByteArray()))
    }

    @Test fun oneKeyPerComputerKeptUntilForgotten() {
        val keys = PushKeys(store())
        val a = keys.key(mac)!!
        assertEquals(64, a.length)
        assertEquals("the same key with every connection", a, PushKeys(store()).key(mac))
        assertNotEquals("each computer its own", a, keys.key(other))
        keys.forget(mac)
        assertNotEquals("a computer paired again gets a new one", a, keys.key(mac))
        assertNull("not a computer's id", keys.key("not hex at all!!"))
    }

    @Test fun opensWhatAComputerSealedAndSaysWhichOne() {
        val keys = PushKeys(store())
        val forA = keys.key(mac)!!
        val forB = keys.key(other)!!
        val (plain, host) = keys.open(seal(forB, """{"title":"t"}"""))!!
        assertEquals("""{"title":"t"}""", String(plain))
        assertEquals(other, host)
        assertEquals(mac, keys.open(seal(forA, "x"))!!.second)
    }

    @Test fun aForgottenComputerOpensNothing() {
        val keys = PushKeys(store())
        val sealed = seal(keys.key(mac)!!, "hello")
        keys.forget(mac)
        assertNull(keys.open(sealed))
        assertNull("not ours", keys.open(seal(SecretStore.newKey(), "hello")))
        assertNull("not base64", keys.open("!!!"))
        assertNull("too short", keys.open(Base64.getEncoder().encodeToString(ByteArray(20))))
    }

    /** Sealed by the host's own `seal` (host/src/seal.rs) with this key. */
    @Test fun opensTheHostsSeal() {
        val key = ByteArray(32) { it.toByte() }
        val sealed = Base64.getDecoder().decode(
            "qNPbhNSJNqw70eAal1GOYIHYD9d5irO1zJ2L168tUyyZSQ5JWgPMeQGXuXBfqAG1ecNWO7M0d6U38oasUhxqRWf+bgxoWrDkh8/g6vdpBiGWI0DGjypyvaGJ8E6YlqXoSQLN/Mw7XMkFXTf/",
        )
        val plain = PushKeys.open(sealed, key)
        assertNotNull(plain)
        val alert = Alert.from(plain!!, mac)!!
        assertEquals(Alert("Fix login · app", "Готово", "tmux:%1", mac), alert)
        assertEquals("$mac/tmux:%1", alert.tag)
        key[0] = 1
        assertNull(PushKeys.open(sealed, key))
    }

    /** A tapped notification opens its session on the computer that sealed it. */
    @Test fun aNotificationOpensItsComputersSession() {
        assertEquals("tmux:%1", AppModel.notificationTarget(mac, "tmux:%1", primary = mac, others = listOf(other)))
        assertEquals("~$other~tmux:%1", AppModel.notificationTarget(other, "tmux:%1", primary = mac, others = listOf(other)))
        assertEquals("~$other~tmux:%1", AppModel.notificationTarget(other, "tmux:%1", primary = null, others = listOf(other)))
        assertNull("forgotten", AppModel.notificationTarget(other, "tmux:%1", primary = mac, others = emptyList()))
        assertNull("no session", AppModel.notificationTarget(mac, "", primary = mac, others = emptyList()))
    }

    @Test fun anAlertSaysWhatItCan() {
        assertEquals(Alert("Mau", "", "", mac), Alert.from("{}".toByteArray(), mac))
        assertNull(Alert.from("not json".toByteArray(), mac))
    }
}
