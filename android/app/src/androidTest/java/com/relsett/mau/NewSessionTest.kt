package com.relsett.mau

import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import com.relsett.mau.ui.NewSessionPreset
import com.relsett.mau.ui.NewSessionScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** New Session against the demo (MauDemoTests' testNewSession* on iOS). */
@RunWith(AndroidJUnit4::class)
class NewSessionTest {
    @get:Rule val compose = createComposeRule()

    private var started: String? = null

    private fun show(slowRecent: Boolean = false, preset: NewSessionPreset = NewSessionPreset(), flags: Set<String> = emptySet(), hosts: Boolean = false): AppModel {
        lateinit var m: AppModel
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            m = AppModel.demoModel(ru = false, slowRecent = slowRecent, flags = flags, hosts = hosts)
        }
        compose.setContent { OnPage { NewSessionScreen(m, preset, close = {}, onStart = { started = it }) } }
        return m
    }

    private fun tap(tag: String) = compose.tag(tag).performScrollTo().performClick()

    private fun row(tag: String, text: String) = compose.onNode(hasTestTag(tag) and (hasText(text, substring = true) or hasAnyDescendant(hasText(text, substring = true))), useUnmergedTree = true)

    private fun none(tag: String) = compose.onAllNodesWithTag(tag, useUnmergedTree = true).assertCountEquals(0)

    private fun gone(tag: String) = compose.waitUntil(5_000) { compose.onAllNodesWithTag(tag, useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }

    private fun left(tag: String) = compose.tag(tag).fetchSemanticsNode().boundsInRoot.left

    /** A space is picked from its holder's list, shows on its row and brings its folder. */
    @Test fun pickASpace() {
        show()
        compose.waitFor("space")
        tap("space")
        compose.waitFor("place-row", "Notes")
        row("place-row", "Notes").performScrollTo().performClick()
        compose.waitFor("space", "Notes")
        compose.waitFor("folder", "~/notes")
    }

    /**
     * Where: the list's tab picks the holder on the switch under the agents; a Herdr's spaces are
     * a list with a new one last, which asks its name; the folder follows the space, and stays
     * where there is none to follow.
     */
    @Test fun whereFromTheTab() {
        show(preset = NewSessionPreset(holder = "tmux"))
        compose.waitFor("holder-tmux")
        compose.tag("holder-tmux").assertIsSelected()
        compose.waitFor("folder")
        none("space")
        none("prompt")
        tap("holder-herdr")
        compose.tag("holder-herdr").assertIsSelected()
        compose.waitFor("space", "Mau")
        compose.waitFor("folder", "~/src/mau")
        tap("space")
        compose.waitFor("place-row", "Notes")
        val rows = compose.onAllNodesWithTag("place-row").fetchSemanticsNodes()
            .map { n -> n.config.getOrNull(androidx.compose.ui.semantics.SemanticsProperties.Text)?.joinToString("") ?: "" }
        Shots.take("new-session-spaces")
        assertEquals(listOf("Mau", "Notes", "New workspace"), rows)
        row("place-row", "Notes").performScrollTo().performClick()
        compose.waitFor("space", "Notes")
        compose.waitFor("folder", "~/notes")
        none("space-name")
        // A new one: named here, in the folder it was in.
        tap("space")
        compose.waitFor("place-row", "New workspace")
        row("place-row", "New workspace").performScrollTo().performClick()
        compose.waitFor("space-name")
        compose.waitFor("space", "New")
        compose.waitFor("folder", "~/notes")
        Shots.take("new-session-new-space")
        // tmux has neither; the folder stays.
        tap("holder-tmux")
        gone("space")
        none("space-name")
        compose.waitFor("folder", "~/notes")
        // Back in Herdr the space is the first again, with its folder.
        tap("holder-herdr")
        compose.waitFor("space", "Mau")
        compose.waitFor("folder", "~/src/mau")
    }

    /** The Codex app is a place for Codex only, the first on its switch, without spaces; Codex started there is asked for as its own agent. */
    @Test fun theCodexAppIsAPlaceForCodex() {
        val m = show(flags = setOf("CODEX_APP"))
        compose.waitFor("agent-codex")
        tap("agent-claude")
        compose.waitFor("holder-herdr")
        none("agent-codex-app")
        none("holder-codex-app")
        tap("agent-codex")
        compose.waitFor("holder-codex-app")
        assertTrue("the Codex app is not first", left("holder-codex-app") < left("holder-herdr"))
        // In a terminal: its spaces.
        tap("holder-herdr")
        compose.waitFor("space")
        tap("holder-codex-app")
        compose.tag("holder-codex-app").assertIsSelected()
        gone("space")
        Shots.take("new-session-codex-app")
        // Claude has no Codex app; back on Codex it is picked still.
        tap("agent-claude")
        gone("holder-codex-app")
        tap("agent-codex")
        compose.waitFor("holder-codex-app")
        compose.tag("holder-codex-app").assertIsSelected()
        compose.waitFor("folder")
        compose.tag("start").performClick()
        compose.waitUntil(5_000) { started != null }
        assertEquals("codex-app", m.list.info(started!!)?.agent)
        assertEquals("codex-app", m.prefs.newSessionHolderOf("codex"))
    }

    /** A new space takes the name typed for it, and the next session goes where this one did. */
    @Test fun aNewSpaceAndWhereTheNextOneGoes() {
        val m = show()
        compose.waitFor("space")
        tap("space")
        compose.waitFor("place-row", "New workspace")
        row("place-row", "New workspace").performScrollTo().performClick()
        compose.waitFor("space-name")
        compose.tag("space-name").assertIsDisplayed().assertIsFocused().performTextInput("Returns")
        tap("folder")
        compose.waitFor("folder-row", "~/notes")
        row("folder-row", "~/notes").performScrollTo().performClick()
        compose.waitFor("space-name")
        compose.tag("space-name").assertIsNotFocused().assertTextContains("Returns")
        compose.tag("start").performClick()
        compose.waitUntil(5_000) { started != null }
        // It shows in the list at once, in the space asked for.
        assertEquals("new", m.list.info(started!!)?.space)
        assertEquals("herdr", m.prefs.newSessionHolder)
        assertEquals(listOf(started!!), m.prefs.newSessionLast("|herdr"))
    }

    @Test fun theWorkspaceNameStaysWithItsComputer() {
        show(hosts = true)
        fun newSpace() {
            compose.waitFor("space")
            tap("space")
            compose.waitFor("place-row", "New workspace")
            row("place-row", "New workspace").performScrollTo().performClick()
            compose.waitFor("space-name")
            compose.tag("space-name").assertIsFocused()
        }
        fun computer(name: String) {
            tap("host")
            compose.waitFor("host-choice", name)
            row("host-choice", name).performClick()
            compose.waitFor("host", name)
        }
        newSpace()
        compose.tag("space-name").performTextInput("Returns")
        computer("Server")
        newSpace()
        compose.tag("space-name").performTextInput("Other")
        compose.tag("space-name").assertTextContains("Other")
        computer("MacBook")
        newSpace()
        compose.tag("space-name").assertTextContains("Returns")
    }

    /** Slow past conversations don't hold the folders, models and spaces back, nor does a trip to the Model list lose them. */
    @Test fun loadsAtOnce() {
        show(slowRecent = true)
        compose.waitFor("agent-claude")
        tap("agent-claude")
        compose.waitFor("space", ms = 4_000)
        compose.waitFor("folder", ms = 1_000)
        compose.waitFor("model", ms = 1_000)
        compose.onAllNodesWithTag("past-session", useUnmergedTree = true).assertCountEquals(0)
        tap("model")
        compose.waitFor("model-row")
        Shots.take("new-session-models")
        compose.tag("back").performClick()
        compose.waitFor("past-session", ms = 30_000)
    }

    @Test fun pickAModel() {
        show()
        compose.waitFor("model")
        tap("model")
        compose.waitFor("model-row", "Sonnet")
        row("model-row", "Sonnet").performScrollTo().performClick()
        compose.waitFor("model", "Sonnet")
    }

    /** Folder → Other…: the computer's folders, one level at a time; Choose takes the one shown, back on the form, and ticks it among the recent ones. */
    @Test fun chooseAnotherFolder() {
        show()
        compose.waitFor("folder")
        tap("folder")
        compose.waitFor("folder-row")
        compose.waitFor("other-folder")
        tap("other-folder")
        compose.waitFor("browse-row", "src")
        Shots.take("new-session-browser")
        row("browse-row", "src").performScrollTo().performClick()
        compose.waitFor("browse-row", "notes")
        compose.tag("choose-folder").performClick()
        compose.waitFor("folder", "~/src")
        compose.waitFor("start")
        // Ticked, first among the recent ones.
        tap("folder")
        compose.waitFor("folder-row", "~/src")
        compose.onAllNodes(hasTestTag("folder-row") and isSelected(), useUnmergedTree = true).assertCountEquals(1)
        compose.onNode(hasTestTag("folder-row") and hasAnyDescendant(hasText("~/src")), useUnmergedTree = true).assertIsSelected()
    }

    /** Start opens the session; its first message is typed there, not here. */
    @Test fun startASession() {
        val m = show()
        compose.waitFor("folder")
        Shots.take("new-session")
        none("prompt")
        compose.tag("start").performClick()
        compose.waitUntil(5_000) { started != null }
        assertTrue(started!!.startsWith("demo:"))
        // It shows in the list at once.
        assertEquals("mau", m.list.info(started!!)?.title)
        assertTrue(m.store(started!!).outbox.isEmpty())
    }

    /** A past conversation picks up where it was, in its own folder. */
    @Test fun continueAPastConversation() {
        show()
        compose.waitFor("agent-claude")
        tap("agent-claude")
        compose.waitFor("past-session", "Fix flaky login test")
        row("past-session", "Fix flaky login test").performScrollTo().performClick()
        compose.waitUntil(5_000) { started != null }
    }

    /** A group's "New session here": its folder and space are chosen. */
    @Test fun aPresetFolderAndSpace() {
        show(preset = NewSessionPreset(folder = "/Users/me/elsewhere", space = "w2"))
        compose.waitFor("folder", "~/elsewhere")
        compose.waitFor("space", "Notes")
        // Another space brings its own folder.
        tap("space")
        compose.waitFor("place-row", "Mau")
        row("place-row", "Mau").performScrollTo().performClick()
        compose.waitFor("folder", "~/src/mau")
    }

    /** Tapping the already-selected holder keeps a preset folder instead of resetting to the default workspace. */
    @Test fun tappingSelectedHolderKeepsFolder() {
        show(preset = NewSessionPreset(folder = "/Users/me/elsewhere", holder = "herdr"))
        compose.waitFor("folder", "~/elsewhere")
        tap("holder-herdr")
        compose.waitFor("folder", "~/elsewhere")
    }
}
