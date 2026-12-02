package com.relsett.mau

import com.relsett.mau.core.ConnState
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.Status
import org.junit.Assert.assertEquals
import org.junit.Test

/** The list's groups, its words and the link's line. */
class ListTest {
    private fun s(id: String, cwd: String, space: String? = null, order: UInt = 0u, group: String = "", ms: Long = 0) = SessionInfo(
        id = id, backend = "herdr", agent = "claude", title = id, cwd = cwd, status = Status.IDLE, activityMs = ms,
        hasChat = true, lastMessageMs = ms, lastReplyMs = ms, seenMs = 0, group = group, space = space, spaceOrder = order,
    )

    @Test fun spacesInHerdrsOrderThenFolders() {
        val extra = "0123456789abcdef"
        val groups = SessionList.groups(listOf(
            s("a", "/u/x", null),
            s("b", "/u/web", "w3", 3u, "Website"),
            s(HostID.qualify("c", extra), "/srv", "w1", 1u, "Srv · Mau"),
            s("d", "/u/mau", "w1", 1u, "Mau"),
            s("e", "/u/x/", null),
            s("f", "/u/mau/sub", "w1", 1u, "Mau"),
        ))
        assertEquals(listOf("Mau", "Website", "Srv · Mau", "x"), groups.map { it.name })
        assertEquals(listOf("d", "f"), groups[0].sessions.map { it.id })
        // A trailing slash is the same folder.
        assertEquals(listOf("a", "e"), groups[3].sessions.map { it.id })
    }

    @Test fun titlesLoseTheirStatusGlyph() {
        assertEquals("Fix login", Format.title("✳ Fix login"))
        assertEquals("Fix login", Format.title("⠂ Fix login "))
        assertEquals("✳", Format.title("✳"))
        assertEquals("src", Format.folder("/Users/me/src/"))
        assertEquals("/", Format.folder("/"))
        // The agent's name is its computer's; one no computer names stays its id.
        val before = Catalog.shared
        Catalog.shared = Catalog { listOf("en") }.apply { set(Demo.capabilities, null) }
        try {
            assertEquals("Oh My Pi", Format.agent("omp"))
            assertEquals("gemini", Format.agent("gemini"))
        } finally {
            Catalog.shared = before
        }
    }

    @Test fun theLinksLine() {
        assertEquals(LinkState.Fine, LinkState.of(ConnState.Online(true, 12.0), lost = false))
        assertEquals(LinkState.Connecting, LinkState.of(ConnState.Connecting, lost = false))
        assertEquals(LinkState.Offline, LinkState.of(ConnState.Connecting, lost = true))
        assertEquals(LinkState.Offline, LinkState.of(ConnState.Offline("no network"), lost = false))
        // The unpaired card says that one.
        assertEquals(LinkState.Fine, LinkState.of(ConnState.Unpaired, lost = true))
    }

    @Test fun theDemoHasItsSessionsAndChats() {
        val (list, seeds) = Demo.make(ru = false, now = 1_000_000_000_000)
        assertEquals(11, list.size)
        assertEquals(Status.BLOCKED, list.first { it.id == "demo:1" }.status)
        assertEquals(setOf("demo:1", "demo:2", "demo:3", Demo.UNREAD, "demo:1#toolu_demo"), seeds.filterValues { it.items.isNotEmpty() }.keys)
        assertEquals(listOf("Mau", "Notes", "Website"), SessionList.groups(list.sortedByDescending { it.sortMs }).map { it.name })
        assertEquals("Заметки", Demo.make(ru = true).first.first { it.id == "demo:3" }.group)
    }
}
