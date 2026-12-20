package com.relsett.mau.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.Composing
import com.relsett.mau.R
import com.relsett.mau.SessionStore
import com.relsett.mau.Uploads
import com.relsett.mau.Dictation
import com.relsett.mau.Voice
import com.relsett.mau.core.Completion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * One field and one round button (the Composer of ios/App/SessionView.swift): Send once there is
 * something to send. Stop is never here: it lives on the "Working" card, so a second tap on Send
 * stops nothing. "/" lists the agent's commands, "@" the project's files; + attaches photos and files.
 */
@Composable
fun Composer(model: AppModel, store: SessionStore, agent: String, enabled: Boolean, openVoiceSettings: () -> Unit) {
    val p = LocalPalette.current
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    var text by rememberSaveable(store.id) { mutableStateOf(store.draft) }
    /** Part of `text` came from dictation: counted as voice even when edited before sending. */
    var voiced by rememberSaveable(store.id) { mutableStateOf(false) }
    /** Photos and files to send with the next message (names in `Uploads`). */
    var images by rememberSaveable(store.id) { mutableStateOf(listOf<String>()) }
    var suggestions by remember { mutableStateOf(listOf<Completion>()) }
    var attaching by remember { mutableStateOf(false) }
    /** Files the computer would not take, said before anything is sent. */
    var refused by remember { mutableStateOf<String?>(null) }
    val focus = remember { FocusRequester() }
    val word = Composing.word(text)
    LaunchedEffect(word) {
        if (word == null) {
            suggestions = emptyList()
            return@LaunchedEffect
        }
        delay(120)
        suggestions = model.complete(word, store, agent)
    }
    // Edit on an unsent message hands its text back here.
    LaunchedEffect(store.injected) {
        val back = store.injected ?: return@LaunchedEffect
        text = if (text.isEmpty()) back else text + "\n" + back
        images = images + store.injectedImages
        store.draft = text
        store.injected = null
        store.injectedImages = emptyList()
    }
    // The agent waits for your words (you answered "No, and tell it…").
    LaunchedEffect(store.wantsText) {
        if (!store.wantsText) return@LaunchedEffect
        store.wantsText = false
        runCatching { focus.requestFocus() }
    }
    // UI tests: MAU_TEST_PHOTO=1 attaches a picture (the photo picker runs in another app).
    LaunchedEffect(Unit) {
        if (model.testPhoto && images.isEmpty()) {
            val name = withContext(Dispatchers.IO) {
                val bitmap = android.graphics.Bitmap.createBitmap(300, 200, android.graphics.Bitmap.Config.ARGB_8888)
                bitmap.eraseColor(0xFF2BA5A5.toInt())
                Uploads.saveBitmap(bitmap)
            }
            name?.let { images = listOf(it) }
        }
    }
    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(4)) { uris ->
        scope.launch {
            val names = withContext(Dispatchers.IO) { uris.mapNotNull { Uploads.savePhoto(context.contentResolver, it) } }
            images = images + names
        }
    }
    val files = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        scope.launch {
            val problems = mutableListOf<String>()
            val names = withContext(Dispatchers.IO) {
                uris.take(4).mapNotNull { uri ->
                    try {
                        Uploads.saveFile(context.contentResolver, uri)
                    } catch (e: Uploads.TooLarge) {
                        problems += context.getString(R.string.too_large, e.name, Uploads.maxMB.toInt())
                        null
                    } catch (e: Exception) {
                        problems += e.localizedMessage ?: e.javaClass.simpleName
                        null
                    }
                }
            }
            images = images + names
            if (problems.isNotEmpty()) refused = problems.joinToString("\n")
        }
    }
    fun send(input: com.relsett.mau.Telemetry.Input? = null) {
        val t = Composing.message(text, images.size) ?: return
        // The draft goes with it at once: a composer built anew in the same moment would bring it back.
        store.draft = ""
        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
        model.send(t, store, images, input ?: if (voiced) com.relsett.mau.Telemetry.Input.VOICE else com.relsett.mau.Telemetry.Input.TYPED)
        text = ""
        voiced = false
        images = emptyList()
    }
    // Dictation (ui/DictationViews.kt): what is said comes into the field; said is meant, so it goes
    // at once with what was typed before it, unless dictations wait for edits.
    val voice = Voice.get(context)
    ListenForDictation(model, store.id) { spoken ->
        if (spoken.isEmpty()) return@ListenForDictation
        text = Dictation.append(spoken, text)
        voiced = true
        store.draft = text
        if (voice.settings.sendAtOnce.value) send(com.relsett.mau.Telemetry.Input.VOICE)
    }
    // Dictated while this composer was closed and kept for it.
    LaunchedEffect(store.id) {
        voice.dictation.takeDraft(store.id)?.let {
            text = Dictation.append(it, text)
            voiced = true
            store.draft = text
        }
    }
    LaunchedEffect(text) {
        if (text.isEmpty()) voiced = false
    }
    val phase = dictationPhase(store.id)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (suggestions.isNotEmpty()) Suggestions(suggestions) { c ->
            text = Composing.accept(text, c.insert)
            store.draft = text
            suggestions = emptyList()
        }
        if (images.isNotEmpty()) Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (name in images) Attached(name) { images = images - name }
        }
        // A take cut short (the app closed mid-way): its recording is still here.
        LeftoverTake(model, store.id)
        if (phase !is Dictation.Phase.Idle) {
            DictationRow(model, store.id, openVoiceSettings)
        } else Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box {
                RoundButton(Icons.Filled.Add, stringResource(R.string.attach), prominent = false, enabled = enabled, tag = "attach") { attaching = true }
                DropdownMenu(attaching, { attaching = false }) {
                    DropdownMenuItem(text = { Text(stringResource(R.string.photo)) }, onClick = {
                        attaching = false
                        photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                    }, modifier = Modifier.testTag("attach-photo"))
                    DropdownMenuItem(text = { Text(stringResource(R.string.file)) }, onClick = {
                        attaching = false
                        files.launch(arrayOf("*/*"))
                    }, modifier = Modifier.testTag("attach-file"))
                }
            }
            Box(
                Modifier.weight(1f).heightIn(min = 44.dp).clip(RoundedCornerShape(22.dp)).background(p.surface)
                    .padding(horizontal = 16.dp, vertical = 11.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (text.isEmpty()) Text(stringResource(R.string.message), style = ChatFont.text, color = p.secondary)
                BasicTextField(
                    text,
                    {
                        text = it
                        store.draft = it
                    },
                    Modifier.fillMaxWidth().focusRequester(focus).testTag("composer"),
                    enabled = enabled,
                    textStyle = ChatFont.text.copy(color = p.text),
                    cursorBrush = SolidColor(p.accent),
                    maxLines = 6,
                )
            }
            // The button says what it does now: the mic while there is nothing to send, Send once there is.
            if (Composing.message(text, images.size) != null) {
                RoundButton(Icons.Filled.KeyboardArrowUp, stringResource(R.string.send), prominent = true, enabled = enabled, tag = "send", action = ::send)
            } else {
                MicButton(model, store.id, openVoiceSettings)
            }
        }
    }
    refused?.let { why ->
        AlertDialog(
            onDismissRequest = { refused = null },
            title = { Text(stringResource(R.string.not_attached)) },
            text = { Text(why) },
            confirmButton = { TextButton({ refused = null }) { Text(stringResource(R.string.ok)) } },
        )
    }
}

