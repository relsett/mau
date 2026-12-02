package com.relsett.mau

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Small secrets of the app, one file per account (the Keychain of ios/App/Keychain.swift): the
 * phone's identity towards each computer and the computers' tickets. Each file is sealed with
 * AES-GCM under a key that never leaves the Android Keystore, and lives in `noBackupFilesDir`
 * (with `allowBackup=false`, nothing of it goes into a backup or to another phone).
 *
 * Unlike the iOS keychain, all of it goes when the app is uninstalled: there is no identity left
 * by an earlier install for a computer to let the phone back in with (ExtraHost.dropStale on iOS).
 */
class SecretStore(private val dir: File, private val sealer: Sealer) {
    /** The store could not answer. That is not "there is none": nothing may be replaced over it. */
    class Unavailable(cause: Throwable) : Exception("secret store unavailable", cause)

    /** The value, or null when there is none. */
    @Throws(Unavailable::class)
    fun read(account: String): String? {
        val file = file(account)
        if (!file.exists()) return null
        val sealed = try {
            file.readBytes()
        } catch (e: IOException) {
            throw Unavailable(e)
        }
        return try {
            String(open(sealed, account), Charsets.UTF_8)
        } catch (e: AEADBadTagException) {
            // Sealed under a key the Keystore no longer has (it can lose keys on some phones),
            // or damaged: it can never be read again, so it is none. A new identity follows,
            // and the computer asks for a new code.
            file.delete()
            null
        } catch (e: Format) {
            file.delete()
            null
        } catch (e: GeneralSecurityException) {
            throw Unavailable(e)
        } catch (e: RuntimeException) {
            // The Keystore reports some failures as ProviderException.
            throw Unavailable(e)
        }
    }

    /** Stores `value` ("" removes it); false if it could not. */
    fun write(value: String, account: String): Boolean {
        val file = file(account)
        if (value.isEmpty()) return !file.exists() || file.delete()
        return try {
            dir.mkdirs()
            // Replaced in one step: a failed write leaves the old value.
            val tmp = File(dir, "${file.name}.tmp")
            tmp.writeBytes(seal(value.toByteArray(Charsets.UTF_8), account))
            tmp.renameTo(file) || run { tmp.delete(); false }
        } catch (e: Exception) {
            false
        }
    }

    /** The accounts whose names start with `prefix`. */
    fun accounts(prefix: String): List<String> =
        dir.list()?.filter { it.startsWith(prefix) && !it.endsWith(".tmp") }?.sorted() ?: emptyList()

    private fun file(account: String): File {
        require(account.isNotEmpty() && account.all { it.isLetterOrDigit() || it == '.' || it == '-' || it == '_' }) { "account name" }
        return File(dir, account)
    }

    private class Format : Exception()

    /**
     * Version 1, the IV's length, the IV, then the ciphertext with its tag. The account is the
     * associated data: a file moved under another account's name does not open.
     */
    internal fun seal(plain: ByteArray, account: String): ByteArray {
        val (iv, sealed) = sealer.seal(plain, aad(account))
        return byteArrayOf(VERSION, iv.size.toByte()) + iv + sealed
    }

    internal fun open(data: ByteArray, account: String): ByteArray {
        if (data.size < 2 || data[0] != VERSION) throw Format()
        val n = data[1].toInt()
        if (n !in 12..16 || data.size < 2 + n + 16) throw Format()
        return sealer.open(data.copyOfRange(2, 2 + n), data.copyOfRange(2 + n, data.size), aad(account))
    }

    private fun aad(account: String) = "mau:$account".toByteArray(Charsets.UTF_8)

    /** AES-GCM with one key. */
    interface Sealer {
        /** The IV and the ciphertext with its tag. */
        fun seal(plain: ByteArray, aad: ByteArray): Pair<ByteArray, ByteArray>
        fun open(iv: ByteArray, sealed: ByteArray, aad: ByteArray): ByteArray
    }

    class AesGcm(private val key: () -> SecretKey) : Sealer {
        override fun seal(plain: ByteArray, aad: ByteArray): Pair<ByteArray, ByteArray> {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            // The Keystore makes the IV itself (and refuses one given); a key of our own takes ours.
            cipher.init(Cipher.ENCRYPT_MODE, key())
            cipher.updateAAD(aad)
            val sealed = cipher.doFinal(plain)
            return cipher.iv to sealed
        }

        override fun open(iv: ByteArray, sealed: ByteArray, aad: ByteArray): ByteArray {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, iv))
            cipher.updateAAD(aad)
            return cipher.doFinal(sealed)
        }
    }

    companion object {
        private const val VERSION: Byte = 1
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val ALIAS = "mau.secrets"

        /** The app's store: its files in `noBackupFilesDir`, its key in the Android Keystore. */
        fun keystore(noBackup: File): SecretStore =
            SecretStore(File(noBackup, "secrets"), AesGcm(::keystoreKey))

        @Synchronized
        private fun keystoreKey(): SecretKey {
            val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
            val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            gen.init(
                KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build(),
            )
            return gen.generateKey()
        }

        /** A new identity: 32 random bytes as 64 hex digits. */
        fun newKey(): String {
            val bytes = ByteArray(32).also(SecureRandom()::nextBytes)
            return bytes.joinToString("") { "%02x".format(it) }
        }
    }
}
