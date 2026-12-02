package com.relsett.mau

import android.util.Log
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * The keys computers seal what they push with (host/src/seal.rs; ios/Crypt/PushKey.swift), so
 * the push relay and Google carry only ciphertext. One per computer, kept in the `SecretStore`
 * under "push-key.<16 hex>": made the first time the phone connects to it, given to it with
 * every connection (`Request::RegisterPush`), and gone with the computer, so that a computer this
 * phone has left can no longer seal anything it shows.
 */
class PushKeys(private val secrets: SecretStore) {
    /** The key for computer `host` (16 hex), as hex: the one it has, or a new one. Null if the store cannot answer: nothing is replaced then, and the computer keeps the one it was given before. */
    fun key(host: String): String? {
        val account = account(host) ?: return null
        return try {
            secrets.read(account)?.takeIf { it.length == 64 } ?: SecretStore.newKey().takeIf { secrets.write(it, account) }
        } catch (e: SecretStore.Unavailable) {
            Log.w(TAG, "push key unavailable")
            null
        }
    }

    /** Lets computer `host`'s key go: nothing it seals opens here any more. */
    fun forget(host: String) {
        account(host)?.let { secrets.write("", it) }
    }

    /** What a computer sealed, and which one (16 hex). Null if no key here opens it: not from a computer of this phone's. */
    fun open(sealed: String): Pair<ByteArray, String>? {
        val bytes = runCatching { Base64.getDecoder().decode(sealed) }.getOrNull() ?: return null
        // AES-GCM opens only with the key that sealed it: the others fail at once.
        for (account in secrets.accounts(PREFIX)) {
            val host = account.removePrefix(PREFIX).takeIf(::isHost) ?: continue
            val key = runCatching { secrets.read(account) }.getOrNull()?.let(::decodeHex) ?: continue
            open(bytes, key)?.let { return it to host }
        }
        return null
    }

    private fun account(host: String): String? = host.lowercase().takeIf(::isHost)?.let { PREFIX + it }

    companion object {
        private const val TAG = "mau"
        private const val PREFIX = "push-key."

        private fun isHost(s: String) = s.length == 16 && s.all { it in '0'..'9' || it in 'a'..'f' }

        /** Base64 of nonce (12) | ciphertext | tag (16), as `seal` makes it, opened with `key`. */
        fun open(sealed: ByteArray, key: ByteArray): ByteArray? {
            if (sealed.size < 12 + 16 || key.size != 32) return null
            return try {
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, sealed, 0, 12))
                cipher.doFinal(sealed, 12, sealed.size - 12)
            } catch (e: Exception) {
                null
            }
        }

        private fun decodeHex(s: String): ByteArray? {
            if (s.length != 64) return null
            return runCatching { ByteArray(32) { s.substring(it * 2, it * 2 + 2).toInt(16).toByte() } }.getOrNull()
        }
    }
}
