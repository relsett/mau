package com.relsett.mau.ui

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.relsett.mau.AppModel
import com.relsett.mau.Dictation
import com.relsett.mau.R
import com.relsett.mau.Voice
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

// Dictation in the composer (Composer and RecordingBar in ios/App/SessionView.swift). The
// composer shows, for its session:
//
//   ListenForDictation(model, session) { spoken -> text = Dictation.append(spoken, text); if (send at once) send() }
//   LeftoverTake(model, session)                         // above the row, when a take was cut short
//   when (dictationPhase(session)) {
//       Idle -> { attach; field; if (canSend) SendButton else MicButton(model, session, openVoiceSettings) }
//       else -> DictationRow(model, session, openVoiceSettings)
//   }
//
// and, when it appears, takes what was dictated while it was closed: `voice.dictation.takeDraft(session)`.

/** How dictation stands for `session`: its recording, or its take on the way to text. */
@Composable
fun dictationPhase(session: String): Dictation.Phase {
    val voice = Voice.get(LocalContext.current)
    val state by voice.dictation.state.collectAsState()
    return state.phase(session)
}

/**
 * The composer of `session` is on screen: its dictations' text comes to `onText`. Leaving it ends
 * a recording started here (the mic stops, nothing is sent); a take already transcribing goes on,
 * and its text goes to the session from wherever you are by then.
 */
@Composable
fun ListenForDictation(model: AppModel, session: String, onText: (String) -> Unit) {
    val dictation = Voice.get(LocalContext.current).dictation
    val take by rememberUpdatedState(onText)
    DisposableEffect(model, session) {
        val id = Any()
        dictation.current = model
        dictation.listen(session, id) { take(it) }
        onDispose {
            dictation.cancelRecording(session)
            dictation.stopListening(session, id)
        }
    }
}

/** Asks for the microphone if it may not be used yet; true once it may. */
@Composable
private fun rememberMicrophone(): suspend () -> Boolean {
    val context = LocalContext.current
    // The question asked: kept across recompositions while the system's dialog is up.
    val asked = remember { arrayOfNulls<CompletableDeferred<Boolean>>(1) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { asked[0]?.complete(it) }
    return {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
            true
        } else {
            val answer = CompletableDeferred<Boolean>()
            asked[0] = answer
            launcher.launch(Manifest.permission.RECORD_AUDIO)
            answer.await()
        }
    }
}

/** The microphone: starts a take, or opens Voice settings when there is no engine to use yet. */
@Composable
fun MicButton(model: AppModel, session: String, openVoiceSettings: () -> Unit, modifier: Modifier = Modifier) {
    val voice = Voice.get(LocalContext.current)
    val scope = rememberCoroutineScope()
    val microphone = rememberMicrophone()
    val dictate = stringResource(R.string.voice_dictate)
    RoundButton(
        {
            if (!voice.isReady) {
                openVoiceSettings()
            } else {
                scope.launch { voice.dictation.start(model, session, microphone) }
            }
        },
        modifier.semantics { contentDescription = dictate }.testTag("mic"),
        prominent = true,
    ) { Icon(Mic, null, tint = Color.White) }
}

/**
 * The composer's row while `session` dictates: Cancel, then the voice's level and time, the
 * transcription under way, or why it failed (with Retry); Done ends the recording.
 */
@Composable
fun DictationRow(model: AppModel, session: String, openVoiceSettings: () -> Unit, modifier: Modifier = Modifier) {
    val voice = Voice.get(LocalContext.current)
    val dictation = voice.dictation
    val phase = dictationPhase(session)
    val p = LocalPalette.current
    Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Bottom) {
        val cancel = stringResource(R.string.cancel)
        RoundButton(
            { dictation.cancel(session) },
            Modifier.semantics { contentDescription = cancel }
                .testTag(if (phase == Dictation.Phase.Transcribing) "transcribe-cancel" else "dictation-cancel"),
        ) { Icon(Icons.Filled.Close, null, tint = p.accent) }
        when (phase) {
            Dictation.Phase.Recording -> RecordingBar(dictation, Modifier.weight(1f))
            Dictation.Phase.Transcribing -> Capsule(Modifier.weight(1f).testTag("transcribing")) {
                CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                val state by dictation.state.collectAsState()
                // The computer's first take waits for its speech model (a download, once): said so.
                val ready = state.preparing[session]
                Text(
                    if (ready == null) stringResource(R.string.voice_transcribing) else stringResource(R.string.voice_getting_ready, (ready * 100).toInt()),
                    Modifier.testTag(if (ready == null) "transcribing-text" else "getting-ready"),
                    style = if (ready == null) LocalTextStyle.current else MaterialTheme.typography.bodySmall,
                    color = p.secondary, maxLines = 2, overflow = TextOverflow.Ellipsis,
                )
            }
            is Dictation.Phase.Failed -> Capsule(Modifier.weight(1f).testTag("dictation-failed")) {
                Text(
                    phase.words.resolve(LocalContext.current), Modifier.weight(1f),
                    style = MaterialTheme.typography.bodySmall, color = p.danger, maxLines = 2, overflow = TextOverflow.Ellipsis,
                )
                TextButton({ dictation.retry(model, session) }, Modifier.testTag("dictation-retry")) { Text(stringResource(R.string.voice_retry)) }
            }
            Dictation.Phase.Idle -> Spacer(Modifier.weight(1f))
        }
        when (phase) {
            Dictation.Phase.Recording, Dictation.Phase.Transcribing -> {
                val done = stringResource(R.string.done)
                RoundButton(
                    { dictation.finish(model, session) },
                    Modifier.semantics { contentDescription = done }.testTag("dictation-done"),
                    prominent = phase == Dictation.Phase.Recording,
                    enabled = phase == Dictation.Phase.Recording,
                ) { Icon(Icons.Filled.Check, null, tint = Color.White) }
            }
            else -> MicButton(model, session, openVoiceSettings)
        }
    }
}

