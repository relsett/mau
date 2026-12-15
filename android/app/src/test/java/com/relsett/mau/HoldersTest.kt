package com.relsett.mau

import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.Status
import com.relsett.mau.ui.ListPrefs
import org.junit.Assert.assertEquals
import org.junit.Test

/** The holders' tabs in the computer's order, and hiding them (HoldersTests on iOS). */
class HoldersTest {
    private var n = 0
    private fun s(backend: String, cwd: String = "/a", holderGroup: String? = null, order: UInt = 0u, id: String = "s${n++}") = SessionInfo(
        id = id, backend = backend, agent = "claude", title = "", cwd = cwd, status = Status.IDLE, activityMs = 0,
        hasChat = true, lastMessageMs = 1, lastReplyMs = 0, seenMs = 0, group = "", space = null, spaceOrder = order,
        holderGroup = holderGroup,
    )

    @Test fun tabsInTheirOrderAndOnlyWhereSessionsAre() {
        val order = listOf("herdr", "codex-app", "tmux")
        assertEquals(listOf("herdr", "tmux"), Holders.present(listOf(s("tmux"), s("herdr"), s("tmux")), order))
        assertEquals(listOf("codex-app", "tmux", "zellij"), Holders.present(listOf(s("zellij"), s("tmux"), s("codex-app")), order))
        assertEquals(emptyList<String>(), Holders.present(emptyList(), order))
        // None known: by name.
        assertEquals(listOf("herdr", "tmux"), Holders.present(listOf(s("tmux"), s("herdr")), emptyList()))
    }

    @Test fun theTabShownFallsBackToRecent() {
        assertEquals("tmux", ListPrefs.current("tmux", listOf("herdr", "tmux")))
        assertEquals("recent", ListPrefs.current("tmux", listOf("herdr")))
        // Workspaces, picked before the holders had tabs: the first holder's.
        assertEquals("herdr", ListPrefs.current("spaces", listOf("herdr", "tmux")))
        assertEquals("recent", ListPrefs.current("spaces", emptyList()))
    }

    @Test fun groupKeysKeepHoldersApart() {
        val tui = s("herdr").copy(space = "w1")
        val gui = s("herdr-gui").copy(space = "w1")
        val groups = SessionList.groups(listOf(tui, gui))
        assertEquals(2, groups.size)
        assertEquals("space:w1", groups.first().key) // Keep old folds.
    }

    @Test fun foldingResetsOnlyThatGroupsExpansion() {
        val prefs = ListPrefs(null)
        prefs.expand("space:w1", true)
        prefs.expand("mac2/space:w1", true)
        prefs.fold("space:w1", true)
        assertEquals(setOf("space:w1"), prefs.folded)
        assertEquals(setOf("mac2/space:w1"), prefs.expanded)
        prefs.fold("space:w1", false)
        assertEquals(emptySet<String>(), prefs.folded)
        assertEquals(setOf("mac2/space:w1"), prefs.expanded)
    }

    /** A holder hidden while another ran, now the only one there: shown, not an empty list. */
    @Test fun hidingNeverHidesEverything() {
        assertEquals(setOf("tmux"), Holders.hiding(setOf("tmux"), listOf(s("herdr"), s("tmux"))))
        assertEquals(emptySet<String>(), Holders.hiding(setOf("tmux"), listOf(s("tmux"))))
        assertEquals(emptySet<String>(), Holders.hiding(setOf("herdr", "tmux"), listOf(s("herdr"), s("tmux"))))
    }

    /** tmux's sessions by its own sessions, in the order tmux made them; a folder only from an older host. */
    @Test fun tmuxGroupsByItsSession() {
        val groups = SessionList.groups(listOf(
            s("tmux", "/u/ops/reports", "ops", 2u, id = "a"),
            s("tmux", "/u/web", "main", 1u, id = "b"),
            s("tmux", "/u/ops", "ops", 2u, id = "c"),
            s("tmux", "/u/old", id = "d"),
        ))
        assertEquals(listOf("main", "ops", "old"), groups.map { it.name })
        assertEquals(listOf("a", "c"), groups[1].sessions.map { it.id })
        assertEquals(listOf(false, false, true), groups.map { it.byFolder })
    }

    /** A Herdr that gives its spaces no number: they stay above the folders, the primary's first. */
    @Test fun spacesWithoutANumberStayAboveFolders() {
        fun space(id: String, sp: String, host: String? = null) = s("herdr", "/u/$sp", id = host?.let { HostID.qualify(id, it) } ?: id)
            .copy(space = sp, group = sp)
        val groups = SessionList.groups(listOf(s("tmux", "/u/x", id = "f"), space("a", "w2", "0123456789abcdef"), space("b", "w1")))
        assertEquals(listOf("w1", "w2", "x"), groups.map { it.name })
    }

    @Test fun theDemoHasTmuxOnlyWhenAsked() {
        val order = Demo.capabilities.holders.map { it.id }
        assertEquals(listOf("herdr"), Holders.present(Demo.make(ru = false).first, order))
        assertEquals(listOf("herdr", "tmux"), Holders.present(Demo.make(ru = false, flags = setOf("TMUX")).first, order))
    }
}
