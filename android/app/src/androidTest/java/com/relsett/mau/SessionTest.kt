package com.relsett.mau

import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The session screen and its chat against the demo (MauUITests and MauDemoTests of the iPhone app,
 * named after them), with no computer.
 */
@RunWith(AndroidJUnit4::class)
class SessionTest {
    @get:Rule val compose = createEmptyComposeRule()

    @Before fun fresh() = Ui.freshList()

    private fun gone(tag: String, ms: Long = 10_000) = compose.waitUntil(ms) {
        compose.onAllNodes(hasTestTag(tag), useUnmergedTree = true).fetchSemanticsNodes().isEmpty()
    }

    private fun count(tag: String) = compose.onAllNodes(hasTestTag(tag), useUnmergedTree = true).fetchSemanticsNodes().size

    private fun open(id: String, vararg extras: Pair<String, String>) =
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_OPEN" to id, *extras)

    /** test1_listOpensSessionInChat: a tap on the list opens the session's chat. */
    @Test fun listOpensSessionInChat() {
        Ui.launch("MAU_DEMO" to "1").use {
            compose.waitFor("session-row")
            val row = hasTestTag("session-row") and hasAnyDescendant(hasText("Release notes", substring = true))
            compose.tag("sessions").performScrollToNode(row)
            compose.onNode(row, useUnmergedTree = true).performClick()
            compose.waitFor("session")
            compose.waitFor("message", "page to send")
            compose.waitFor("user-message", "Write the release notes")
            compose.tag("back").performClick()
            compose.waitFor("session-row")
        }
    }

    /** MauDemoTests.testPeerMessageShowsSenderBadge: a peer message shows its sender badge, not raw <hc> XML. */
    @Test fun peerMessageShowsSenderBadge() {
        open("demo:1", "MAU_DEMO_PEER" to "1").use {
            compose.waitFor("peer-message", "DONE [03-dynamic-packages]")
            compose.waitFor("peer-from", "t77")
            compose.onAllNodes(hasText("<hc", substring = true), useUnmergedTree = true).assertCountEquals(0)
        }
    }

    /** MauDemoTests.testRunCommandAndCopy: ▶ sends the command once; again only when asked. Messages copy. */
    @Test fun runCommandAndCopy() {
        open("demo:3").use {
            compose.waitFor("run-command")
            // The block's command and the one in the text; not the template.
            assertEquals(2, count("run-command"))
            val publish = hasTestTag("run-command") and hasAnyDescendant(hasText("scripts/publish-notes 2.4"))
            compose.onNode(publish, useUnmergedTree = true).performClick()
            // A block that is only the command shows as its button: the one text is your message, at the end.
            compose.waitFor("user-message", "! scripts/publish-notes 2.4")
            compose.onAllNodes(hasTestTag("run-command") and hasStateDescription(Ui.string(R.string.sent)), useUnmergedTree = true).assertCountEquals(1)
            compose.onNode(publish, useUnmergedTree = true).performClick()
            compose.waitFor("run-again")
            compose.tag("run-again").performClick()
            compose.waitUntil(10_000) {
                compose.onAllNodes(hasTestTag("user-message") and hasAnyDescendant(hasText("! scripts/publish-notes 2.4")), useUnmergedTree = true).fetchSemanticsNodes().size == 2
            }
            // The agent's message: select a part of it, without the Markdown marks.
            compose.onNode(hasTestTag("message") and hasAnyDescendant(hasText("page online", substring = true)), useUnmergedTree = true).performTouchInput { longClick() }
            compose.waitFor("menu-select")
            compose.tag("menu-select").performClick()
            compose.waitFor("select-text", "! scripts/publish-notes 2.4")
            compose.onAllNodes(hasText("```", substring = true), useUnmergedTree = true).assertCountEquals(0)
            compose.tag("bar-close").performClick()
            gone("select-text")
            // Yours: copy.
            compose.onAllNodes(hasTestTag("user-message"), useUnmergedTree = true)[1].performTouchInput { longClick() }
            compose.waitFor("menu-copy")
            compose.tag("menu-copy").performClick()
        }
    }

    /** test8_opensAtBottomAndJumps: the chat opens at its end; up, the button takes it down in one tap. */
    @Test fun opensAtBottomAndJumps() {
        open("demo:4", "MAU_DEMO_LONG" to "1").use {
            compose.waitFor("message", "A longer paragraph")
            compose.waitForText("Turn 59: go on")
            assertEquals(0, count("to-bottom"))
            repeat(4) { compose.tag("chat").performTouchInput { swipeDown() } }
            compose.waitFor("to-bottom")
            compose.tag("to-bottom").performClick()
            gone("to-bottom", 5_000)
            compose.waitForText("Turn 59: go on")
        }
    }

