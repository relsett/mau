package com.relsett.mau

import com.relsett.mau.core.AgentModel
import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.Role
import com.relsett.mau.core.Status
import com.relsett.mau.core.Tool
import com.relsett.mau.core.ToolState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

private fun msg(idx: Int, role: Role, text: String, at: Long = 0) = ChatItem(idx.toULong(), role, text, null, at, null, false)

private fun step(idx: Int, running: Boolean, files: List<String> = emptyList(), agent: String? = null) =
    ChatItem(idx.toULong(), Role.TOOL, "$ ls", null, 0, Tool("Bash", if (running) ToolState.RUNNING else ToolState.DONE, null, agent, files), false)

private fun chat(vararg items: ChatItem, reset: Boolean = false, key: String? = null, resume: Int) =
    SessionEvent.Chat(items.toList(), reset, key, resume.toULong())

/** The session's store (SessionStoreTests in ios/Tests/MauTests.swift). */
class SessionStoreTest {
    @Test fun mergeReplacesByIndexKeepsOrderAndStartsOverOnReset() {
        val s = SessionStore("s", null)
        s.apply(listOf(chat(msg(0, Role.USER, "hi"), step(1, running = true), msg(2, Role.ASSISTANT, "ok"), key = "k", resume = 1)))
        assertEquals(listOf(0uL, 1uL, 2uL), s.items.map { it.idx })
        assertEquals("k", s.chatKey)
        // The running step finished; something older came late.
        s.apply(listOf(chat(step(1, running = false), msg(5, Role.ASSISTANT, "five"), msg(4, Role.USER, "four"), resume = 6)))
        assertEquals(listOf(0uL, 1uL, 2uL, 4uL, 5uL), s.items.map { it.idx })
        assertEquals(ToolState.DONE, s.items[1].tool?.state)
        // Where the next watch starts is what the core said.
        assertEquals(6uL, s.chatFrom)
        s.apply(listOf(chat(msg(0, Role.USER, "new transcript"), reset = true, key = "k2", resume = 1)))
        assertEquals(listOf("new transcript"), s.items.map { it.text })
        assertEquals(1uL, s.chatFrom)
        assertEquals("k2", s.chatKey)
    }

    @Test fun blocksFoldStepsAndSubagentsStandAlone() {
        val s = SessionStore("s", null)
        s.apply(listOf(chat(msg(0, Role.USER, "go"), step(1, false), step(2, false), step(3, false, agent = "a1"), msg(4, Role.ASSISTANT, "done"), msg(5, Role.RECAP, "where things stand"), resume = 6)))
        assertEquals(listOf(0uL, 1uL, 3uL, 4uL, 5uL), s.blocks.map { it.id })
        assertEquals(2, (s.blocks[1].kind as Block.Kind.Steps).steps.size)
        assertTrue(s.blocks[2].kind is Block.Kind.Agent)
        assertTrue(s.blocks[4].kind is Block.Kind.Recap)
    }

    @Test fun memoryKeepsTheNewestItems() {
        val s = SessionStore("s", null)
        val many = (0 until SessionStore.KEEP * 2).map { msg(it, Role.ASSISTANT, "m$it") }
        s.apply(listOf(SessionEvent.Chat(many, false, null, many.size.toULong())))
        assertEquals(SessionStore.KEEP, s.items.size)
        assertEquals((many.size - 1).toULong(), s.items.last().idx)
        assertTrue(s.hasEarlier)
        // Reading back: what the watch brings from further back stays.
        s.floor = 0uL
        s.apply(listOf(SessionEvent.Chat(many.take(300), false, null, 300uL)))
        assertEquals(SessionStore.KEEP + 300, s.items.size)
        s.releaseEarlier()
        assertEquals(SessionStore.KEEP, s.items.size)
    }

    @Test fun stateClearsStoppingAndAPendingChoice() {
        val s = SessionStore("s", null)
        s.stopping = true
        s.pendingChoice = "1"
        s.apply(listOf(SessionEvent.State(Status.IDLE, emptyList(), null, null, null)))
        assertFalse(s.stopping)
        assertNull(s.pendingChoice)
        assertTrue(s.fresh)
    }

