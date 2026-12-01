package com.relsett.mau.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import com.relsett.mau.R
import com.relsett.mau.Voice
import com.relsett.mau.VoiceEngine

/** Speech engine: Whisper on the computer, or OpenRouter with your key (ios/App/VoiceSettingsView.swift). */
@Composable
fun VoiceSettingsScreen(back: () -> Unit) {
    val voice = Voice.get(LocalContext.current)
    val settings = voice.settings
    val engine by settings.engine.collectAsState()
    val agreed by settings.openRouterAgreed.collectAsState()
    val sendAtOnce by settings.sendAtOnce.collectAsState()
    val keep by settings.keepRecordings.collectAsState()
    /** OpenRouter chosen for the first time: asked before any take goes there. */
    var askingCloud by rememberSaveable { mutableStateOf(false) }
    val p = LocalPalette.current

    Page(stringResource(R.string.voice), back, Modifier.testTag("voice-settings")) {
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().testTag("voice-engine")) {
            val choices = listOf(VoiceEngine.COMPUTER to R.string.voice_on_computer, VoiceEngine.OPEN_ROUTER to R.string.voice_openrouter)
            choices.forEachIndexed { i, (e, words) ->
                SegmentedButton(
                    selected = engine == e,
                    onClick = {
                        if (e == VoiceEngine.OPEN_ROUTER && !agreed) askingCloud = true else settings.setEngine(e)
                    },
                    shape = SegmentedButtonDefaults.itemShape(i, choices.size),
                    modifier = Modifier.testTag("voice-engine-${e.raw}"),
                    // As iOS's segmented control: the chosen one raised, no tick.
                    colors = SegmentedButtonDefaults.colors(
                        activeContainerColor = p.surface, activeContentColor = p.text, activeBorderColor = p.sunken,
                        inactiveContainerColor = p.sunken, inactiveContentColor = p.text, inactiveBorderColor = p.sunken,
                    ),
                    icon = {},
                ) { Text(stringResource(words)) }
            }
        }
        // The computer needs nothing more: the take goes to the session's own.
        if (engine == VoiceEngine.OPEN_ROUTER) Cloud(voice)
        Section {
            ToggleRow(stringResource(R.string.voice_send_at_once), sendAtOnce, Modifier.testTag("voice-send-at-once"), settings::setSendAtOnce)
            Divider()
            ToggleRow(stringResource(R.string.voice_keep_recordings), keep, Modifier.testTag("voice-keep-recordings"), settings::setKeepRecordings)
        }
    }

    if (askingCloud) {
        AlertDialog(
            onDismissRequest = { askingCloud = false },
            title = { Text(stringResource(R.string.voice_cloud_title)) },
            text = { Text(stringResource(R.string.voice_cloud_note)) },
            confirmButton = {
                TextButton({
                    askingCloud = false
                    settings.agreeToOpenRouter()
                }, Modifier.testTag("voice-cloud-agree")) { Text(stringResource(R.string.voice_cloud_agree)) }
            },
            dismissButton = {
                TextButton({ askingCloud = false }, Modifier.testTag("voice-cloud-cancel")) { Text(stringResource(R.string.cancel), color = p.accent) }
            },
        )
    }
}

@Composable
private fun Cloud(voice: Voice) {
    val settings = voice.settings
    val key by settings.apiKey.collectAsState()
    val modelName by settings.model.collectAsState()
    val p = LocalPalette.current
    val context = LocalContext.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Section {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    key, settings::setApiKey, Modifier.fillMaxWidth().testTag("voice-key"),
                    label = { Text(stringResource(R.string.voice_api_key)) }, singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
                )
                OutlinedTextField(
                    modelName, settings::setModel, Modifier.fillMaxWidth().testTag("voice-model"),
                    label = { Text(stringResource(R.string.voice_model)) }, singleLine = true,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
                )
            }
        }
        Text(
            stringResource(R.string.voice_cloud_note),
            Modifier.padding(horizontal = 16.dp).testTag("voice-cloud-note"),
            style = MaterialTheme.typography.bodySmall, color = p.secondary,
        )
        TextButton({ Outside.open(context, "https://openrouter.ai/keys") }) { Text("openrouter.ai/keys", color = p.accent) }
    }
}
