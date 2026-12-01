package com.relsett.mau

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import javax.crypto.KeyGenerator

/** The phone's identity per computer, as on iOS: a new one after Forget, the next one kept apart while switching. */
class IdentityTest {
    @get:Rule val tmp = TemporaryFolder()

    private val key = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
    private val secrets by lazy { SecretStore(File(tmp.root, "secrets"), SecretStore.AesGcm { key }) }
    private fun connection(account: String = "phone-key") = Connection(secrets, CoroutineScope(Dispatchers.Unconfined), account)

    @Test fun forgetLeavesNoIdentity() {
        secrets.write(SecretStore.newKey(), "phone-key")
        secrets.write(SecretStore.newKey(), "phone-key.next")
        connection().forgetIdentity()
        assertNull(secrets.read("phone-key"))
        assertNull(secrets.read("phone-key.next"))
    }

    @Test fun theNextIdentityIsKeptApartUntilAdopted() {
        val old = SecretStore.newKey()
        secrets.write(old, "phone-key")
        val c = connection()
        c.useNextIdentity()
        assertEquals("phone-key.next", c.keyAccount)
        val next = SecretStore.newKey()
        secrets.write(next, "phone-key.next")
        assertEquals(old, secrets.read("phone-key"))
        assertTrue(c.adoptNextIdentity())
        assertEquals("phone-key", c.keyAccount)
        assertEquals(next, secrets.read("phone-key"))
        assertNull(secrets.read("phone-key.next"))
    }

    @Test fun droppedTheOldOneStays() {
        val old = SecretStore.newKey()
        secrets.write(old, "phone-key")
        val c = connection()
        c.useNextIdentity()
        secrets.write(SecretStore.newKey(), "phone-key.next")
        c.dropNextIdentity()
        assertEquals("phone-key", c.keyAccount)
        assertEquals(old, secrets.read("phone-key"))
        assertNull(secrets.read("phone-key.next"))
    }

    @Test fun nothingToAdoptKeepsTheOld() {
        val old = SecretStore.newKey()
        secrets.write(old, "phone-key")
        val c = connection()
        c.useNextIdentity()
        assertFalse(c.adoptNextIdentity())
        assertEquals(old, secrets.read("phone-key"))
    }

    /** A test's identity and another computer's are their own: forgetting them leaves the owner's. */
    @Test fun eachAccountIsItsOwn() {
        val owner = SecretStore.newKey()
        secrets.write(owner, "phone-key")
        secrets.write(SecretStore.newKey(), "phone-key.test")
        secrets.write(SecretStore.newKey(), ExtraHost.account("0123456789abcdef"))
        connection("phone-key.test").forgetIdentity()
        connection(ExtraHost.account("0123456789abcdef")).forgetIdentity()
        assertEquals(owner, secrets.read("phone-key"))
        assertNull(secrets.read("phone-key.test"))
        assertNull(secrets.read("phone-key.0123456789abcdef"))
        assertNotNull(secrets.read("phone-key"))
    }
}