    @Test fun aNewDayStartsWithItsDay() {
        val day = 86_400_000L
        val now = System.currentTimeMillis()
        val blocks = Block.make(listOf(msg(0, Role.USER, "a", now - 3 * day), msg(1, Role.ASSISTANT, "b", now - 3 * day + 1000), msg(2, Role.USER, "c", now)), emptyMap(), emptyMap(), now)
        assertEquals(listOf(true, false, true), blocks.map { it.day != null })
        // Today's chat says no day above its first message.
        assertNull(Block.make(listOf(msg(0, Role.USER, "a", now)), emptyMap(), emptyMap(), now)[0].day)
    }

    @Test fun theTurnsChangesAreSinceYourLastMessage() {
        val items = listOf(
            step(0, false, listOf("/a/old.kt")), msg(1, Role.USER, "go"),
            step(2, false, listOf("/a/x.kt")), step(3, true, listOf("/a/y.kt")), step(4, false, listOf("/a/x.kt", "/a/z.kt")),
        )
        val files = TurnChanges.of(items)
        assertEquals(listOf("/a/x.kt", "/a/z.kt"), files.map { it.path })
        assertEquals(2, files[0].edits.size)
        assertEquals("x.kt", files[0].name)
    }
}

/** Markdown as the chat draws it (ChatMarkdownTests in ios/Tests). */
class ChatMarkdownTest {
    private fun kinds(text: String) = Markdown.parse(text).map {
        when (val k = it.kind) {
            is MDBlock.Kind.Heading -> "h:" + k.text.text
            is MDBlock.Kind.Text -> "t:" + k.text.text
            is MDBlock.Kind.Code -> "code"
            is MDBlock.Kind.Table -> "table"
        }
    }

    @Test fun onlyHashAndSpaceMakeAHeading() {
        assertEquals(listOf("h:Cause"), kinds("# Cause"))
        assertEquals(listOf("h:Six"), kinds("###### Six"))
        assertEquals(listOf("t:#123 is fixed"), kinds("#123 is fixed"))
        assertEquals(listOf("t:#!/bin/sh"), kinds("#!/bin/sh"))
        assertEquals(listOf("t:####### seven"), kinds("####### seven"))
    }

    @Test fun commandsToRunAreTheBangOnes() {
        assertEquals("! bin/deploy prod", RunCommand.parse("! bin/deploy prod"))
        assertEquals("! lt-skills login", RunCommand.parse("  ! lt-skills login\n"))
        assertEquals("! cd infra && \\\n  tofu apply", RunCommand.parse("! cd infra && \\\n  tofu apply"))
        assertEquals("! make &&\n  make test", RunCommand.parse("! make &&\n  make test"))
        assertEquals("! ps aux |\n  grep mau", RunCommand.parse("! ps aux |\n  grep mau"))
        assertNull(RunCommand.parse("! one\n! two"))
        assertNull(RunCommand.parse("! npm install\nnpm test --update-snapshots"))
        assertNull(RunCommand.parse("! cd x \\\n! two"))
        assertNull(RunCommand.parse("! <command>"))
        assertNull(RunCommand.parse("! yc config profile activate <профиль>"))
        assertNull(RunCommand.parse("! …"))
        assertNull(RunCommand.parse("! tail -f logs/..."))
        assertNull(RunCommand.parse("! cp ... /tmp"))
        assertNull(RunCommand.parse("! export API_KEY=YOUR_KEY"))
        assertEquals("! git log v2.3...v2.4", RunCommand.parse("! git log v2.3...v2.4"))
        assertNull(RunCommand.parse("!important"))
        assertNull(RunCommand.parse("!= nil"))
        assertNull(RunCommand.parse("! "))
        assertNull(RunCommand.parse("bin/deploy prod"))
        assertEquals("! sort < in.txt > out.txt", RunCommand.parse("! sort < in.txt > out.txt"))
    }