    /** test22_newsWhileReadingKeepsPlace and test23_newsAtTheEndFollows: news while reading is counted, at the end followed. */
    @Test fun newsWhileReadingIsCounted() {
        open("demo:4", "MAU_DEMO_LONG" to "1", "MAU_DEMO_LATER" to "1").use {
            compose.waitForText("Turn 59: go on")
            repeat(3) { compose.tag("chat").performTouchInput { swipeDown() } }
            compose.waitFor("to-bottom")
            // Messages come while you read: the button says how many.
            compose.waitUntil(10_000) {
                compose.onAllNodes(hasTestTag("to-bottom"), useUnmergedTree = true).fetchSemanticsNodes()
                    .any { (it.config.getOrNull(SemanticsProperties.StateDescription) ?: "0") != "0" }
            }
            compose.tag("to-bottom").performClick()
            compose.waitForText("Later message 3", 15_000)
            gone("to-bottom", 5_000)
        }
    }

    /** test11_planAndMeta, testWaitingCardAndThePlanInTheWorkingLine: the plan in the working line, the model under the title, the settings. */
    @Test fun planAndMeta() {
        open("demo:2").use {
            compose.waitFor("working")
            compose.waitFor("plan", "/4 · ")
            assertEquals(1, count("plan"))
            compose.waitFor("stop")
            compose.tag("plan").performClick()
            compose.waitFor("plan-steps", "Check dark mode")
            compose.waitFor("meta-line", "gpt-6-astra")
            compose.tag("session-header").performClick()
            compose.waitFor("session-settings")
            compose.tag("session-settings").performClick()
            compose.waitForText(Ui.string(R.string.context))
            // Codex switches its model between turns only.
            compose.waitForText(Ui.string(R.string.model_when_done))
        }
    }

    /** testWorkingSaysItsOwnWordsAndTheTitleFits: "Working…" in our words, not the agent's status line. */
    @Test fun workingSaysItsOwnWords() {
        open("demo:2").use {
            compose.waitFor("working", Ui.string(R.string.working_dots))
            compose.onAllNodes(hasText("Working 42s", substring = true), useUnmergedTree = true).assertCountEquals(0)
        }
    }

    /** test7_stopInterrupts: Stop interrupts the agent, and goes. */
    @Test fun stopInterrupts() {
        open("demo:2").use {
            compose.waitFor("stop")
            compose.tag("stop").performClick()
            gone("stop")
        }
    }

    /** test20_background: what runs in the background is listed, and its output opens. */
    @Test fun background() {
        open("demo:2").use {
            compose.waitFor("plan")
            compose.tag("plan").performClick()
            compose.waitFor("background-tasks")
            compose.waitFor("background-task", "Run the UI test suite")
            compose.onAllNodes(hasTestTag("background-task"), useUnmergedTree = true)[0].performClick()
            compose.waitFor("task-output", "test40")
        }
    }

    /** test17_subagent: a subagent's card opens its own chat, which takes no messages. */
    @Test fun subagent() {
        open("demo:1").use {
            compose.waitFor("subagent", "Find recent CI failures")
            compose.tag("subagent").performClick()
            compose.waitFor("subagent-screen")
            compose.waitFor("message", "Two of the last 50 runs")
            compose.tag("back").performClick()
            compose.waitFor("subagent")
        }
    }

    /** test18_recap. */
    @Test fun recap() {
        open("demo:3", "MAU_DEMO_RECAP" to "1").use {
            compose.waitFor("recap", "the release notes are written")
        }
    }

    /** test19_remoteImage: a picture the agent names shows under its message and opens full screen. */
    @Test fun remoteImage() {
        open("demo:3", "MAU_DEMO_PICTURE" to "1").use {
            compose.waitUntil(15_000) {
                compose.onAllNodes(hasTestTag("remote-image-loaded"), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
            }
            compose.tag("remote-image").performClick()
            compose.waitFor("full-picture")
            compose.tag("close-picture").performClick()
            gone("full-picture")
        }
    }

    /** test28_mode: the agent's mode from the session's settings, in its computer's words under the title. */
    @Test fun mode() {
        open("demo:1").use {
            compose.waitFor("meta-line", Catalog.shared.word("mode.plan"))
            compose.tag("session-header").performClick()
            compose.tag("session-settings").performClick()
            compose.waitFor("mode-default")
            compose.tag("mode-default").performClick()
            compose.tag("settings-done").performClick()
            compose.waitUntil(10_000) {
                compose.onAllNodes(hasTestTag("meta-line") and hasText(Catalog.shared.word("mode.plan"), substring = true), useUnmergedTree = true).fetchSemanticsNodes().isEmpty()
            }
            compose.waitFor("meta-line", "Opus 5.5")
        }
    }

    /** test29_changes: after a turn with edits, the changed files are one tap away with their diffs. */
    @Test fun changes() {
        open("demo:3").use {
            compose.waitFor("changes")
            compose.tag("changes").performClick()
            compose.waitFor("changed-file-open", "release-notes.md")
            compose.waitForText("+# Mau 2.4")
            assertTrue(count("changed-file-open") == 2)
            // Done where iOS has it: on the right.
            val done = compose.tag("bar-close").fetchSemanticsNode().boundsInRoot
            assertTrue("Done is not on the right", done.left > Ui.context.resources.displayMetrics.widthPixels / 2)
            compose.tag("bar-close").performClick()
            gone("changes-list")
        }
    }
}
