package com.relsett.mau

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import com.relsett.mau.ui.FileScreen
import com.relsett.mau.ui.SessionFilesScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The files the demo's "Release notes" agent wrote (MauDemoTests.testAgentFiles on iOS). */
@RunWith(AndroidJUnit4::class)
class FilesTest {
    @get:Rule val compose = createComposeRule()

    private fun demo(): AppModel {
        lateinit var m: AppModel
        InstrumentationRegistry.getInstrumentation().runOnMainSync { m = AppModel.demoModel(ru = false) }
        return m
    }

    @Test fun theSessionsFilesOpen() {
        val m = demo()
        val open = androidx.compose.runtime.mutableStateOf<String?>(null)
        compose.setContent {
            OnPage {
                val path = open.value
                if (path == null) SessionFilesScreen(m, "demo:3", back = {}, open = { open.value = it })
                else FileScreen(m, "demo:3", path, back = { open.value = null })
            }
        }
        compose.waitFor("session-file")
        compose.onAllNodesWithTag("session-file", useUnmergedTree = true).assertCountEquals(2)
        Shots.take("files-list")
        // The latest first: the page, then the notes.
        compose.onAllNodesWithTag("session-file", useUnmergedTree = true)[1].performClick()
        compose.waitForText("Mau 2.4")
        // Markdown as the chat shows it: the heading without its marks.
        compose.waitFor("file-markdown")
        compose.onAllNodes(androidx.compose.ui.test.hasText("# Mau 2.4", substring = true), useUnmergedTree = true).assertCountEquals(0)
        compose.waitFor("file-share")
        Shots.take("files-markdown")
        compose.tag("back").performClick()
        compose.onAllNodesWithTag("session-file", useUnmergedTree = true)[0].performClick()
        // A page: nothing from the web until asked; then the button goes.
        compose.waitFor("file-remote")
        Shots.take("files-page")
        if (InstrumentationRegistry.getArguments().getString("hold") == "1") Thread.sleep(8000)
        compose.tag("file-remote").performClick()
        compose.waitUntil(5_000) { compose.onAllNodesWithTag("file-remote", useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }
    }

    @Test fun aFileTheAgentNeverNamedDoesNotOpen() {
        val m = demo()
        compose.setContent { OnPage { FileScreen(m, "demo:3", "/Users/me/.ssh/id_ed25519", back = {}) } }
        compose.waitFor("file-failed")
        compose.waitForText(Ui.string(R.string.cant_open_file))
    }

    @Test fun noFiles() {
        val m = demo()
        compose.setContent { OnPage { SessionFilesScreen(m, "demo:5", back = {}, open = {}) } }
        compose.waitFor("no-files")
    }
}