    @Test fun messagesFindTheirCommands() {
        val blocks = Markdown.parse("Run `! bin/deploy prod`, then `! bin/deploy prod` again or `! <command>`; `ls` is just a name.\n\n```\n! lt-skills login\n```\n\n```\nlet x = 1\n```")
        assertEquals(listOf(listOf("! bin/deploy prod"), listOf("! lt-skills login"), emptyList()), blocks.map { it.run })
    }

    @Test fun aCutMessageOffersNoCommandFromItsOpenBlock() {
        assertEquals(listOf(emptyList<String>(), emptyList()), Markdown.parse("Run this:\n\n```\n! rm -rf build \\").map { it.run })
        assertEquals(listOf(emptyList(), listOf("! rm -rf build")), Markdown.parse("Run this:\n\n```\n! rm -rf build\n```").map { it.run })
    }

    @Test fun copiedMessagesReadAsShown() {
        val text = "## Done\nThe **test** waits for `isLoggedIn`; see [notes](https://example.com).\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```\nlet x = 1\n```"
        assertEquals("Done\n\nThe test waits for isLoggedIn; see notes.\n\nA\tB\n1\t2\n\nlet x = 1", Markdown.plain(text))
    }

    @Test fun inlineMarksAndWhatStaysAsWritten() {
        val i = Markdown.inline("**bold** and *it* and ~~old~~, `a*b*c`, snake_case_name, 2 * 3 * 4, [x](/a/b.md \"t\") <https://e.com>")
        assertEquals("bold and it and old, a*b*c, snake_case_name, 2 * 3 * 4, x https://e.com", i.text)
        assertTrue(i.runs.first { it.text == "bold" }.bold)
        assertTrue(i.runs.first { it.text == "it" }.italic)
        assertTrue(i.runs.first { it.text == "old" }.strike)
        assertTrue(i.runs.first { it.text == "a*b*c" }.code)
        assertEquals("/a/b.md", i.runs.first { it.text == "x" }.link)
        assertEquals("https://e.com", i.runs.first { it.text == "https://e.com" }.link)
    }

    @Test fun tablesFitTheirHeaderAndListsGetBullets() {
        val t = Markdown.parse("| A | B |\n|:-|-:|\n| 1 |\n| 2 | 3 | 4 |")[0].kind as MDBlock.Kind.Table
        assertEquals(listOf(listOf("1", ""), listOf("2", "3")), t.rows.map { r -> r.map { it.text } })
        assertEquals(listOf("t:• one\n  • two"), kinds("- one\n  * two"))
        // Not a table without its rule: as written.
        assertEquals(listOf("code"), kinds("| a |\n| b |"))
    }

    @Test fun aLongMessageIsClippedAtALineEnd() {
        assertNull(LongText.clip("short", 10))
        assertEquals("aaaaaaaa", LongText.clip("aaaaaaaa\nbbbbbbbbbbbb", 12))
        assertEquals("abcdefghij…", LongText.clip("abcdefghijklmnop", 10))
    }

    @Test fun onlyWebAndMailLinksOpen() {
        assertTrue(SafeLinks.opens("https://example.com/a"))
        assertTrue(SafeLinks.opens("HTTP://example.com"))
        assertTrue(SafeLinks.opens("mailto:me@example.com"))
        assertFalse(SafeLinks.opens("tel:123"))
        assertFalse(SafeLinks.opens("file:///etc/passwd"))
        assertFalse(SafeLinks.opens("shortcuts://run-shortcut?name=x"))
        assertEquals("me@example.com", SafeLinks.destination("mailto:me@example.com?subject=hi"))
    }

