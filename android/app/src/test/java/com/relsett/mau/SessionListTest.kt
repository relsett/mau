package com.relsett.mau

import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.Status
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.file.Files

/** The list's order, sections, search and unread marks (SessionsView and SessionList on iOS). */
class SessionListTest {
    private fun s(
        id: String, ms: Long = 1_000, status: Status = Status.IDLE, title: String = id, cwd: String = "/u/x", agent: String = "claude",
        reply: Long = ms, seenAtMac: Long = 0, space: String? = null, group: String = "",
    ) = SessionInfo(
        id = id, backend = "tmux", agent = agent, title = title, cwd = cwd, status = status, activityMs = ms,
        hasChat = true, lastMessageMs = ms, lastReplyMs = reply, seenMs = seenAtMac, group = group, space = space, spaceOrder = 0u,
    )

    private val day = 86_400_000L
    private val now = 100 * day

    @Test fun recentSections() {
        val list = SessionList()
        val sessions = listOf(
            s("asks", 50, Status.BLOCKED), s("read", now - 10), s("old", now - day),
            s("new", now - 1), s("works", 20, Status.WORKING), s("other", now - day + 1, Status.UNKNOWN),
            s("asks-later", 200, Status.BLOCKED),
        )
        // These four have a new reply, even the ones still working or asking.
        val replied = setOf("new", "works", "asks", "old")
        list.set(sessions.map { if (it.id in replied) it.copy(lastReplyMs = 0) else it })
        list.set(sessions)
        fun sections(searching: Boolean = false) =
            SessionList.sections(list.sessions.value, searching, { list.steadyStatus(it) }, { list.isUnread(it) }, now, recent = true)
        val recent = sections()
        assertEquals(listOf("asks-later", "asks"), recent.waiting.map { it.id })
        assertEquals(listOf("new"), recent.unread.map { it.id })
        assertEquals(listOf("works"), recent.working.map { it.id })
        assertEquals(listOf("read", "other"), recent.others.map { it.id })
        list.markSeen("new")
        val read = sections()
        assertTrue(read.unread.isEmpty())
        assertEquals(listOf("new", "read", "other"), read.others.map { it.id })
        assertEquals(listOf("old"), sections(searching = true).unread.map { it.id })
    }

    @Test fun recentIsTheLastDayAndWhatIsOpen() {
        assertTrue(SessionList.isRecent(s("a", now - day + 1000), Status.IDLE, now))
        assertFalse(SessionList.isRecent(s("b", now - day - 1000), Status.IDLE, now))
        assertTrue(SessionList.isRecent(s("c", now - 5 * day), Status.BLOCKED, now))
        assertTrue(SessionList.isRecent(s("d", now - 5 * day), Status.WORKING, now))
    }

    @Test fun searchLooksAtTitleFolderAndAgent() {
        val before = Catalog.shared
        Catalog.shared = Catalog { listOf("en") }.apply { set(Demo.capabilities, null) }
        try { searchLooks() } finally { Catalog.shared = before }
    }

    /** The agent by the name its computer gives it ("Oh My Pi"). */
    private fun searchLooks() {
        val x = s("x", title = "✳ Fix the Écran login", cwd = "/Users/me/src/website", agent = "omp")
        assertTrue(SessionList.matches(x, ""))
        assertTrue(SessionList.matches(x, "  "))
        assertTrue(SessionList.matches(x, "login"))
        assertTrue(SessionList.matches(x, "LOGIN website"))
        assertTrue(SessionList.matches(x, "ecran"))
        assertTrue(SessionList.matches(x, "pi"))
        assertFalse(SessionList.matches(x, "login zzz"))
        assertTrue(SessionList.matches(s("r", title = "Тёмная тема"), "темная"))
    }

