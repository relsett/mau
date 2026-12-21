package com.relsett.mau

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import org.junit.Assert.assertTrue
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The sessions list against the demo (MAU_DEMO=1), with no computer. */
@RunWith(AndroidJUnit4::class)
class DemoTest {
    @get:Rule val compose = createEmptyComposeRule()

    @Before fun fresh() = Ui.freshList()

    @Test fun sessionsInTheirSpaces() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("session-row")
            compose.waitForText("Fix flaky login test on CI")
            compose.waitForText(Ui.string(R.string.waiting_answer))
            compose.tag("tab-herdr").performClick()
            // Herdr's spaces in its order (under the sessions that need you); titles without the agent's glyph.
            compose.onNode(hasTestTag("sessions")).performScrollToNode(hasTestTag("workspace") and hasText("Notes", substring = true))
            val mau = compose.onNode(hasTestTag("workspace") and hasText("Mau", substring = true)).fetchSemanticsNode().boundsInRoot
            val notes = compose.onNode(hasTestTag("workspace") and hasText("Notes", substring = true)).fetchSemanticsNode().boundsInRoot
            assertTrue("Notes before Mau", mau.top < notes.top)
            compose.onAllNodes(hasText("✳", substring = true), useUnmergedTree = true).assertCountEquals(0)
            // Online is not said.
            compose.onAllNodes(hasTestTag("connecting") or hasTestTag("offline"), useUnmergedTree = true).assertCountEquals(0)
        }
    }

    /** Launched as the demo there is no way to leave it; Computers is there, as on iOS. */
    @Test fun settingsOfTheDemo() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("menu")
            compose.tag("menu").performClick()
            compose.waitFor("settings")
            compose.onAllNodes(hasTestTag("settings-leave-demo"), useUnmergedTree = true).assertCountEquals(0)
            compose.waitFor("menu-hosts")
            compose.tag("back").performClick()
            compose.waitFor("session-row")
        }
    }

    @Test fun nothingRunningYet() {
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_EMPTY" to "1").use {
            compose.waitFor("sessions-empty")
            compose.waitForText(Ui.string(R.string.no_agents))
        }
    }

    /**
     * The computer stops answering: after its few seconds the line says so, with Try again; Try
     * again connects anew, so the line says Connecting… until it is lost once more.
     */
    @Test fun noConnection() {
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_LOST" to "1").use {
            compose.waitFor("connecting")
            compose.waitFor("offline", ms = 20_000)
            compose.tag("try-again").performClick()
            compose.waitFor("connecting")
            compose.waitFor("offline", ms = 20_000)
        }
    }
}