    @Test fun aLinkToAFileOpensTheFile() {
        assertEquals("/Users/me/notes/a.md", SafeLinks.fileTarget("/Users/me/notes/a.md"))
        assertEquals("/a/b.py", SafeLinks.fileTarget("/a/b.py:12"))
        assertEquals("src/x.ts", SafeLinks.fileTarget("src/x.ts#L3-L9"))
        assertEquals("README.md", SafeLinks.fileTarget("README.md:12"))
        assertEquals("/a b.txt", SafeLinks.fileTarget("file:///a%20b.txt"))
        assertNull(SafeLinks.fileTarget("https://example.com"))
        assertNull(SafeLinks.fileTarget("mailto:me@example.com"))
        assertNull(SafeLinks.fileTarget("#anchor"))
        assertNull(SafeLinks.fileTarget("tel:5551234"))
        assertNull(SafeLinks.fileTarget("/a/dir/"))
    }

    @Test fun picturesInAMessageAndOnlyTheFirstLoadByThemselves() {
        assertEquals(listOf("/tmp/a.png", "/Users/me/b.JPG"), RemoteImages.paths("See /tmp/a.png and (/Users/me/b.JPG), again /tmp/a.png. Not x/c.png or ~/d.png"))
        val paths = (0 until 12).map { "/tmp/p$it.png" }
        val fetched = paths.filterIndexed { i, p -> RemoteImages.fetches(i, p, setOf("/tmp/p10.png")) }
        assertEquals(paths.take(RemoteImages.AUTOMATIC) + "/tmp/p10.png", fetched)
    }
}

/** How the chat holds its end. */
class ChatFollowTest {
    private val items = listOf(msg(5, Role.ASSISTANT, "a"), step(6, false), msg(7, Role.USER, "b"), msg(8, Role.RECAP, "c"))

    @Test fun followsAtTheEndAndCountsWhileReading() {
        val f = ChatFollow()
        f.news(items, 4uL)
        assertEquals(0, f.unseen)
        // A list moved by the layout, not a finger, does not let go of the end.
        f.moved(atEnd = false, byFinger = false)
        assertTrue(f.pinned)
        f.moved(atEnd = false, byFinger = true)
        assertFalse(f.pinned)
        f.news(items, 4uL)
        assertEquals(3, f.unseen)
        f.moved(atEnd = true, byFinger = true)
        assertTrue(f.pinned)
        assertEquals(0, f.unseen)
        f.moved(atEnd = false, byFinger = true)
        f.news(items, 6uL)
        assertEquals(2, f.unseen)
        f.jump()
        assertTrue(f.pinned)
        assertEquals(0, f.unseen)
    }
}

/** The model a session runs and how it switches (SessionModelTests in ios/Tests). */
class SessionModelsTest {
    private fun m(agent: String, id: String) = AgentModel(agent, id, id)

    @Test fun codexByItsSlug() {
        val codex = listOf(m("codex", "gpt-6-sol"), m("codex", "gpt-6-astra"))
        assertEquals("gpt-6-astra", SessionModels.running("gpt-6-astra", codex))
        assertNull(SessionModels.running("gpt-5", codex))
        assertNull(SessionModels.running(null, codex))
    }

    @Test fun ompByTheLastPartOfItsSelectorAndClaudesInItsWords() {
        val omp = listOf(m("omp", "kimi-code/k3"), m("omp", "openrouter/deepseek/deepseek-v4.1-flash"), m("omp", "anthropic/claude-opus-5-5"), m("omp", "openrouter/~anthropic/claude-fable-latest"))
        assertEquals("openrouter/deepseek/deepseek-v4.1-flash", SessionModels.running("deepseek-v4.1-flash", omp))
        assertEquals("kimi-code/k3", SessionModels.running("k3", omp))
        assertEquals("anthropic/claude-opus-5-5", SessionModels.running("Opus 5.5", omp))
        assertEquals("openrouter/~anthropic/claude-fable-latest", SessionModels.running("Fable", omp))
    }

