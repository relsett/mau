package com.relsett.mau

import java.util.Base64
import java.util.UUID

/**
 * A message you sent (Outgoing in ios/App/SessionStore.swift). It shows at the end of the chat at
 * once and stays there until the agent's transcript has it (then that copy takes over); on
 * failure it stays with a Retry, so nothing typed is ever lost.
 */
data class Outgoing(
    val id: UUID = UUID.randomUUID(),
    val text: String,
    val failed: Boolean = false,
    /** When the computer confirmed it (ms); null while it is on its way. */
    val deliveredAt: Long? = null,
    /** When you first sent it: a copy in the transcript from before then is not this one. */
    val sentAt: Long? = null,
    /**
     * What the computer checks the message's age against (Unix ms): when you pressed Send, or the
     * last Retry. The computer refuses a message that has become too old.
     */
    val sentMs: Long? = null,
    /** Attached photos and files (names in `Uploads`). */
    val images: List<String>? = null,
    /** Where the computer saved them, once uploaded (a retry does not upload again). */
    val remote: List<String>? = null,
    /** Why it did not go. */
    val error: String? = null,
    /**
     * The session it was written to (`SessionInfo.instance`): a later session with the same id
     * is another one. Null from a host that does not say.
     */
    val instance: String? = null,
) {
    companion object {
        fun new(text: String, images: List<String>? = null, instance: String? = null, now: Long = System.currentTimeMillis(), deliveredAt: Long? = null) =
            Outgoing(text = text, images = images, instance = instance, sentAt = now, sentMs = now, deliveredAt = deliveredAt)

        // Kept on disk as one line per message: its fields by tab, text in Base64 (no JSON library on
        // the JVM the unit tests run on).

        private const val HEADER = "outbox 1"
        private fun b64(s: String) = Base64.getEncoder().encodeToString(s.toByteArray())
        private fun unb64(s: String) = String(Base64.getDecoder().decode(s))
        private fun list(l: List<String>?) = l?.joinToString(",") { b64(it) } ?: "-"
        private fun unlist(s: String) = if (s == "-") null else if (s.isEmpty()) emptyList() else s.split(',').map(::unb64)
        private fun opt(s: String?) = s?.let { "+" + b64(it) } ?: "-"
        private fun unopt(s: String) = if (s == "-") null else unb64(s.drop(1))
        private fun num(n: Long?) = n?.toString() ?: "-"

        fun encode(box: List<Outgoing>): ByteArray = (listOf(HEADER) + box.map { o ->
            listOf(o.id.toString(), if (o.failed) "1" else "0", num(o.deliveredAt), num(o.sentAt), num(o.sentMs), b64(o.text),
                list(o.images), list(o.remote), opt(o.error), opt(o.instance)).joinToString("\t")
        }).joinToString("\n").toByteArray()

        /** Null when it is not an outbox. */
        fun decode(data: ByteArray): List<Outgoing>? = runCatching {
            val lines = String(data).split("\n")
            if (lines.firstOrNull() != HEADER) return null
            lines.drop(1).filter { it.isNotEmpty() }.map { line ->
                val f = line.split("\t")
                Outgoing(
                    id = UUID.fromString(f[0]), failed = f[1] == "1", deliveredAt = f[2].toLongOrNull(), sentAt = f[3].toLongOrNull(),
                    sentMs = f[4].toLongOrNull(), text = unb64(f[5]), images = unlist(f[6]), remote = unlist(f[7]), error = unopt(f[8]),
                    instance = unopt(f[9]),
                )
            }
        }.getOrNull()
    }
}