/** A take cut short (the app closed mid-way): its recording is still here, to transcribe or let go. */
@Composable
fun LeftoverTake(model: AppModel, session: String, modifier: Modifier = Modifier) {
    val dictation = Voice.get(LocalContext.current).dictation
    val state by dictation.state.collectAsState()
    if (state.leftover == null || state.phase(session) != Dictation.Phase.Idle) return
    val p = LocalPalette.current
    Capsule(modifier.fillMaxWidth().testTag("leftover-take")) {
        Text(stringResource(R.string.voice_not_transcribed), Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
        TextButton({ dictation.recover(model, session) }, Modifier.testTag("recover-take")) { Text(stringResource(R.string.voice_transcribe)) }
        val remove = stringResource(R.string.voice_remove)
        IconButton({ dictation.discardLeftover() }, Modifier.semantics { contentDescription = remove }) {
            Icon(Icons.Filled.Close, null, tint = p.secondary)
        }
    }
}

/** Recording: the voice's level, newest on the right, and the time. */
@Composable
fun RecordingBar(dictation: Dictation, modifier: Modifier = Modifier) {
    val levels by dictation.levels.collectAsState()
    val p = LocalPalette.current
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(1_000)
            now = System.currentTimeMillis()
        }
    }
    Capsule(modifier.testTag("recording")) {
        Canvas(Modifier.weight(1f).height(28.dp)) {
            val step = 6.dp.toPx()
            val bar = 3.dp.toPx()
            val left = (size.width - levels.size * step) / 2
            levels.forEachIndexed { i, l ->
                val h = maxOf(3.dp.toPx(), l * 26.dp.toPx())
                drawRoundRect(p.accent, Offset(left + i * step, (size.height - h) / 2), Size(bar, h), CornerRadius(bar / 2))
            }
        }
        val seconds = ((now - dictation.started) / 1000).coerceAtLeast(0)
        Text("%d:%02d".format(seconds / 60, seconds % 60), style = MaterialTheme.typography.bodyMedium, color = p.secondary)
    }
}

/** A 44-dp round button: plain (the accent's sign), prominent (white on the accent), or off. */
@Composable
private fun RoundButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    prominent: Boolean = false,
    enabled: Boolean = true,
    content: @Composable () -> Unit,
) {
    val p = LocalPalette.current
    val color = when {
        !enabled -> p.secondary.copy(alpha = 0.5f)
        prominent -> p.fill
        else -> p.surface
    }
    Surface(onClick, modifier.size(44.dp), enabled = enabled, shape = CircleShape, color = color) {
        Box(contentAlignment = Alignment.Center) { content() }
    }
}

/** One line in a capsule, as tall as the buttons beside it. */
@Composable
private fun Capsule(modifier: Modifier = Modifier, content: @Composable RowScope.() -> Unit) {
    val p = LocalPalette.current
    Row(
        modifier.heightIn(min = 44.dp).background(p.surface, RoundedCornerShape(22.dp)).padding(horizontal = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
}

/** Material's "mic" (not in the core icons). */
val Mic: ImageVector by lazy {
    ImageVector.Builder("Mic", 24.dp, 24.dp, 24f, 24f).addPath(
        addPathNodes(
            "M12,14c1.66,0 2.99,-1.34 2.99,-3L15,5c0,-1.66 -1.34,-3 -3,-3S9,3.34 9,5v6c0,1.66 1.34,3 3,3z" +
                "M17.3,11c0,3 -2.54,5.1 -5.3,5.1S6.7,14 6.7,11H5c0,3.41 2.72,6.23 6,6.72V21h2v-3.28c3.28,-0.48 6,-3.3 6,-6.72h-1.7z",
        ),
        fill = SolidColor(Color.Black),
    ).build()
}