    @Test fun prettyPlainAndTheCommands() {
        assertEquals("Opus 5.5", SessionModels.pretty("claude-opus-5-5"))
        assertEquals("Sonnet 4.5", SessionModels.pretty("claude-sonnet-4-5-20250929"))
        assertEquals("gpt-6-astra", SessionModels.pretty("gpt-6-astra"))
        assertTrue(SessionModels.plain("openrouter/~anthropic/claude-fable-latest"))
        assertTrue(SessionModels.plain("gpt-6.2-sol"))
        assertFalse(SessionModels.plain("--yolo"))
        assertFalse(SessionModels.plain("a b"))
        assertFalse(SessionModels.plain(""))
        // The computer's command, the effort's or the model's id in its "{}".
        assertEquals("/model --reasoning=high", SessionModels.fill("/model --reasoning={}", "high"))
        assertEquals("/switch a/b", SessionModels.fill("/switch {}", "a/b"))
    }

    /** Claude Code shows its model as "Opus 5.5", and takes it as "opus". */
    @Test fun claudeByItsFamily() {
        val claude = listOf(m("claude", "fable"), m("claude", "opus"))
        assertEquals("opus", SessionModels.running("Opus 5.5", claude))
        assertEquals("fable", SessionModels.running("Fable", claude))
        assertNull(SessionModels.running("Opusculum", claude))
    }

    /** A few short names are segments; long names or a long list are a list (how they fit, not which agent). */
    @Test fun segmentsOnlyWhenTheyFit() {
        fun named(vararg n: String) = n.map { AgentModel("x", it.lowercase(), it) }
        assertTrue(SessionModels.segmented(named("Fable", "Opus", "Sonnet", "Haiku")))
        assertFalse(SessionModels.segmented(named("GPT-6-Astra", "GPT-6-Sol")))
        assertFalse(SessionModels.segmented(named("A", "B", "C", "D", "E")))
        assertFalse(SessionModels.segmented(emptyList()))
    }
}

/** Cached chats on disk (MacStorageTests in ios/Tests). */
class ChatCacheTest {
    private fun storage(): MacStorage = MacStorage("abcdef0123456789", Files.createTempDirectory("mau").toFile())

    @Test fun chatsOfSessionsGoneForTheGracePeriodGo() {
        val st = storage()
        st.writeChat(byteArrayOf(1), "tmux:%1")
        st.writeChat(byteArrayOf(2), "tmux:%2")
        st.writeChat(byteArrayOf(3), "tmux:%1#agent")
        val t0 = 1_000_000L
        st.seen = mapOf("tmux:%1" to 1L, "tmux:%2" to 2L)
        assertTrue(st.prune(setOf("tmux:%1"), t0).isEmpty())
        assertTrue("not gone yet: it may be restarting", st.chatFile("tmux:%2").exists())
        assertEquals(setOf("tmux:%2"), st.prune(setOf("tmux:%1"), t0 + MacStorage.GRACE_MS + 1))
        assertEquals(mapOf("tmux:%1" to 1L), st.seen)
        assertFalse(st.chatFile("tmux:%2").exists())
        assertTrue("a subagent lives with its session", st.chatFile("tmux:%1#agent").exists())
        assertEquals(1, st.readChat("tmux:%1")?.single()?.toInt())
    }

    @Test fun aSessionListedInBetweenStartsItsGraceOverAndAnEmptyListEndsNothing() {
        val st = storage()
        st.writeChat(byteArrayOf(1), "tmux:%2")
        val t0 = 1_000_000L
        st.prune(setOf("tmux:%1"), t0)
        st.present(setOf("tmux:%1", "tmux:%2"))
        assertTrue(st.prune(setOf("tmux:%1"), t0 + MacStorage.GRACE_MS + 1).isEmpty())
        assertTrue(st.prune(emptySet(), t0 + 10 * MacStorage.GRACE_MS).isEmpty())
        assertTrue(st.chatFile("tmux:%2").exists())
    }

    @Test fun idsAreFileNamesAndBack() {
        for (id in listOf("tmux:%12", "herdr:w3:p4", "~0123456789abcdef~tmux:%1#toolu_x", "a b/c")) {
            val name = MacStorage.fileName(id)
            assertTrue(name.all { it.isLetterOrDigit() || it == '%' })
            assertEquals(id, MacStorage.decode(name))
        }
        assertEquals(File("x").name, "x")
    }
}
