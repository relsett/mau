package com.relsett.mau

import java.io.File

/**
 * What the phone keeps about one computer's sessions, under that computer's id
 * (ios/App/MacStorage.swift). So far the session list as last seen, shown at launch until the
 * computer answers, what you have read, and the session screen's cached chats, drafts and outbox.
 * Forgetting the computer wipes it all.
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
        val known = seen.keys + chatOf.keys + listed("drafts") + listed("outbox")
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
            // What you typed stays (a draft, a message that did not reach the computer): you decide about those.
            if (hasTyped(id)) continue
            File(File(dataDir, "drafts"), fileName(id)).delete()
            File(File(dataDir, "outbox"), fileName(id)).delete()
            missing.remove(id)
            gone += id
        }
        if (seen.size != this.seen.size) this.seen = seen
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

    // What you typed (SessionStore): drafts and messages not yet confirmed, per session.

    private val drafts = HashMap<String, Pair<String, String?>>()

    /** What you were typing in `session`, and the session it was (`SessionInfo.instance`, if known). */
    fun draft(session: String): String? = draftOf(session).first.ifEmpty { null }

    fun draftInstance(session: String): String? = draftOf(session).second

    private fun draftOf(session: String): Pair<String, String?> {
        drafts[session]?.let { return it }
        val raw = File(File(dataDir, "drafts"), fileName(session)).takeIf { it.exists() }?.let { runCatching { it.readText() }.getOrNull() } ?: ""
        // "\u0001<instance>\u0002<text>" when the session was known; the text alone before.
        val d = if (raw.startsWith("\u0001") && raw.indexOf('\u0002') > 0) raw.substring(raw.indexOf('\u0002') + 1) to raw.substring(1, raw.indexOf('\u0002')) else raw to null
        drafts[session] = d
        return d
    }

    fun setDraft(text: String, session: String, instance: String? = null) {
        if (wiped || drafts[session] == (text to instance)) return
        drafts[session] = text to instance
        File(dataDir, "drafts").mkdirs()
        val data = if (text.isEmpty()) null else ((instance?.let { "\u0001$it\u0002" } ?: "") + text).toByteArray()
        write(data, File(File(dataDir, "drafts"), fileName(session)))
    }

    fun outbox(session: String): ByteArray? =
        File(File(dataDir, "outbox"), fileName(session)).takeIf { it.exists() }?.let { runCatching { it.readBytes() }.getOrNull() }

    fun setOutbox(data: ByteArray?, session: String) {
        if (wiped) return
        File(dataDir, "outbox").mkdirs()
        write(data, File(File(dataDir, "outbox"), fileName(session)))
    }

    /** The computer's file name of an upload → ours, for messages that name the path. */
    var uploads: Map<String, String>
        get() = uploadsKept ?: (File(dataDir, "uploads").takeIf { it.exists() }?.let { f ->
            runCatching { f.readLines().mapNotNull { l -> l.split('\t').takeIf { it.size == 2 }?.let { it[0] to it[1] } }.toMap() }.getOrNull()
        } ?: emptyMap()).also { uploadsKept = it }
        set(value) {
            if (wiped) return
            uploadsKept = value
            write(if (value.isEmpty()) null else value.entries.joinToString("\n") { "${it.key}\t${it.value}" }.toByteArray(), File(dataDir, "uploads"))
        }
    /** `uploads` as read once: every change of a chat asks for it. */
    private var uploadsKept: Map<String, String>? = null

    /** The sessions with a file of `kind`. */
    private fun listed(kind: String): Set<String> = (File(dataDir, kind).list() ?: emptyArray()).mapTo(HashSet()) { decode(it) }

    /** A draft, or a message that has not reached the computer. */
    private fun hasTyped(session: String): Boolean {
        if (!draft(session).isNullOrEmpty()) return true
        val box = outbox(session)?.let(Outgoing::decode) ?: return false
        return box.any { it.deliveredAt == null }
    }

    /** Everything about this computer. */
    fun wipe() {
        wiped = true
        drafts.clear()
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

        /**
         * The photos and files of messages that have not reached a computer (any computer's: one
         * being switched to keeps its own).
         */
        fun unsentUploads(root: File): Set<String>? {
            val names = HashSet<String>()
            for (mac in root.listFiles() ?: emptyArray()) for (f in File(mac, "outbox").listFiles() ?: emptyArray()) {
                // One that can't be read now may hold photos still to go: nothing is let go then.
                val data = runCatching { f.readBytes() }.getOrNull() ?: return null
                val box = Outgoing.decode(data) ?: continue
                for (o in box) if (o.deliveredAt == null) names += o.images ?: emptyList()
            }
            return names
        }

        /** A subagent "id#agent" lives as long as its session. */
        private fun lives(id: String, alive: Set<String>) = id.substringBefore('#') in alive
    }
}