    /** A holder's tab: what needs you on top, whatever its age; the rest (a search's list), old ones too. */
    @Test fun holderTabPutsWhatNeedsYouOnTop() {
        val list = listOf(
            s("asks", now - 10 * day, Status.BLOCKED),
            s("works", now - 1000, Status.WORKING),
            s("replied", now - 2000),
            s("quiet", now - 3000),
            s("old", now - 4 * day),
            s("new-no-transcript", 0),
        )
        val unread = setOf("replied")
        val out = SessionList.sections(list, searching = false, status = { it.status }, unread = { it.id in unread }, now = now)
        assertEquals(listOf("asks"), out.waiting.map { it.id })
        assertEquals(listOf("replied"), out.unread.map { it.id })
        assertEquals(listOf("works"), out.working.map { it.id })
        assertEquals(listOf("quiet", "old", "new-no-transcript"), out.others.map { it.id })
    }

    @Test fun unreadIsAReplyNewerThanYourLastLook() {
        val list = SessionList()
        // Seen for the first time: read.
        list.set(listOf(s("a", 100, reply = 100), s("b", 100, reply = 100)))
        assertFalse(list.isUnread(list.info("a")!!))
        // The agent replied since.
        list.set(listOf(s("a", 200, reply = 200), s("b", 100, reply = 100)))
        assertTrue(list.isUnread(list.info("a")!!))
        assertFalse(list.isUnread(list.info("b")!!))
        list.markSeen("a")
        assertFalse(list.isUnread(list.info("a")!!))
        // Read at the computer.
        list.set(listOf(s("a", 300, reply = 300, seenAtMac = 300), s("b", 100, reply = 100)))
        assertFalse(list.isUnread(list.info("a")!!))
        // You wrote after its reply: nothing to read.
        list.set(listOf(s("a", 400, reply = 350), s("b", 100, reply = 100)).map { if (it.id == "a") it.copy(lastMessageMs = 400) else it })
        assertFalse(list.isUnread(list.info("a")!!))
        // The session on screen stays read as news comes.
        list.visible = "b"
        list.set(listOf(s("a", 400, reply = 350), s("b", 500, reply = 500)))
        assertFalse(list.isUnread(list.info("b")!!))
    }

    @Test fun aComputerThatKeepsWhatWasSeenIsTheTruth() {
        val list = SessionList()
        list.keepsSeen = { true }
        val told = mutableListOf<Long>()
        list.tellSeen = { _, ms, _ -> told += ms }
        // Nobody has read "new", even on a phone that sees it for the first time; "elsewhere"
        // was read on another phone or at the computer.
        list.set(listOf(s("new", 100), s("elsewhere", 100, seenAtMac = 100)))
        assertTrue(list.isUnread(list.info("new")!!))
        assertFalse(list.isUnread(list.info("elsewhere")!!))
        // Read here: at once, before the computer says so, and the computer hears it once.
        list.markSeen("new")
        list.markSeen("new")
        assertFalse(list.isUnread(list.info("new")!!))
        assertEquals(listOf(100L), told)
        // Not heard (the link was down): told again with the next list, the chat closed or not.
        list.visible = "new"
        list.set(listOf(s("new", 200)))
        list.untold("new", 200)
        list.visible = null
        list.set(listOf(s("new", 200)))
        assertEquals(listOf(100L, 200L, 200L), told)
        // Heard: nothing more to tell.
        list.set(listOf(s("new", 200, seenAtMac = 200)))
        list.set(listOf(s("new", 200, seenAtMac = 200)))
        assertEquals(3, told.size)
        // A chat left open on a locked phone is not being read.
        list.inFront = false
        list.visible = "new"
        list.set(listOf(s("new", 300, seenAtMac = 200)))
        assertTrue(list.isUnread(list.info("new")!!))
        assertEquals(3, told.size)
    }

    @Test fun seenStateLivesWithItsComputer() {
        val root = Files.createTempDirectory("seen").toFile()
        val host = "0123456789abcdef"
        val mac = MacStorage("1111111111111111", root)
        val server = MacStorage(host, root)
        val list = SessionList { ByteArray(0) }
        list.extraStorages = { listOf(server) }
        list.use(mac)
        val far = HostID.qualify("tmux:%1", host)
        list.didList(listOf(s("tmux:%1", reply = 5), s(far, reply = 5)))
        assertEquals(setOf("tmux:%1"), mac.seen.keys)
        assertEquals(setOf(far), server.seen.keys)
        // Kept for the next launch.
        val again = SessionList { ByteArray(0) }
        again.extraStorages = { listOf(server) }
        again.use(mac)
        assertEquals(mapOf("tmux:%1" to 5L, far to 5L), again.lastSeen.value)
        mac.wipe()
        assertEquals(setOf(far), server.seen.keys)
        root.deleteRecursively()
    }

