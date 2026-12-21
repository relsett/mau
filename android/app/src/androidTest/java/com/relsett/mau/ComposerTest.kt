package com.relsett.mau

import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performScrollToNode
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The composer and answering against the demo (MauUITests of the iPhone app, named after them):
 * the demo's computer takes a message at once and has it in the chat a moment later.
 */
@RunWith(AndroidJUnit4::class)
class ComposerTest {
    @get:Rule val compose = createEmptyComposeRule()

    @Before fun fresh() = Ui.freshList()

    private fun gone(tag: String, ms: Long = 10_000) = compose.waitUntil(ms) {
        compose.onAllNodes(hasTestTag(tag), useUnmergedTree = true).fetchSemanticsNodes().isEmpty()
    }

    private fun open(id: String, vararg extras: Pair<String, String>) =
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_OPEN" to id, *extras)

    private fun type(text: String) {
        compose.waitFor("composer")
        compose.tag("composer").performTextInput(text)
    }

    /** test2_sendEchoes and test5_sentMessageStaysVisible: a message shows at once, then as the transcript has it. */
    @Test fun sendEchoes() {
        open("demo:3").use {
            type("hello there")
            compose.tag("send").performClick()
            compose.waitFor("outbox-text", "hello there", 3_000)
            compose.waitFor("user-message", "hello there")
            gone("outbox-text")
            // The field is empty again, and so is the draft.
            compose.tag("composer").assertTextEquals("")
        }
    }

    /** test3_choicesAnswer: a choice answers the question and the agent goes on. */
    @Test fun choicesAnswer() {
        open("demo:1").use {
            compose.waitFor("question", "LoginTests.swift")
            compose.waitFor("pending-change")
            compose.tag("choice-1").performClick()
            gone("question-card")
            compose.waitFor("working")
        }
    }

    /** test6_queuedWhileWorking and test21_sendNow: sent while Claude works, it is queued, and Send now pushes it. */
    @Test fun queuedWhileWorkingAndSendNow() {
        open("demo:1").use {
            compose.waitFor("choice-1")
            compose.tag("choice-1").performClick()
            compose.waitFor("stop")
            type("and also the logout test")
            compose.tag("send").performClick()
            compose.waitFor("outbox-sent", Ui.string(R.string.queued))
            compose.tag("send-now").performClick()
        }
    }

    @Test fun antigravityQuestions() {
        val launch = arrayOf("MAU_DEMO" to "1", "MAU_DEMO_OPEN" to "demo:1", "MAU_DEMO_AGY" to "1")
        Ui.launch(*launch).use {
            compose.waitFor("check-computer")
            gone("choice-1")
        }
        Ui.launch(*launch, "MAU_DEMO_FORM" to "1").use {
            compose.waitFor("form-question", "Which login flow")
            compose.tag("form-option-2").performClick()
            compose.waitFor("form-question", "Where should it run?")
            compose.tag("form-option-1").performClick()
            compose.tag("form-option-3").performClick()
            Ui.model(*launch, "MAU_DEMO_FORM" to "1") { it.store("demo:1").checkQuestion = true }
            gone("form-next")
            Ui.model(*launch, "MAU_DEMO_FORM" to "1") { it.store("demo:1").checkQuestion = false }
            compose.waitFor("form-question", "Where should it run?")
            compose.tag("form-next").performClick()
            Ui.settle(*launch, "MAU_DEMO_FORM" to "1") { it.store("demo:1").form == null }
            gone("form")
            gone("check-computer")
        }
    }

    /** test14_questionForm: one question at a time, a single pick moves on, several picks, then Answer. */
    @Test fun questionForm() {
        val launch = arrayOf("MAU_DEMO" to "1", "MAU_DEMO_OPEN" to "demo:1", "MAU_DEMO_FORM" to "1")
        Ui.launch(*launch).use {
            compose.waitFor("form-question", "Which login flow")
            compose.tag("form-option-2").performClick()
            compose.waitFor("form-question", "Where should it run?")
            compose.tag("form-option-1").performClick()
            compose.tag("form-option-3").performClick()
            compose.waitFor("form-next", Ui.string(R.string.answer))
            compose.tag("form-next").performClick()
            // The demo's computer takes the answers and works: wait for that in the model, not
            // on the screen (polling the screen meanwhile can lose the change; KNOWN-ISSUES).
            Ui.settle(*launch) { it.store("demo:1").let { s -> s.form == null && s.status == com.relsett.mau.core.Status.WORKING } }
            gone("form")
            compose.waitFor("working")
        }
    }

