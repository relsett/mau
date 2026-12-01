package com.relsett.mau

import java.io.File

/**
 * What the phone keeps about one computer's sessions, under that computer's id
 * (ios/App/MacStorage.swift). So far the session list as last seen, shown at launch until the
 * computer answers; drafts, the outbox, read state and cached chats come with the screens that
 * use them. Forgetting the computer wipes it all.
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

    /** Everything about this computer. */
    fun wipe() {
        wiped = true
        dataDir.deleteRecursively()
    }

    companion object {
        /** Where every computer's data is. */
        fun root(noBackup: File) = File(noBackup, "macs")
    }
}
