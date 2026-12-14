package com.relsett.mau

import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.assertIsSelected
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

    private fun show(slowRecent: Boolean = false, preset: NewSessionPreset = NewSessionPreset()): AppModel {
        lateinit var m: AppModel
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            m = AppModel.demoModel(ru = false, slowRecent = slowRecent)
        }
        compose.setContent { OnPage { NewSessionScreen(m, preset, close = {}, onStart = { started = it }) } }
        return m
    }

    private fun tap(tag: String) = compose.tag(tag).performScrollTo().performClick()

    private fun row(tag: String, text: String) = compose.onNode(hasTestTag(tag) and (hasText(text, substring = true) or hasAnyDescendant(hasText(text, substring = true))), useUnmergedTree = true)

    @Test fun pickASpace() {
        show()
        compose.waitFor("space")
        tap("space")
        compose.waitFor("place-row", "Notes")
        row("place-row", "Notes").performScrollTo().performClick()
        compose.waitFor("space", "Herdr · Notes")
    }

    /** Where: the list's tab picks the holder; the list has each holder's spaces under its name (Herdr's after New workspace), then those without spaces. */
    @Test fun whereFromTheTab() {
        show(preset = NewSessionPreset(holder = "tmux"))
        compose.waitFor("space", "tmux")
        tap("space")
        compose.waitFor("place-row", "tmux")
        val rows = compose.onAllNodesWithTag("place-row").fetchSemanticsNodes()
            .map { n -> n.config.getOrNull(androidx.compose.ui.semantics.SemanticsProperties.Text)?.joinToString("") ?: "" }
        Shots.take("new-session-where")
        assertEquals(listOf("New workspace", "Mau", "Notes", "tmux"), rows)
        row("place-row", "New workspace").performScrollTo().performClick()
        compose.waitFor("space", "Herdr · New workspace")
    }

    /** Slow past conversations don't hold the folders, models and spaces back, nor does a trip to the Model list lose them. */
    @Test fun loadsAtOnce() {
        show(slowRecent = true)
        compose.waitFor("agent-claude")
        tap("agent-claude")
        compose.waitFor("space", ms = 4_000)
        compose.waitFor("folder-row", ms = 1_000)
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

    /** Other…: the computer's folders, one level at a time; Choose takes the one shown and ticks it. */
    @Test fun chooseAnotherFolder() {
        show()
        compose.waitFor("other-folder")
        tap("other-folder")
        compose.waitFor("browse-row", "src")
        Shots.take("new-session-browser")
        row("browse-row", "src").performScrollTo().performClick()
        compose.waitFor("browse-row", "notes")
        compose.tag("choose-folder").performClick()
        // Ticked, first among the recent ones.
        compose.waitFor("folder-row", "~/src")
        compose.onAllNodes(hasTestTag("folder-row") and isSelected(), useUnmergedTree = true).assertCountEquals(1)
        compose.onNode(hasTestTag("folder-row") and hasAnyDescendant(hasText("~/src")), useUnmergedTree = true).assertIsSelected()
    }

    @Test fun startWithAFirstMessage() {
        val m = show()
        compose.waitFor("folder-row")
        Shots.take("new-session")
        compose.tag("prompt").performScrollTo().performTextInput("Fix the login test")
        compose.tag("start").performClick()
        compose.waitUntil(5_000) { started != null }
        assertTrue(started!!.startsWith("demo:"))
        // It shows in the list at once.
        assertEquals("mau", m.list.info(started!!)?.title)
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
        show(preset = NewSessionPreset(folder = "/Users/me/elsewhere", space = "w2", name = "Notes"))
        compose.waitFor("folder-row", "elsewhere")
        compose.waitFor("space", "Notes")
        compose.waitForText("Notes")
    }
}
