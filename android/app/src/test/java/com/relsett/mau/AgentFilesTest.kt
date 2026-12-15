package com.relsett.mau

import com.relsett.mau.core.AgentModel
import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.Completion
import com.relsett.mau.core.Dir
import com.relsett.mau.core.FormAnswer
import com.relsett.mau.core.MauException
import com.relsett.mau.core.Heard
import com.relsett.mau.core.PastSession
import com.relsett.mau.core.Progress
import com.relsett.mau.core.RemoteFile
import com.relsett.mau.core.Role
import com.relsett.mau.core.SessionListener
import com.relsett.mau.core.Places
import com.relsett.mau.core.Space
import com.relsett.mau.core.TranscribeListener
import com.relsett.mau.core.Tool
import com.relsett.mau.core.ToolState
import com.relsett.mau.core.Watcher
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

/** Files the agents name and make, and the copies here (AgentFilesTests on iOS). */
class AgentFilesTest {
    @get:Rule val tmp = TemporaryFolder()

    @Test fun linksToFilesLoseTheirLineNumbers() {
        assertEquals("/a/b.py", AgentFiles.target("/a/b.py:12"))
        assertEquals("README.md", AgentFiles.target("README.md:12:3"))
        assertEquals("src/x.ts", AgentFiles.target("src/x.ts#L3-L9"))
        assertEquals("/Users/me/my file.md", AgentFiles.target("file:///Users/me/my%20file.md"))
        assertEquals("/a/c++.md", AgentFiles.target("/a/c++.md"))
    }

    @Test fun webLinksAndAnchorsAreNotFiles() {
        for (raw in listOf("https://example.com/a.pdf", "#top", "mailto:me@example.com", "tel:+1-555-0100", "", "/a/dir/")) assertNull(raw, AgentFiles.target(raw))
    }

    @Test fun messagesNameDocumentsNotCode() {
        val text = "Done: [notes](/Users/me/notes/release-notes.md), the page `/Users/me/notes/release-notes.html`, " +
            "the code `src/main.rs`, a chart /tmp/out/chart.png. And again [notes](/Users/me/notes/release-notes.md:3)."
        assertEquals(listOf("/Users/me/notes/release-notes.md", "/Users/me/notes/release-notes.html", "/tmp/out/chart.png"), AgentFiles.named(text))
        assertEquals(listOf("/Users/me/notes/release-notes.md", "/Users/me/notes/release-notes.html"), AgentFiles.cards(text))
    }

    @Test fun sessionFilesJoinWrittenAndNamedLatestFirst() {
        fun msg(i: Int, text: String) = ChatItem(i.toULong(), Role.ASSISTANT, text, null, i.toLong(), null, false)
        fun wrote(i: Int, path: String, state: ToolState = ToolState.DONE) =
            ChatItem(i.toULong(), Role.TOOL, "Write", null, i.toLong(), Tool("Write", state, null, null, listOf(path)), false)
        val items = listOf(
            wrote(0, "out/report.md"),
            msg(1, "See `/srv/app/out/report.md` and [the page](/srv/app/index.html)."),
            wrote(2, "/srv/app/failed.md", ToolState.FAILED),
            msg(3, "The page again: /srv/app/index.html"),
        )
        val files = SessionFiles.of(items, "/srv/app")
        assertEquals(listOf("/srv/app/index.html", "/srv/app/out/report.md"), files.map { it.full })
        assertEquals(listOf(false, true), files.map { it.wrote })
        assertEquals("app/out", AgentFiles.folder("/srv/app/out/report.md", "/srv/app"))
        assertEquals("app", AgentFiles.folder("/srv/app/index.html", "/srv/app"))
        assertEquals("/etc", AgentFiles.folder("/etc/hosts.txt", "/srv/app"))
    }

    @Test fun macOSRefusalSaysWhatToDoOnTheMac() {
        assertEquals("/usr/local/bin/mau-host", MacRefusal.keptOut("/Users/me/Desktop/a.pdf: ${MacRefusal.NO_ACCESS}/usr/local/bin/mau-host)"))
        assertNull(MacRefusal.keptOut("a.pdf: not a file the agent named"))
    }

    /** A computer that has one file, and can be out of reach. */
    private class Computer : Backend {
        var text = "one"
        var modified = 1L
        var reachable = true
        var fetched = 0

