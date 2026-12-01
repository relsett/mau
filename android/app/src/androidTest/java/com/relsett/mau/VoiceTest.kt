package com.relsett.mau

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import com.relsett.mau.ui.DictationRow
import com.relsett.mau.ui.LeftoverTake
import com.relsett.mau.ui.ListenForDictation
import com.relsett.mau.ui.MauTheme
import com.relsett.mau.ui.MicButton
import com.relsett.mau.ui.dictationPhase
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Settings → Voice against the demo, with nothing of the owner's touched (a test's launch keeps its own). */
@RunWith(AndroidJUnit4::class)
class VoiceSettingsTest {
    @get:Rule val compose = createEmptyComposeRule()

    private fun openVoice() {
        compose.waitFor("menu")
        compose.tag("menu").performClick()
        compose.waitFor("menu-voice")
        compose.tag("menu-voice").performClick()
        compose.waitFor("voice-settings")
    }

    /** OpenRouter only once agreed to: Cancel keeps Whisper on the phone. */
    @Test fun openRouterAsksFirst() {
        Ui.launch("MAU_DEMO" to "1").use {
            openVoice()
            compose.tag("voice-engine-local").assertIsSelected()
            compose.waitForText(Ui.string(R.string.voice_download, 870))
            compose.tag("voice-engine-openRouter").performClick()
            compose.waitFor("voice-cloud-cancel")
            compose.waitForText(Ui.string(R.string.voice_cloud_note))
            compose.tag("voice-cloud-cancel").performClick()
            compose.tag("voice-engine-local").assertIsSelected()
            compose.waitFor("voice-download")
            compose.tag("voice-engine-openRouter").performClick()
            compose.waitFor("voice-cloud-agree")
            compose.tag("voice-cloud-agree").performClick()
            compose.waitFor("voice-key")
            compose.tag("voice-engine-openRouter").assertIsSelected()
            compose.tag("voice-engine-local").assertIsNotSelected()
            compose.waitFor("voice-cloud-note")
            compose.tag("voice-key").performTextInput("sk-or-test")
            assertEquals("sk-or-test", Voice.get(Ui.context).settings.apiKey.value)
            // Agreed once, it is not asked again.
            compose.tag("voice-engine-local").performClick()
            compose.tag("voice-engine-openRouter").performClick()
            compose.onAllNodes(hasTestTag("voice-cloud-agree"), useUnmergedTree = true).assertCountEquals(0)
            compose.waitFor("voice-send-at-once")
            compose.waitFor("voice-keep-recordings")
        }
    }

    /** The demo's computer cannot be reached: said in iOS's words, with Resume. */
    @Test fun theDemoHasNoModel() {
        Ui.launch("MAU_DEMO" to "1").use {
            openVoice()
            compose.tag("voice-download").performClick()
            compose.waitFor("voice-error", Ui.string(R.string.error_unreachable))
            compose.waitFor("voice-resume")
        }
    }

    /** The computer fetches the model, the phone copies it, and it can go again. */
    @Test fun theModelThroughTheComputer() {
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_MODEL" to "1").use {
            openVoice()
            compose.tag("voice-download").performClick()
            compose.waitFor("voice-progress", Ui.string(R.string.voice_mac_fetching))
            compose.waitFor("voice-busy")
            compose.waitFor("voice-progress", Ui.string(R.string.voice_copying))
            compose.waitFor("voice-ready", ms = 20_000)
            compose.onAllNodes(hasTestTag("voice-progress"), useUnmergedTree = true).assertCountEquals(0)
            compose.tag("voice-remove").performClick()
            compose.waitFor("voice-download")
            compose.onAllNodes(hasTestTag("voice-remove"), useUnmergedTree = true).assertCountEquals(0)
        }
    }
}

/** The mic and what follows it in a composer, against the demo with a fake dictation (no microphone). */
@RunWith(AndroidJUnit4::class)
class DictationViewsTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private var openedSettings = 0

    /** A composer as the session screen's will be: the text field is the "heard" line. */
    private fun composer(vararg launch: Pair<String, String>) {
        val l = Launch(demo = true, fakeDictation = launch.toMap()["MAU_FAKE_DICTATION"])
        InstrumentationRegistry.getInstrumentation().runOnMainSync { Voice.forLaunch(Ui.context, l, fresh = true) }
        compose.setContent {
            val model = remember { AppModel.demoModel(ru = false) }
            var heard by remember { mutableStateOf("") }
            MauTheme {
                ListenForDictation(model, SESSION) { heard = Dictation.append(it, heard) }
                Column {
                    LeftoverTake(model, SESSION)
                    Text(heard, Modifier.testTag("heard"))
                    when (dictationPhase(SESSION)) {
                        Dictation.Phase.Idle -> MicButton(model, SESSION, openVoiceSettings = { openedSettings++ })
                        else -> DictationRow(model, SESSION, openVoiceSettings = { openedSettings++ })
                    }
                }
            }
        }
    }

    @Test fun recordThenTranscribe() {
        composer("MAU_FAKE_DICTATION" to "Run the tests|1.5")
        compose.onNodeWithTag("mic").performClick()
        compose.waitFor("recording")
        compose.waitFor("dictation-cancel")
        compose.onNodeWithTag("dictation-done").performClick()
        compose.waitFor("transcribing", Ui.string(R.string.voice_transcribing))
        compose.waitFor("transcribe-cancel")
        compose.waitFor("heard", "Run the tests")
        compose.waitFor("mic")
        // Said again, it follows what is there.
        compose.onNodeWithTag("mic").performClick()
        compose.onNodeWithTag("dictation-done").performClick()
        compose.waitFor("heard", "Run the tests Run the tests")
    }

    @Test fun cancelLeavesNothing() {
        composer("MAU_FAKE_DICTATION" to "Never said|0.5")
        compose.onNodeWithTag("mic").performClick()
        compose.waitFor("recording")
        compose.onNodeWithTag("dictation-cancel").performClick()
        compose.waitFor("mic")
        compose.onNodeWithTag("mic").performClick()
        compose.onNodeWithTag("dictation-done").performClick()
        compose.waitFor("transcribe-cancel")
        compose.onNodeWithTag("transcribe-cancel").performClick()
        compose.waitFor("mic")
        Thread.sleep(1_000)
        compose.waitForIdle()
        compose.onAllNodes(hasTestTag("heard") and androidx.compose.ui.test.hasText("Never said", substring = true), useUnmergedTree = true)
            .assertCountEquals(0)
    }

    /** No engine to use yet (no model, no key): the mic opens Voice settings. */
    @Test fun notReadyOpensSettings() {
        composer()
        compose.onNodeWithTag("mic").performClick()
        compose.waitForIdle()
        assertEquals(1, openedSettings)
        compose.onAllNodes(hasTestTag("recording"), useUnmergedTree = true).assertCountEquals(0)
    }

    companion object {
        const val SESSION = "demo:2"
    }
}