    @Test fun whatIsKeptOfAnEndedSessionGoesAfterAMinute() {
        val root = Files.createTempDirectory("prune").toFile()
        val mac = MacStorage("1111111111111111", root)
        val list = SessionList { ByteArray(0) }
        list.use(mac)
        val t = 1_000_000L
        list.didList(listOf(s("a"), s("b")), now = t)
        assertEquals(setOf("a", "b"), mac.seen.keys)
        // "b" ended: noted, not gone yet.
        list.didList(listOf(s("a")), now = t + 61_000)
        assertEquals(setOf("a", "b"), mac.seen.keys)
        // Back for a moment: its grace starts over.
        list.didList(listOf(s("a"), s("b")), now = t + 62_000)
        list.didList(listOf(s("a")), now = t + 130_000)
        assertEquals(setOf("a", "b"), mac.seen.keys)
        // Gone a minute: its read state goes.
        list.didList(listOf(s("a")), now = t + 200_000)
        assertEquals(setOf("a"), mac.seen.keys)
        // An empty list says nothing (a computer still starting up).
        list.didList(emptyList(), now = t + 400_000)
        assertEquals(setOf("a"), mac.seen.keys)
        root.deleteRecursively()
    }

    @Test fun aComputerListingNothingKeepsWhatYouRead() {
        val root = Files.createTempDirectory("prune2").toFile()
        val host = "0123456789abcdef"
        val mac = MacStorage("1111111111111111", root)
        val server = MacStorage(host, root)
        val list = SessionList { ByteArray(0) }
        list.extraStorages = { listOf(server) }
        list.use(mac)
        val far = HostID.qualify("tmux:%1", host)
        val t = 1_000_000L
        list.didList(listOf(s("a"), s(far)), now = t)
        // The primary is starting up and lists nothing; the server still lists its session.
        for (i in 1..4) list.didList(listOf(s(far)), now = t + i * 61_000L)
        assertEquals(setOf("a"), mac.seen.keys)
        assertEquals(setOf(far), server.seen.keys)
        root.deleteRecursively()
    }

    @Test fun aSessionThatJustStoppedStaysWorkingAMoment() {
        val list = SessionList()
        list.set(listOf(s("a", status = Status.WORKING)), now = 1_000)
        list.set(listOf(s("a", status = Status.IDLE)), now = 2_000)
        val a = list.info("a")!!
        assertEquals(Status.WORKING, list.steadyStatus(a, now = 3_000))
        assertEquals(6_000L, list.settlesAt(now = 3_000))
        assertEquals(Status.IDLE, list.steadyStatus(a, now = 6_001))
        assertNull(list.settlesAt(now = 6_001))
    }

    @Test fun theListHoldsStillWhileScrolled() {
        val list = SessionList()
        list.set(listOf(s("a", 100)))
        list.freeze(true)
        list.didList(listOf(s("a", 100), s("b", 200)))
        assertEquals(listOf("a"), list.sessions.value.map { it.id })
        list.freeze(false)
        assertEquals(listOf("b", "a"), list.sessions.value.map { it.id })
    }

    @Test fun theDemoShowsEveryPartOfTheList() {
        val (list, _) = Demo.make(ru = false, now = now)
        val sections = SessionList.sections(list, false, { it.status }, { it.id == Demo.UNREAD }, now)
        assertEquals(listOf("demo:1"), sections.waiting.map { it.id })
        assertEquals(listOf("demo:2"), sections.working.map { it.id })
        assertEquals(listOf(Demo.UNREAD), sections.unread.map { it.id })
        assertTrue(SessionList.groups(list.filter { it.backend == "herdr" }).size >= 3)
        assertEquals(2, Demo.server(ru = false, now = now).size)
    }
}
