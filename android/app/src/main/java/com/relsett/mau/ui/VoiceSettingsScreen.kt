package com.relsett.mau.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.LocalWhisper
import com.relsett.mau.R
import com.relsett.mau.Voice
import com.relsett.mau.VoiceEngine
import kotlinx.coroutines.delay

/** Speech engine: Whisper on the phone, or OpenRouter with your key (ios/App/VoiceSettingsView.swift). */
@Composable
fun VoiceSettingsScreen(model: AppModel, back: () -> Unit) {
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
            val choices = listOf(VoiceEngine.LOCAL to R.string.voice_on_phone, VoiceEngine.OPEN_ROUTER to R.string.voice_openrouter)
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
        when (engine) {
            VoiceEngine.LOCAL -> Local(model, voice.whisper)
            VoiceEngine.OPEN_ROUTER -> Cloud(voice)
        }
        Section {
            Toggle(stringResource(R.string.voice_send_at_once), sendAtOnce, "voice-send-at-once", settings::setSendAtOnce)
            Divider()
            Toggle(stringResource(R.string.voice_keep_recordings), keep, "voice-keep-recordings", settings::setKeepRecordings)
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
private fun Local(model: AppModel, whisper: LocalWhisper) {
    val state by whisper.state.collectAsState()
    val p = LocalPalette.current
    Section {
        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(start = 16.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Whisper", Modifier.weight(1f))
            when (state) {
                LocalWhisper.State.NotDownloaded -> TextButton({ whisper.prepare(model.backend) }, Modifier.testTag("voice-download")) {
                    Text(stringResource(R.string.voice_download, (LocalWhisper.SIZE / 10_000_000 * 10).toInt()))
                }
                is LocalWhisper.State.MacFetching, is LocalWhisper.State.Copying, LocalWhisper.State.Preparing ->
                    CircularProgressIndicator(Modifier.padding(end = 8.dp).size(18.dp).testTag("voice-busy"), strokeWidth = 2.dp)
                LocalWhisper.State.Ready, LocalWhisper.State.Downloaded ->
                    Icon(Icons.Filled.Check, null, Modifier.padding(end = 8.dp).testTag("voice-ready"), tint = p.added)
                is LocalWhisper.State.Failed -> TextButton({ whisper.prepare(model.backend) }, Modifier.testTag("voice-resume")) {
                    Text(stringResource(R.string.voice_resume))
                }
            }
        }
        Status(whisper, state)
        if (whisper.isDownloaded && state != LocalWhisper.State.Preparing) {
            Divider()
            SettingRow(stringResource(R.string.voice_remove_model), Modifier.testTag("voice-remove"), color = p.danger, onClick = whisper::remove)
        }
    }
}

/** What is happening now, in numbers. */
@Composable
private fun Status(whisper: LocalWhisper, state: LocalWhisper.State) {
    val p = LocalPalette.current
    val context = LocalContext.current
    when (state) {
        is LocalWhisper.State.MacFetching -> Progress(state.done, state.total, stringResource(R.string.voice_mac_fetching), null)
        is LocalWhisper.State.Copying -> Progress(state.done, state.total, stringResource(R.string.voice_copying), speed(whisper, state.done))
        LocalWhisper.State.Preparing -> Text(
            stringResource(R.string.voice_preparing),
            Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
            style = MaterialTheme.typography.bodySmall, color = p.secondary,
        )
        is LocalWhisper.State.Failed -> Text(
            state.words.resolve(context),
            Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp).testTag("voice-error"),
            style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace, color = p.danger,
        )
        else -> {}
    }
}

@Composable
private fun Progress(done: Long, total: Long, label: String, speed: String?) {
    val p = LocalPalette.current
    Column(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp).testTag("voice-progress"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        LinearProgressIndicator({ (done.toFloat() / maxOf(total, 1L)).coerceIn(0f, 1f) }, Modifier.fillMaxWidth())
        Row {
            Text(label, Modifier.weight(1f), style = MaterialTheme.typography.bodySmall, color = p.secondary)
            Text("${mb(done)} / ${mb(total)}" + (speed?.let { " · $it" } ?: ""), style = MaterialTheme.typography.bodySmall, color = p.secondary)
        }
    }
}

/** The copy's speed, once it has run for a second. */
@Composable
private fun speed(whisper: LocalWhisper, done: Long): String? {
    // Redrawn each second even when no progress comes.
    var tick by remember { mutableLongStateOf(0L) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(1_000)
            tick++
        }
    }
    tick.let { }
    val (at, from) = whisper.copyStarted ?: return null
    if (done <= from) return null
    val seconds = (System.currentTimeMillis() - at) / 1000.0
    if (seconds <= 1) return null
    return "%.1f MB/s".format((done - from) / seconds / 1_000_000)
}

private fun mb(bytes: Long) = "${bytes / 1_000_000} MB"

@Composable
private fun Cloud(voice: Voice) {
    val settings = voice.settings
    val key by settings.apiKey.collectAsState()
    val modelName by settings.model.collectAsState()
    val p = LocalPalette.current
    val uri = LocalUriHandler.current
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
        TextButton({ uri.openUri("https://openrouter.ai/keys") }) { Text("openrouter.ai/keys", color = p.accent) }
    }
}

@Composable
private fun Toggle(title: String, on: Boolean, tag: String, set: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(title, Modifier.weight(1f))
        Switch(on, set, Modifier.testTag(tag))
    }
}
