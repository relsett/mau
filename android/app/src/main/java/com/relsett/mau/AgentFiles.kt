package com.relsett.mau

import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.MauException
import com.relsett.mau.core.Progress
import com.relsett.mau.core.RemoteFile
import com.relsett.mau.core.Role
import com.relsett.mau.core.ToolState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.net.URI
import java.net.URLDecoder
import java.nio.file.Paths
import java.security.MessageDigest

/**
 * Files the agents wrote or named on the computer (a report, a page, a PDF), found in their
 * messages and edits (ios/App/AgentFiles.swift). The computer hands over only files the
 * session's transcript names (host/src/files.rs).
 */
object AgentFiles {
    /** What an agent makes for you to read, as opposed to the code it works on: these get a card under the message. */
    val documents = setOf(
        "md", "markdown", "html", "htm", "pdf", "csv", "tsv", "txt", "log", "rtf", "svg", "ipynb",
        "docx", "doc", "xlsx", "xls", "pptx", "ppt", "pages", "numbers",
        "mp4", "mov", "m4a", "mp3", "wav", "zip",
    )
    /** Shown whole under the message already. */
    val pictures = setOf("png", "jpg", "jpeg", "gif", "webp", "heic")

    /** [label](target), the target maybe in <…>, maybe with a "title". */
    private val link = Regex("""\[[^\]\n]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"\n]*")?\s*\)""")
    /** `code`: a path in it counts whether absolute or relative. */
    private val code = Regex("""`([^`\n]+)`""")
    private val codePath = Regex("""^(?:~/|\.{0,2}/)?[\w@+.-]+(?:/[\w@+. -]+)*\.[A-Za-z0-9]{1,8}(?::\d+(?::\d+)?)?$""")
    /** An absolute or "~/" path anywhere in the text. */
    private val bare = Regex("""(?<![\w.~/:])((?:~/|/)[^\s`'"()<>\[\]{}|*]+?\.[A-Za-z0-9]{1,8})(?=$|[\s`'"()<>\[\],;:!?*]|\.(?:\s|$))""")
    private val scheme = Regex("""[A-Za-z][A-Za-z0-9+.-]*""")
    private val lineAfterColon = Regex("""\d+(:\d+)?(-\d+)?""")
    private val anchor = Regex("""#L\d+(?:C\d+)?(?:-L?\d+(?:C\d+)?)?$""")
    private val lineSuffix = Regex(""":\d+(?::\d+)?(?:-\d+)?$""")
    private val found = HashMap<String, List<String>>()

    fun ext(path: String) = path.substringAfterLast('/').let { n -> if ('.' in n) n.substringAfterLast('.').lowercase() else "" }
    fun name(path: String) = path.trimEnd('/').substringAfterLast('/')

    /** The documents and pictures a message names, as written (no line numbers), in order, without repeats. */
    @Synchronized
    fun named(text: String): List<String> {
        found[text]?.let { return it }
        val out = mutableListOf<String>()
        fun add(raw: String) {
            val p = target(raw) ?: return
            val e = ext(p)
            if ((e in documents || e in pictures) && p !in out) out += p
        }
        link.findAll(text).forEach { add(it.groupValues[1]) }
        code.findAll(text).forEach { m ->
            val inner = m.groupValues[1].trim()
            if (codePath.matches(inner)) add(inner)
        }
        bare.findAll(text).forEach { add(it.groupValues[1]) }
        if (found.size > 2000) found.clear()
        found[text] = out
        return out
    }

    /** The documents a message names that get a card (pictures show whole instead). */
    fun cards(text: String): List<String> = named(text).filter { ext(it) !in pictures }

    /** The file a link in an agent's message points at, as the agent wrote it, without a line number; null for web links, mail and anchors. */
    fun target(raw: String): String? {
        var s = raw.trim()
        if (s.lowercase().startsWith("file://")) {
            val path = runCatching { URI(s).path }.getOrNull()
            if (path.isNullOrEmpty()) return null
            s = path
        } else {
            if (s.isEmpty() || s.startsWith("#") || s.contains("://")) return null
            // "mailto:", "tel:5551234", an app's link; but "README.md:12" is a file and a line (a
            // file's name has a dot or a slash, a scheme neither).
            val colon = s.indexOf(':')
            if (colon >= 0 && scheme.matches(s.substring(0, colon))) {
                val name = s.substring(0, colon)
                if (!lineAfterColon.matches(s.substring(colon + 1)) || !(name.contains('.') || name.contains('/'))) return null
            }
            s = runCatching { URLDecoder.decode(s.replace("+", "%2B"), "UTF-8") }.getOrDefault(s)
        }
        anchor.find(s)?.let { s = s.removeRange(it.range) }
        lineSuffix.find(s)?.let { s = s.removeRange(it.range) }
        return if (s.isEmpty() || s.endsWith("/")) null else s
    }

    /** `path` as a full path, for showing and for telling one file from another: a relative one against the session's folder. */
    fun full(path: String, cwd: String?): String {
        if (path.startsWith("/") || path.startsWith("~/")) return path
        if (cwd.isNullOrEmpty()) return path
        return runCatching { Paths.get(cwd, path).normalize().toString() }.getOrDefault("$cwd/$path")
    }

