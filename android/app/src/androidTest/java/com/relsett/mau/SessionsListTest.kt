package com.relsett.mau

import android.app.LocaleManager
import android.os.Build
import android.os.LocaleList
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertContentDescriptionEquals
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The sessions list against the demo (MauDemoTests and MauUITests on iOS): the tabs, the holders
 * hidden in Settings, search,
 * folds, unread marks, limits, rename and close, the computers above the list, the empty list.
 */
@RunWith(AndroidJUnit4::class)
class SessionsListTest {
    @get:Rule val compose = createEmptyComposeRule()

    /** Every test starts on Recent, every computer. */
    @Before fun fresh() {
        Ui.freshList()
    }

    private fun rows() = compose.onAllNodes(hasTestTag("session-row"), useUnmergedTree = true).fetchSemanticsNodes().size

    /** Says `words`, itself (merged) or in a part of it. */
    private fun says(words: String) = hasText(words, substring = true) or hasAnyDescendant(hasText(words, substring = true))

    private fun row(title: String) = hasTestTag("session-row") and says(title)

    private fun ComposeTestRule.gone(tag: String, text: String? = null, ms: Long = 10_000) = waitUntil(ms) {
        val m = if (text == null) hasTestTag(tag) else hasTestTag(tag) and says(text)
        onAllNodes(m, useUnmergedTree = true).fetchSemanticsNodes().isEmpty()
    }

    private fun scrollTo(m: SemanticsMatcher) {
        compose.onNode(hasTestTag("sessions")).performScrollToNode(m)
    }