/** A 44 dp round button: the accent filled (Send), or quiet (+). */
@Composable
private fun RoundButton(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, prominent: Boolean, enabled: Boolean, tag: String, action: () -> Unit) {
    val p = LocalPalette.current
    val fill = when {
        prominent && enabled -> p.fill
        prominent -> p.secondary.copy(alpha = 0.35f)
        else -> p.surface
    }
    Box(
        Modifier.size(44.dp).clip(CircleShape).background(fill).clickable(enabled = enabled, onClick = action)
            .semantics { contentDescription = label }.testTag(tag),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, null, Modifier.size(26.dp), tint = if (prominent) Color.White else p.accent)
    }
}

/** A photo or file waiting to be sent, with its Remove. */
@Composable
private fun Attached(name: String, remove: () -> Unit) {
    val p = LocalPalette.current
    val image = Uploads.isImage(name)
    Box(Modifier.size(if (image) 64.dp else 120.dp, 64.dp).clip(RoundedCornerShape(Radius.inner)).testTag("attached")) {
        if (image) LocalPicture(name, 160, Modifier.fillMaxSize()) else FileTile(name)
        val label = stringResource(R.string.remove)
        Box(Modifier.align(Alignment.TopEnd).size(32.dp).clickable(onClick = remove).semantics { contentDescription = label }, contentAlignment = Alignment.TopEnd) {
            Box(Modifier.padding(3.dp).size(20.dp).background(Color.Black.copy(alpha = 0.55f), CircleShape), contentAlignment = Alignment.Center) {
                Icon(Icons.Filled.Close, null, Modifier.size(14.dp), tint = Color.White)
            }
        }
    }
}

/** A non-image attachment: its name. */
@Composable
fun FileTile(name: String) {
    val p = LocalPalette.current
    Box(Modifier.fillMaxSize().background(p.sunken).padding(8.dp)) {
        Text(Uploads.display(name), style = ChatFont.note, fontWeight = FontWeight.Medium, color = p.text, maxLines = 2, overflow = TextOverflow.MiddleEllipsis)
    }
}

/** An attachment kept on the phone, decoded small off the main thread. */
@Composable
fun LocalPicture(name: String, px: Int, modifier: Modifier = Modifier, crop: Boolean = true) {
    val p = LocalPalette.current
    var bitmap by remember(name, px) { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    LaunchedEffect(name, px) { bitmap = withContext(Dispatchers.IO) { Uploads.thumbnail(name, px)?.asImageBitmap() } }
    val b = bitmap
    if (b != null) Image(b, null, modifier, contentScale = if (crop) ContentScale.Crop else ContentScale.Fit)
    else Box(modifier.background(p.sunken))
}

/** Commands and files to complete the word with: up to five rows show, more scroll. */
@Composable
private fun Suggestions(items: List<Completion>, pick: (Completion) -> Unit) {
    val p = LocalPalette.current
    LazyColumn(Modifier.card().heightIn(max = (minOf(items.size, 5) * 48 + 8).dp).testTag("suggestions")) {
        itemsIndexed(items) { i, c ->
            Column(
                Modifier.fillMaxWidth().clickable { pick(c) }.heightIn(min = 44.dp).padding(horizontal = 16.dp, vertical = 6.dp).testTag("suggestion-${c.insert}"),
                verticalArrangement = Arrangement.Center,
            ) {
                Text(c.title, style = if (c.insert.startsWith("/")) ChatFont.code else ChatFont.text, fontWeight = FontWeight.Medium, color = p.text, maxLines = 1,
                    fontFamily = if (c.insert.startsWith("/")) FontFamily.Monospace else null)
                if (c.detail.isNotEmpty()) Text(c.detail, style = ChatFont.note, color = p.secondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (i < items.size - 1) HorizontalDivider(Modifier.padding(start = 16.dp), thickness = 0.5.dp, color = p.secondary.copy(alpha = 0.2f))
        }
    }
}