        override suspend fun fileInfo(path: String, session: String): RemoteFile {
            if (!reachable) throw MauException.Unreachable()
            if (!path.endsWith("notes.md")) throw MauException.Rejected("$path: not a file the agent named")
            return RemoteFile("/srv/notes.md", text.length.toULong(), modified)
        }

        override suspend fun fetchFile(path: String, session: String, have: Long?, dest: String, progress: Progress): RemoteFile {
            val info = fileInfo(path, session)
            if (have != info.modifiedMs) {
                fetched++
                File(dest).writeText(text)
                progress.bytes(text.length.toULong())
            }
            return info
        }

        override fun watch(session: String, chatFrom: ULong, chatKey: String?, listener: SessionListener): Watcher? = null
        override suspend fun send(text: String, session: String, sentMs: Long) {}
        override suspend fun upload(name: String, path: String, session: String) = ""
        override suspend fun key(key: String, session: String) {}
        override suspend fun answer(key: String, question: String?, session: String) {}
        override suspend fun answerForm(answers: List<FormAnswer>, requestId: String?, session: String) {}
        override suspend fun setMode(mode: String, session: String) {}
        override suspend fun complete(word: String, session: String): List<Completion> = emptyList()
        override suspend fun taskOutput(path: String) = ""
        override suspend fun item(idx: ULong, session: String): ChatItem = throw MauException.Unreachable()
        override suspend fun image(path: String, host: String?): File? = null
        override suspend fun rename(session: String, title: String) {}
        override suspend fun close(session: String) {}
        override suspend fun folders(): List<String> = emptyList()
        override suspend fun capabilities(host: String?) = com.relsett.mau.core.Capabilities(emptyList(), emptyList(), emptyMap())
        override suspend fun places() = Places(emptyList(), null, null)
        override suspend fun dir(path: String): Dir = Dir(path, emptyList())
        override suspend fun recent(): List<PastSession> = emptyList()
        override suspend fun newSession(agent: String, cwd: String, prompt: String?, resume: String?, space: String?, model: String?, holder: String?, spaceName: String?, host: String?) = ""
        override suspend fun transcribe(path: String, session: String, languages: List<String>, listener: TranscribeListener): Heard = throw MauException.Unreachable()
        override suspend fun keepDictation(id: String, at: Long, text: String, engine: String, path: String) {}
    }

    @Test fun aFileIsFetchedOnceUntilItChanges() = runBlocking {
        val cache = FileCache(tmp.root)
        val mac = Computer()
        var have = 0L
        val first = cache.load("notes.md", "s1", mac) { have = it }
        assertEquals("one", first.file.readText())
        assertEquals("notes.md", first.file.name)
        assertFalse(first.stale)
        assertEquals(3L, have)
        // The same again: not fetched.
        cache.load("notes.md", "s1", mac)
        assertEquals(1, mac.fetched)
        // Changed on the computer: fetched anew, the old copy gone.
        mac.text = "two"
        mac.modified = 2
        assertEquals("two", cache.load("notes.md", "s1", mac).file.readText())
        assertEquals(2, mac.fetched)
        assertEquals(2L, cache.cached("notes.md", "s1")!!.second)
        // Out of reach: the copy from before, said to be old.
        mac.reachable = false
        val stale = cache.load("notes.md", "s1", mac)
        assertTrue(stale.stale)
        assertEquals("two", stale.file.readText())
        // A relative path is another file in another session; a full one is the same anywhere.
        assertNull(cache.cached("notes.md", "s2"))
        assertEquals(cache.folder("s1", "/srv/notes.md"), cache.folder("s2#sub", "/srv/notes.md"))
        assertEquals(cache.folder("s1", "a.md"), cache.folder("s1#toolu_1", "a.md"))
        // The same path on another computer is another file.
        val other = HostID.qualify("s1", "0123456789abcdef")
        assertNotEquals(cache.folder("s1", "/srv/notes.md"), cache.folder(other, "/srv/notes.md"))
        assertEquals(cache.folder(other, "/srv/notes.md"), cache.folder(HostID.qualify("s9#sub", "0123456789abcdef"), "/srv/notes.md"))
    }

    @Test fun theComputersRefusalStands() = runBlocking {
        val cache = FileCache(tmp.root)
        try {
            cache.load("secret.env", "s1", Computer())
            fail("fetched a file the agent never named")
        } catch (e: MauException.Rejected) {
        }
        assertNull(cache.info("secret.env", "s1", Computer()))
        assertNull(cache.cached("secret.env", "s1"))
    }
}
