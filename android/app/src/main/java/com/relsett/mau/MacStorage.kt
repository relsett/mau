package com.relsett.mau

import java.io.File

/**
 * What the phone keeps about one computer's sessions, under that computer's id
 * (ios/App/MacStorage.swift). So far the session list as last seen, shown at launch until the
 * computer answers, and what you have read; drafts, the outbox and cached chats come with the
 * session screen. Forgetting the computer wipes it all.
 *
 * It lives in `noBackupFilesDir`: what agents are called and where they work stays on the phone.
 */
class MacStorage(
    /** The computer's endpoint id (first 16 hex digits). */
    val mac: String,
    root: File,
) {
    val dataDir = File(root, mac)

    /** Wiped (the computer forgotten, or another taking its place): what is still under way for it writes nothing back. */
    var wiped = false
        private set

    /** The session list as last seen (`encodeSessions`). */
    var sessions: ByteArray?
        get() = File(dataDir, "sessions").takeIf { it.exists() }?.let { runCatching { it.readBytes() }.getOrNull() }
        set(value) = write(value, File(dataDir, "sessions"))

    // What you have read, and the sessions it is kept for (ios/App/MacStorage.swift)

    // Read once, then kept in memory: every list from the computer asks, on the main thread.
    private var seenKept: Map<String, Long>? = null
    private var missingKept: Map<String, Long>? = null

    /** When you last saw each session's newest agent message (unix ms). */
    var seen: Map<String, Long>
        get() = seenKept ?: readTimes("seen").also { seenKept = it }
        set(value) {
            if (wiped || value == seen) return
            seenKept = value
            writeTimes("seen", value)
        }

    /** Sessions with something kept here that the computer stopped listing, and since when (unix ms). */
    private var missing: Map<String, Long>
        get() = missingKept ?: readTimes("missing").also { missingKept = it }
        set(value) {
            if (wiped || value == missing) return
            missingKept = value
            writeTimes("missing", value)
        }

    /**
     * A session in `alive` is not missing any more. Called with every list the computer sends,
     * so a session that was absent for a moment starts its grace period over next time.
     */
    fun present(alive: Set<String>) {
        val missing = missing
        val still = missing.filterKeys { !lives(it, alive) }
        if (still.size != missing.size) this.missing = still
    }

    /**
     * Notes sessions with data here that `alive` (a list from the computer, not empty) lacks, and
     * deletes what is kept for those missing for `GRACE_MS`: what you have read, the cached chat.
     * Returns the ids whose data went.
     */
    fun prune(alive: Set<String>, now: Long = System.currentTimeMillis()): Set<String> {
        if (alive.isEmpty() || wiped) return emptySet()
        val seen = seen.toMutableMap()
        val chatOf = (chatDir.listFiles() ?: emptyArray()).associateBy { decode(it.name) }
        val known = seen.keys + chatOf.keys
        val missing = missing.filterKeys { it in known && !lives(it, alive) }.toMutableMap()
        val gone = mutableSetOf<String>()
        for (id in known) {
            if (lives(id, alive)) continue
            val since = missing[id]
            if (since == null) {
                missing[id] = now
                continue
            }
            if (now - since < GRACE_MS) continue
            seen.remove(id)
            chatOf[id]?.delete()
            missing.remove(id)
            gone += id
        }
        if (gone.isNotEmpty()) this.seen = seen
        this.missing = missing
        return gone
    }

    /** "<ms>\t<id>" a line: ids are the computer's, with no tab or line break in them. */
    private fun readTimes(name: String): Map<String, Long> {
        val f = File(dataDir, name)
        if (!f.exists()) return emptyMap()
        val text = runCatching { f.readText() }.getOrNull() ?: return emptyMap()
        return text.lineSequence().mapNotNull { line ->
            val tab = line.indexOf('\t')
            if (tab < 0) null else line.substring(0, tab).toLongOrNull()?.let { line.substring(tab + 1) to it }
        }.toMap()
    }

    private fun writeTimes(name: String, times: Map<String, Long>) {
        val data = if (times.isEmpty()) null else times.entries.joinToString("\n") { "${it.value}\t${it.key}" }.toByteArray()
        write(data, File(dataDir, name))
    }

    private fun write(data: ByteArray?, file: File) {
        if (wiped) return
        runCatching {
            if (data == null) {
                file.delete()
            } else {
                dataDir.mkdirs()
                val tmp = File(file.path + ".tmp")
                tmp.writeBytes(data)
                if (!tmp.renameTo(file)) tmp.delete()
            }
        }
    }

    // Cached chats (SessionStore): a session opens at once with these, then only what is new arrives.

    private val chatDir get() = File(dataDir, "chats")

    fun chatFile(session: String) = File(chatDir, fileName(session))

    fun readChat(session: String): ByteArray? = chatFile(session).takeIf { it.exists() }?.let { runCatching { it.readBytes() }.getOrNull() }

    fun writeChat(data: ByteArray, session: String) {
        if (wiped) return
        chatDir.mkdirs()
        write(data, chatFile(session))
    }

    /** Everything about this computer. */
    fun wipe() {
        wiped = true
        seenKept = emptyMap()
        missingKept = emptyMap()
        dataDir.deleteRecursively()
    }

    companion object {
        /**
         * How long a session may be missing from its computer's list before what is kept of it
         * goes: a session that is restarting, or one just started, is not gone.
         */
        const val GRACE_MS = 60_000L

        /** Where every computer's data is. */
        fun root(noBackup: File) = File(noBackup, "macs")

        /** A session id as a file name: every character but letters and digits percent-encoded. */
        fun fileName(session: String): String = buildString {
            for (b in session.toByteArray()) {
                val c = (b.toInt() and 0xFF).toChar()
                if (c in 'a'..'z' || c in 'A'..'Z' || c in '0'..'9') append(c) else append('%').append("%02X".format(b.toInt() and 0xFF))
            }
        }

        fun decode(name: String): String = runCatching { java.net.URLDecoder.decode(name.replace("+", "%2B"), "UTF-8") }.getOrDefault(name)

        /** A subagent "id#agent" lives as long as its session. */
        private fun lives(id: String, alive: Set<String>) = id.substringBefore('#') in alive
    }
}