    @Test fun unconfirmedAnswerKeepsThePick() {
        val launch = arrayOf("MAU_DEMO" to "1", "MAU_DEMO_OPEN" to "demo:1", "MAU_DEMO_FORM" to "1")
        Ui.launch(*launch).use {
            compose.waitFor("form-question")
            compose.tag("form-option-2").performClick()
            compose.waitFor("form-option-3")
            compose.tag("form-option-3").performClick()
            // The computer takes the answer but the phone never hears the question go away.
            Ui.model(*launch) { checkNotNull(it.store("demo:1").watcher).stop() }
            compose.tag("form-next").performClick()
            Ui.settle(*launch) { it.store("demo:1").formSending }
            // The timeout runs on Compose's clock after the demo's real-time reply.
            compose.waitUntil(5_000) {
                compose.mainClock.advanceTimeBy(1_000)
                Ui.model(*launch) { !it.store("demo:1").formSending }
            }
            compose.waitFor("form-error", Ui.string(R.string.answer_unconfirmed))
            compose.tag("form-option-3").assertIsSelected()
            compose.tag("form-next").assertIsEnabled()
        }
    }

    /** test27_suggestions: "/" offers the agent's commands; one picked takes the word's place. */
    @Test fun suggestions() {
        open("demo:3").use {
            type("/co")
            compose.waitFor("suggestion-/compact")
            compose.tag("suggestion-/compact").performClick()
            compose.tag("composer").assertTextEquals("/compact ")
            gone("suggestions")
        }
    }

    /** test16_attachMenu: + offers a photo or a file. */
    @Test fun attachMenu() {
        open("demo:3").use {
            compose.waitFor("attach")
            compose.tag("attach").performClick()
            compose.waitFor("attach-photo")
            compose.waitFor("attach-file")
        }
    }

    /** test13_photo: a photo goes with the message and shows in its bubble. */
    @Test fun photo() {
        open("demo:3", "MAU_TEST_PHOTO" to "1").use {
            compose.waitFor("attached")
            type("look")
            compose.tag("send").performClick()
            gone("attached")
            compose.waitFor("user-message", "look")
            compose.waitUntil(10_000) {
                compose.onAllNodes(hasTestTag("photo"), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
            }
        }
    }

    /** A "No, and tell Claude…" answer waits for your words: the field is ready for them. */
    @Test fun refusalAsksForWords() {
        open("demo:1").use {
            compose.waitFor("choice-3")
            compose.tag("choice-3").performClick()
            compose.waitForText(Ui.string(R.string.message))
        }
    }

    /** The mic in its place while there is nothing to send: what is said reaches the session. */
    @Test fun dictationReachesTheSession() {
        open("demo:3", "MAU_FAKE_DICTATION" to "Run the tests|1").use {
            compose.waitFor("mic")
            compose.tag("mic").performClick()
            compose.waitFor("dictation-done")
            compose.tag("dictation-done").performClick()
            said("Run the tests")
        }
    }

    /**
     * MauDemoTests.testDictationGoesOnInAnotherSession: a take still transcribing when its screen
     * closes goes to its own session (its draft, or sent from it), not to the one on screen.
     */
    @Test fun dictationGoesOnAfterTheScreenCloses() {
        open("demo:3", "MAU_FAKE_DICTATION" to "Publish the page|3").use {
            compose.waitFor("mic")
            compose.tag("mic").performClick()
            compose.waitFor("dictation-done")
            compose.tag("dictation-done").performClick()
            compose.waitFor("transcribe-cancel")
            compose.tag("back").performClick()
            compose.waitFor("session-row")
            Thread.sleep(4_000)
            val row = hasTestTag("session-row") and androidx.compose.ui.test.hasAnyDescendant(androidx.compose.ui.test.hasText("Release notes", substring = true))
            compose.tag("sessions").performScrollToNode(row)
            compose.onNode(row, useUnmergedTree = true).performClick()
            said("Publish the page")
        }
    }

    /** In the field (dictations wait for edits) or sent (they go at once). */
    private fun said(text: String) = compose.waitUntil(15_000) {
        val words = androidx.compose.ui.test.hasText(text, substring = true)
        compose.onAllNodes(hasTestTag("composer") and words, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() ||
            compose.onAllNodes(hasTestTag("user-message") and androidx.compose.ui.test.hasAnyDescendant(words), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() ||
            compose.onAllNodes(hasTestTag("outbox-text") and androidx.compose.ui.test.hasAnyDescendant(words), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
    }
}