    @Test fun recentSections() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("session-row")
            for (title in listOf("Waiting for you", "New replies", "Working", "Others")) {
                scrollTo(hasText(title))
            }
            scrollTo(row("Relay reconnect backoff"))
        }
    }

    /**
     * Recent first, on the left, the one the app opens with; Herdr's tab lists its workspaces,
     * and there is none for a holder with no sessions; the choice is kept.
     */
    @Test fun recentAndWorkspaces() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("tab-recent")
            compose.tag("tab-recent").assertIsSelected()
            val recent = compose.tag("tab-recent").fetchSemanticsNode().boundsInRoot
            val herdr = compose.tag("tab-herdr").fetchSemanticsNode().boundsInRoot
            assertTrue("Recent is not on the left", recent.left < herdr.left)
            compose.onAllNodes(hasTestTag("tab-tmux"), useUnmergedTree = true).assertCountEquals(0)
            compose.waitFor("session-row")
            compose.onAllNodes(hasTestTag("workspace"), useUnmergedTree = true).assertCountEquals(0)
            // The question waits on top, the time on each card.
            compose.waitForText("Fix flaky login test on CI")
            compose.tag("tab-herdr").performClick()
            compose.tag("tab-herdr").assertIsSelected()
            compose.waitFor("workspace", "Mau")
        }
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("tab-herdr")
            compose.tag("tab-herdr").assertIsSelected()
            compose.waitFor("workspace")
            compose.tag("tab-recent").performClick()
            compose.tag("tab-recent").assertIsSelected()
        }
    }

    /**
     * Sessions in Herdr and in tmux: a tab for each, each holding only its own sessions in its own
     * workspaces (tmux's by its session's name), Recent with all of them; a holder hidden in Settings
     * leaves the tabs and Recent, and the last one shown can't be hidden.
     */
    @Test fun holderTabs() {
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_TMUX" to "1").use {
            compose.waitFor("tab-tmux")
            val herdr = compose.tag("tab-herdr").fetchSemanticsNode().boundsInRoot
            val tmux = compose.tag("tab-tmux").fetchSemanticsNode().boundsInRoot
            assertTrue("Herdr's tab is not before tmux's", herdr.left < tmux.left)
            scrollTo(row("Nightly backup script"))
            compose.tag("sessions").performScrollToIndex(0)
            compose.waitFor("session-row", "Fix flaky login test on CI")
            compose.tag("tab-tmux").performClick()
            compose.waitFor("workspace", "ops")
            compose.onAllNodes(row("Fix flaky login test on CI"), useUnmergedTree = true).assertCountEquals(0)
            compose.onNode(hasTestTag("workspace") and says("ops"), useUnmergedTree = true).performClick()
            compose.waitFor("session-row", "Disk usage report")
            compose.onAllNodes(row("Fix flaky login test on CI"), useUnmergedTree = true).assertCountEquals(0)
            compose.tag("back").performClick()
            compose.waitFor("tab-herdr")
            compose.tag("tab-herdr").performClick()
            compose.waitFor("session-row", "Fix flaky login test on CI")
            compose.onAllNodes(row("Nightly backup script"), useUnmergedTree = true).assertCountEquals(0)

            // Hide tmux.
            compose.tag("menu").performClick()
            compose.waitFor("holder-tmux")
            compose.tag("holder-tmux").assertIsOn().performClick()
            compose.tag("holder-tmux").assertIsOff()
            compose.tag("holder-herdr").assertIsNotEnabled()
            compose.tag("back").performClick()
            compose.waitFor("tab-herdr")
            compose.onAllNodes(hasTestTag("tab-tmux"), useUnmergedTree = true).assertCountEquals(0)
            compose.tag("tab-recent").performClick()
            compose.waitFor("session-row", "Fix flaky login test on CI")
            compose.onAllNodes(row("Nightly backup script"), useUnmergedTree = true).assertCountEquals(0)
        }
        // Kept for the next launch; shown again.
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_TMUX" to "1").use {
            compose.waitFor("session-row", "Fix flaky login test on CI")
            compose.onAllNodes(hasTestTag("tab-tmux"), useUnmergedTree = true).assertCountEquals(0)
            compose.tag("menu").performClick()
            compose.waitFor("holder-tmux")
            compose.tag("holder-tmux").assertIsOff().performClick()
            compose.tag("holder-herdr").assertIsEnabled()
            compose.tag("back").performClick()
            compose.waitFor("tab-tmux")
        }
    }

    /** Five tabs (Recent and four holders) keep full labels and scroll sideways instead of crowding. */
    @Test fun manyHolderTabsScrollWithoutCrowding() {
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_HOLDERS" to "1").use {
            val ids = listOf("tab-recent", "tab-herdr", "tab-herdr-gui", "tab-codex-app", "tab-tmux")
            for (id in ids) compose.waitFor(id)
            val spans = ids.map {
                val n = compose.tag(it).fetchSemanticsNode()
                n.positionInRoot.x to (n.positionInRoot.x + n.size.width)
            }
            for (i in 0 until spans.lastIndex) {
                assertTrue("${ids[i]} overlaps ${ids[i + 1]}", spans[i].second <= spans[i + 1].first)
            }
            compose.tag("tab-tmux").performScrollTo().performClick()
            compose.tag("tab-tmux").assertIsSelected()
            compose.waitFor("workspace", "ops")
            compose.tag("tab-recent").performScrollTo().performClick()
            compose.tag("tab-recent").assertIsSelected()
            compose.waitFor("session-row", "Fix flaky login test on CI")
        }
    }

    /** Settings has no Sessions section while the sessions are in one holder. */
    @Test fun noHoldersToHideWithOne() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("menu")
            compose.tag("menu").performClick()
            compose.waitFor("menu-voice")
            compose.onAllNodes(hasTestTag("holder-herdr"), useUnmergedTree = true).assertCountEquals(0)
        }
    }

    /** test15_search: a word finds its session, a word in nothing finds nothing. */
    @Test fun search() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("session-row")
            compose.tag("search").performTextInput("flaky")
            compose.waitUntil(5_000) { rows() == 1 }
            compose.waitFor("session-row", "Fix flaky login test on CI")
            // The folder and the agent count too; an old session is found as well.
            compose.tag("search").performTextReplacement("notes codex")
            compose.waitFor("session-row", "Trip packing list")
            compose.tag("search").performTextReplacement("zzz")
            compose.waitUntil(5_000) { rows() == 0 }
            compose.waitFor("no-results", "zzz")
            compose.tag("search-clear").performClick()
            compose.waitFor("session-row")
            // The usage line is back with no search.
            compose.waitFor("usage")
        }
    }

    /**
     * test31_workspaceOpens: a workspace opens only its own sessions, old ones too, newest first;
     * Back returns to the list.
     */
    @Test fun workspaceOpens() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("tab-herdr")
            compose.tag("tab-herdr").performClick()
            val mau = hasTestTag("workspace") and says("Mau")
            scrollTo(mau)
            compose.onNode(mau, useUnmergedTree = true).performClick()
            compose.waitFor("session-row", "Relay reconnect backoff")
            compose.onAllNodes(hasTestTag("tab-herdr"), useUnmergedTree = true).assertCountEquals(0)
            compose.onAllNodes(row("Release notes"), useUnmergedTree = true).assertCountEquals(0)
            scrollTo(row("Whisper warm-up on launch"))
            scrollTo(row("Pairing QR one-time secret"))
            compose.tag("back").performClick()
            compose.waitFor("workspace", "Mau")
        }
    }

    /** A workspace whose last session closes elsewhere closes too, back to the holder's tab. */
    @Test fun workspaceGoneGoesBack() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("tab-herdr")
            compose.tag("tab-herdr").performClick()
            val notes = hasTestTag("workspace") and says("Notes")
            scrollTo(notes)
            compose.onNode(notes, useUnmergedTree = true).performClick()
            compose.waitFor("session-row", "Trip packing list")
            Ui.model("MAU_DEMO" to "1") { m ->
                m.list.sessions.value.filter { it.cwd == "/Users/me/notes" }.forEach { m.list.remove(it.id) }
            }
            compose.waitFor("tab-herdr")
            compose.onAllNodes(hasTestTag("workspace") and says("Notes"), useUnmergedTree = true).assertCountEquals(0)
        }
    }

    /** A workspace keeps your place through a chat and back, and through going back to the list. */
    @Test fun keepsPlaceInLongWorkspace() {
        val flags = arrayOf("MAU_DEMO" to "1", "MAU_DEMO_MANY" to "1")
        Ui.launch(*flags).use {
            compose.waitFor("tab-herdr")
            compose.tag("tab-herdr").performClick()
            val mau = hasTestTag("workspace") and says("Mau")
            scrollTo(mau)
            compose.onNode(mau, useUnmergedTree = true).performClick()
            val deep = row("Notes #20")
            compose.waitFor("session-row")
            scrollTo(deep)
            fun location() = compose.onNode(deep, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot.top
            val top = location()
            compose.onNode(deep, useUnmergedTree = true).performClick()
            compose.waitFor("session")
            // A row above us disappears while we are away.
            Ui.model(*flags) { it.list.remove("demo:many1") }
            compose.tag("back").performClick()
            compose.waitFor("session-row", "Notes #20")
            assertEquals(top, location(), 2f)
            compose.tag("back").performClick()
            compose.waitFor("workspace", "Mau")
            compose.onNode(mau, useUnmergedTree = true).performClick()
            compose.waitFor("session-row", "Notes #20")
            assertEquals(top, location(), 2f)
        }
    }

    /** test10_unreadMark: a reply you have not read is marked until the session is opened. */
    @Test fun unreadMark() {
        Ui.launch("MAU_DEMO" to "1").use {
            val pi = row("Speed up search on the docs site")
            compose.waitFor("session-row", "Speed up search on the docs site")
            compose.onAllNodes(hasTestTag("unread"), useUnmergedTree = true).assertCountEquals(1)
            compose.onAllNodes(hasTestTag("unread") and hasAnyAncestor(pi), useUnmergedTree = true).assertCountEquals(1)
            compose.onNode(pi, useUnmergedTree = true).performClick()
            compose.waitFor("session")
            compose.waitForText("Speed up search on the docs site")
            compose.tag("back").performClick()
            compose.waitFor("session-row")
            compose.onAllNodes(hasText("New replies")).assertCountEquals(0)
            scrollTo(pi)
            compose.onAllNodes(hasTestTag("unread"), useUnmergedTree = true).assertCountEquals(0)
        }
    }

    /** What is left of each account, always there; a tap opens every limit, those of an agent the app does not know too. */
    @Test fun limits() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("usage")
            compose.tag("usage").assertContentDescriptionEquals("Left: Claude 39%, Codex 12%, Kimi $12")
            compose.tag("usage").performClick()
            compose.waitFor("limit", "5 hours")
            compose.waitForText("Tokens in 7 days")
            compose.onNode(hasTestTag("limit") and says("K2 · Month")).performScrollTo()
        }
    }

    /** test12_renameAndClose, against the demo: from the long press, with the iOS words. */
    @Test fun renameAndClose() {
        Ui.launch("MAU_DEMO" to "1").use {
            val relay = row("Relay reconnect backoff")
            compose.waitFor("session-row")
            scrollTo(relay)
            compose.onNode(relay, useUnmergedTree = true).performTouchInput { longClick() }
            compose.waitFor("menu-rename")
            compose.tag("menu-rename").performClick()
            compose.waitFor("rename-field")
            // Focused at once, the keyboard up, as the iPhone's alert opens.
            compose.waitUntil(5_000) { runCatching { compose.tag("rename-field").assertIsFocused() }.isSuccess }
            compose.tag("rename-field").performTextReplacement("Backoff, renamed")
            compose.tag("rename-save").performClick()
            compose.waitFor("session-row", "Backoff, renamed")
            // An empty name gives back the agent's own.
            compose.onNode(row("Backoff, renamed"), useUnmergedTree = true).performTouchInput { longClick() }
            compose.waitFor("menu-rename")
            compose.tag("menu-rename").performClick()
            compose.waitFor("rename-field")
            compose.tag("rename-field").performTextReplacement("")
            compose.waitForText(Ui.string(R.string.list_agents_name))
            compose.tag("rename-save").performClick()
            compose.waitFor("session-row", "Relay reconnect backoff")

            compose.onNode(relay, useUnmergedTree = true).performTouchInput { longClick() }
            compose.waitFor("menu-close")
            compose.tag("menu-close").performClick()
            // Asked first, under the session's name.
            compose.waitFor("confirm-close", "Close session")
            compose.tag("confirm-close").performClick()
            compose.gone("session-row", "Relay reconnect backoff")
        }
    }

    /** The swipe actions (iOS's trailing ones): Rename and Close under the card, Close asked first. */
    @Test fun swipeActions() {
        Ui.launch("MAU_DEMO" to "1").use {
            val relay = row("Relay reconnect backoff")
            compose.waitFor("session-row")
            scrollTo(relay)
            compose.onNode(relay, useUnmergedTree = true).performTouchInput { swipeLeft() }
            compose.waitFor("swipe-rename")
            compose.tag("swipe-rename").performClick()
            compose.waitFor("rename-field")
            compose.tag("rename-field").performTextReplacement("Backoff, swiped")
            compose.tag("rename-save").performClick()
            compose.waitFor("session-row", "Backoff, swiped")
            // Put back where it was, the actions gone with it.
            compose.gone("swipe-rename")
            // A tap on a swiped card closes it, not the session behind it.
            val swiped = row("Backoff, swiped")
            compose.onNode(swiped, useUnmergedTree = true).performTouchInput { swipeLeft() }
            compose.waitFor("swipe-close")
            compose.onNode(swiped, useUnmergedTree = true).performClick()
            compose.gone("swipe-close")
            compose.onAllNodes(hasTestTag("session"), useUnmergedTree = true).assertCountEquals(0)
            // One card open at a time: another swiped puts the first back.
            scrollTo(row("Release notes"))
            compose.onNode(row("Release notes"), useUnmergedTree = true).performTouchInput { swipeLeft() }
            compose.waitFor("swipe-close")
            compose.onNode(swiped, useUnmergedTree = true).performTouchInput { swipeLeft() }
            compose.waitUntil(5_000) { compose.onAllNodes(hasTestTag("swipe-close"), useUnmergedTree = true).fetchSemanticsNodes().size == 1 }
            compose.tag("swipe-close").performClick()
            compose.waitFor("confirm-close", "Close session")
            compose.tag("confirm-close").performClick()
            compose.gone("session-row", "Backoff, swiped")
        }
    }

    /** The computers above the list: all, each with its dot, one at a time, each with its own empty list. */
    @Test fun hostRow() {
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_HOSTS" to "1").use {
            compose.waitFor("host-chip", "All computers")
            compose.onAllNodes(hasTestTag("host-chip"), useUnmergedTree = true).assertCountEquals(3)
            compose.onAllNodes(hasTestTag("host-online"), useUnmergedTree = true).assertCountEquals(2)
            // Another computer's cards say where they are.
            compose.waitFor("session-row", "Server · ops")
            compose.onNode(hasTestTag("host-chip") and says("Server"), useUnmergedTree = true).performClick()
            compose.gone("session-row", "Fix flaky login test on CI")
            compose.waitFor("session-row", "Nightly backup check")
            // The limits are the primary's.
            compose.onAllNodes(hasTestTag("usage"), useUnmergedTree = true).assertCountEquals(0)
            compose.onNode(hasTestTag("host-chip") and says("MacBook"), useUnmergedTree = true).performClick()
            compose.gone("session-row", "Nightly backup check")
            compose.waitFor("session-row", "Fix flaky login test on CI")
            // Nothing left on Server: its own empty list.
            compose.onNode(hasTestTag("host-chip") and says("Server"), useUnmergedTree = true).performClick()
            // Another computer's session renames too.
            compose.waitFor("session-row", "Nightly backup check")
            compose.onNode(row("Nightly backup check"), useUnmergedTree = true).performTouchInput { longClick() }
            compose.waitFor("menu-rename")
            compose.tag("menu-rename").performClick()
            compose.waitFor("rename-field")
            compose.tag("rename-field").performTextReplacement("Backups, renamed")
            compose.tag("rename-save").performClick()
            compose.waitFor("session-row", "Backups, renamed")
            for (title in listOf("Backups, renamed", "Rotate the TLS certificates")) {
                compose.waitFor("session-row", title)
                compose.onNode(row(title), useUnmergedTree = true).performTouchInput { longClick() }
                compose.waitFor("menu-close")
                compose.tag("menu-close").performClick()
                compose.waitFor("confirm-close")
                compose.tag("confirm-close").performClick()
                compose.gone("session-row", title)
            }
            compose.waitFor("host-empty", "No agents on Server yet")
            compose.onNode(hasTestTag("host-chip") and says("All computers"), useUnmergedTree = true).performClick()
            compose.waitFor("session-row", "Fix flaky login test on CI")
        }
    }

    /** MauDemoTests.testEmptyListAfterPairing, in English and Russian. */
    @Test fun emptyListAfterPairing() {
        // The app's own language is set per app from Android 13 on.
        assumeTrue(Build.VERSION.SDK_INT >= 33)
        val locales = Ui.context.getSystemService(LocaleManager::class.java)
        try {
            for ((lang, title, button) in listOf(Triple("en", "No agents yet", "Start agent"), Triple("ru", "Пока нет агентов", "Запустить агента"))) {
                InstrumentationRegistry.getInstrumentation().runOnMainSync { locales.applicationLocales = LocaleList.forLanguageTags(lang) }
                Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_EMPTY" to "1").use {
                    compose.waitFor("sessions-empty", title)
                    compose.waitForText("tmux")
                    compose.waitFor("empty-start", button)
                    compose.tag("empty-start").performClick()
                }
            }
        } finally {
            InstrumentationRegistry.getInstrumentation().runOnMainSync { locales.applicationLocales = LocaleList.getEmptyLocaleList() }
        }
    }
}