    /** The file's folder: from the session's folder's name when inside it ("app/out"), else the whole path. */
    fun folder(full: String, cwd: String?): String {
        val dir = full.substringBeforeLast('/', "")
        if (cwd.isNullOrEmpty()) return dir
        val name = cwd.trimEnd('/').substringAfterLast('/')
        if (dir == cwd) return name
        if (dir.startsWith("$cwd/")) return name + "/" + dir.substring(cwd.length + 1)
        return dir
    }
}

/** The files of a session: those its agent wrote, and the documents it named, latest first. */
object SessionFiles {
    data class Entry(
        /** As the agent wrote it: what the computer is asked for. */
        val path: String,
        /** The full path. */
        val full: String,
        /** Written or edited by the agent, not only named. */
        val wrote: Boolean,
        val atMs: Long,
        /** When it last came up, counted through the chat. */
        val last: Int,
    )

    fun of(items: List<ChatItem>, cwd: String?): List<Entry> {
        val byPath = LinkedHashMap<String, Entry>()
        var seq = 0
        fun add(path: String, wrote: Boolean, item: ChatItem) {
            val full = AgentFiles.full(path, cwd)
            seq += 1
            val e = byPath[full]
            byPath[full] = e?.copy(wrote = e.wrote || wrote, atMs = item.atMs, last = seq) ?: Entry(path, full, wrote, item.atMs, seq)
        }
        for (item in items) {
            when (item.role) {
                Role.TOOL -> {
                    val t = item.tool ?: continue
                    if (t.state != ToolState.DONE) continue
                    for (f in t.files) add(f, true, item)
                }
                Role.ASSISTANT -> for (p in AgentFiles.named(item.text)) add(p, false, item)
                else -> {}
            }
        }
        return byPath.values.sortedByDescending { it.last }
    }
}

/**
 * The copies here of the agents' files, in the cache (`cacheDir/agent-files`: left out of
 * backups, private to the app), fetched when opened and fetched again only when the computer's
 * copy changed. One folder per file: its name, and when the computer last changed it.
 */
class FileCache(val dir: File) {
    /**
     * Relative paths mean something else in each session; full ones are the same file in any
     * session of one computer, and another file on another computer.
     */
    fun folder(session: String, path: String): File {
        val parent = session.substringBefore('#')
        val key = if (path.startsWith("/")) (HostID.host(parent)?.let { "$it\n" } ?: "") + path else parent + "\n" + path
        val hash = MessageDigest.getInstance("SHA-256").digest(key.toByteArray()).take(12).joinToString("") { "%02x".format(it) }
        return File(dir, hash)
    }

    /** The copy here, if there is one, and when the computer last changed it (Unix ms). */
    fun cached(path: String, session: String): Pair<File, Long>? {
        val f = folder(session, path)
        val name = f.list()?.firstOrNull { it != STAMP && it != PART } ?: return null
        val ms = runCatching { File(f, STAMP).readText().trim().toLong() }.getOrNull() ?: return null
        return File(f, name) to ms
    }

    /** What the computer said of each file this launch (for the cards), and those it refused. */
    private val known = HashMap<String, RemoteFile>()
    private val unknown = HashSet<String>()

    /** What the computer says of the file now: asked once per launch. */
    suspend fun info(path: String, session: String, backend: Backend): RemoteFile? {
        val key = folder(session, path).name
        synchronized(this) {
            known[key]?.let { return it }
            if (key in unknown) return null
        }
        return try {
            withContext(Dispatchers.IO) { backend.fileInfo(path, session) }.also { synchronized(this) { known[key] = it } }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            // Offline or a computer without files: ask again next time.
            if (e is MauException.Rejected) synchronized(this) { unknown += key }
            null
        }
    }

    /** The file here, and whether it is only the copy from before (the computer could not be asked). */
    data class Loaded(val file: File, val stale: Boolean)

    /** The file here, fetched again only when the computer's copy changed. `progress` gets the bytes so far. */
    suspend fun load(path: String, session: String, backend: Backend, progress: (Long) -> Unit = {}): Loaded {
        val f = folder(session, path)
        withContext(Dispatchers.IO) { f.mkdirs() }
        val old = cached(path, session)
        val tmp = File(f, PART)
        tmp.delete()
        val file = try {
            withContext(Dispatchers.IO) {
                backend.fetchFile(path, session, old?.second, tmp.path, object : Progress {
                    override fun bytes(have: ULong) = progress(have.toLong())
                })
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            // Unreachable: the copy from before. The computer's own refusal (the file is gone) stands.
            if (old != null && e !is MauException.Rejected) return Loaded(old.first, true)
            throw e
        }
        val key = f.name
        synchronized(this) {
            known[key] = file
            unknown -= key
        }
        if (old != null && old.second == file.modifiedMs) return Loaded(old.first, false)
        return withContext(Dispatchers.IO) {
            f.listFiles()?.filter { it.name != PART }?.forEach { it.delete() }
            val dest = File(f, AgentFiles.name(file.path).ifEmpty { AgentFiles.name(path) }.ifEmpty { "file" })
            if (!tmp.renameTo(dest)) throw MauException.Failed("could not keep the file")
            File(f, STAMP).writeText(file.modifiedMs.toString())
            Loaded(dest, false)
        }
    }

    companion object {
        private const val STAMP = ".modified"
        private const val PART = ".part"

        @Volatile private var shared: FileCache? = null

        /** The app's one cache (`known` lasts the launch). */
        fun of(cacheDir: File): FileCache = shared ?: synchronized(this) { shared ?: FileCache(File(cacheDir, "agent-files")).also { shared = it } }
    }
}
