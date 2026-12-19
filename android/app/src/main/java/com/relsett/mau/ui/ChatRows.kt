package com.relsett.mau.ui

import android.graphics.BitmapFactory
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Done
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.relsett.mau.LongText
import com.relsett.mau.Markdown
import com.relsett.mau.R
import com.relsett.mau.RemoteImages
import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.ToolState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.util.Calendar
import java.util.Date

// The chat's rows (ios/App/ChatRows.swift): your messages, the agent's, notes, steps, subagents, the working line.

/** "Today", "Yesterday", "12 Nov" between the days of a chat. */
@Composable
fun DayRow(ms: Long) {
    val locale = LocalConfiguration.current.locales[0]
    val today = stringResource(R.string.today)
    val yesterday = stringResource(R.string.yesterday)
    val text = remember(ms, locale) {
        val day = Calendar.getInstance().apply { timeInMillis = ms }
        val now = Calendar.getInstance()
        val before = Calendar.getInstance().apply { add(Calendar.DAY_OF_YEAR, -1) }
        fun same(a: Calendar, b: Calendar) = a.get(Calendar.YEAR) == b.get(Calendar.YEAR) && a.get(Calendar.DAY_OF_YEAR) == b.get(Calendar.DAY_OF_YEAR)
        when {
            same(day, now) -> today
            same(day, before) -> yesterday
            else -> android.icu.text.DateFormat.getInstanceForSkeleton("dMMM", locale).format(Date(ms))
        }
    }
    Text(
        text,
        Modifier.fillMaxWidth().padding(vertical = 6.dp).testTag("day"),
        style = ChatFont.note,
        fontWeight = FontWeight.Medium,
        color = LocalPalette.current.secondary,
        textAlign = TextAlign.Center,
    )
}

/** When a message was written, under it: "14:05". The day is in the `DayRow` above. */
@Composable
fun Stamp(ms: Long, modifier: Modifier = Modifier) {
    if (ms <= 0) return
    val locale = LocalConfiguration.current.locales[0]
    val text = remember(ms, locale) { android.icu.text.DateFormat.getInstanceForSkeleton("jmm", locale).format(Date(ms)) }
    Text(text, modifier.testTag("stamp"), style = androidx.compose.ui.text.TextStyle(fontSize = 11.sp), color = LocalPalette.current.secondary.copy(alpha = 0.7f))
}

/** "Show all" under a clipped message. */
@Composable
fun ShowAllButton(tint: Color = LocalPalette.current.accent, action: () -> Unit) {
    TextButton(action, Modifier.testTag("show-all")) {
        Text(stringResource(R.string.show_all), style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = tint)
    }
}

/** The agent's answer, as Markdown; a very long one clipped until asked for. */
@Composable
fun AssistantText(text: String, run: RunCommands?) {
    var all by rememberSaveable { mutableStateOf(false) }
    val clipped = if (all) null else remember(text) { LongText.clip(text, ASSISTANT_LIMIT) }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        // Not while clipped: the cut may fall inside a command.
        MarkdownView(clipped ?: text, if (clipped == null) run else null)
        if (clipped != null) ShowAllButton { all = true }
    }
}

const val ASSISTANT_LIMIT = 8_000
const val USER_LIMIT = 3_000

/** Your message as the transcript has it. */
@Composable
fun UserBubble(text: com.relsett.mau.UserText) {
    val p = LocalPalette.current
    var all by rememberSaveable { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().padding(start = 44.dp), horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (text.photos.isNotEmpty()) Thumbs(text.photos)
        // Photos the transcript names that are not on this phone: how many.
        if (text.missing > 0) Text("${stringResource(R.string.photo)} · ${text.missing}", style = ChatFont.note, color = p.secondary)
        if (text.text.isNotEmpty()) {
            val clipped = if (all) null else remember(text.text) { LongText.clip(text.text, USER_LIMIT) }
            MessageMenu(text.text) {
                Box(Modifier.clip(RoundedCornerShape(Radius.card)).background(p.fill).padding(horizontal = 14.dp, vertical = 11.dp).testTag("user-message")) {
                    Text(clipped ?: text.text, style = ChatFont.text, color = Color.White)
                }
            }
            if (clipped != null) ShowAllButton { all = true }
        }
    }
}

/** A message from another terminal (`hc send`): left-aligned in sunken fill with a sender badge. */
@Composable
fun PeerBubble(from: String, text: String) {
    val p = LocalPalette.current
    var all by rememberSaveable { mutableStateOf(false) }
    val clipped = if (all) null else remember(text) { LongText.clip(text, USER_LIMIT) }
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.Start, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        MessageMenu(text) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(Radius.card)).background(p.sunken).padding(14.dp).testTag("peer-message"),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Row(
                    Modifier.clip(RoundedCornerShape(50)).background(p.text.copy(alpha = 0.07f)).padding(horizontal = 8.dp, vertical = 3.dp).testTag("peer-from"),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(13.dp), tint = p.secondary)
                    Text(from, style = ChatFont.small, fontWeight = FontWeight.SemiBold, color = p.secondary)
                }
                Text(clipped ?: text, style = ChatFont.text, color = p.text)
            }
        }
        if (clipped != null) ShowAllButton { all = true }
    }
}

/**
 * A long press on a message: copy all of it, or open it to select a part (MessageMenu in
 * ios/App/ChatRows.swift). `text` is what goes to the clipboard: the text as shown.
 */
@Composable
fun MessageMenu(text: String, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    var open by remember { mutableStateOf(false) }
    var selecting by remember { mutableStateOf(false) }
    val haptic = LocalHapticFeedback.current
    val clipboard = LocalClipboardManager.current
    Box(modifier.pointerInput(text) {
        detectTapGestures(onLongPress = {
            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
            open = true
        })
    }) {
        content()
        DropdownMenu(open, onDismissRequest = { open = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(R.string.copy)) },
                onClick = {
                    clipboard.setText(AnnotatedString(text))
                    open = false
                },
                modifier = Modifier.testTag("menu-copy"),
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.select_text)) },
                onClick = {
                    open = false
                    selecting = true
                },
                modifier = Modifier.testTag("menu-select"),
            )
        }
    }
    if (selecting) SelectTextDialog(text) { selecting = false }
}

/** A whole message to select a part of and copy. */
@Composable
fun SelectTextDialog(text: String, dismiss: () -> Unit) {
    Dialog(dismiss, DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize(), color = LocalPalette.current.page) {
            Column {
                TopBar(stringResource(R.string.select_text), back = dismiss, done = stringResource(R.string.done))
                SelectionContainer(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp).testTag("select-text")) {
                    Text(text, style = ChatFont.text, color = LocalPalette.current.text)
                }
            }
        }
    }
}

/** What the run buttons of one message do: send a command, and whether it went already. */
class RunCommands(val done: (String) -> Boolean, val send: (String) -> Unit)

/**
 * "▶ bin/deploy prod" under a command the agent asks you to run in the session: one tap sends it
 * as your message, as if typed. Once sent it shows a tick, and running it again asks first: a
 * command must not run twice by a slip. The whole command shows, wrapped.
 */
@Composable
fun RunButton(command: String, run: RunCommands) {
    val p = LocalPalette.current
    val haptic = LocalHapticFeedback.current
    var again by remember { mutableStateOf(false) }
    val done = run.done(command)
    val label = stringResource(R.string.run_command, command)
    val sent = stringResource(R.string.sent)
    fun send() {
        run.send(command)
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
    }
    Row(
        Modifier
            .heightIn(min = 44.dp)
            .clip(RoundedCornerShape(16.dp))
            .clickable { if (done) again = true else send() }
            .background(p.accent.copy(alpha = 0.12f), RoundedCornerShape(16.dp))
            .padding(horizontal = 12.dp, vertical = 7.dp)
            .semantics {
                contentDescription = label
                if (done) stateDescription = sent
            }
            .testTag("run-command"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(if (done) Icons.Filled.Check else Icons.Filled.PlayArrow, null, Modifier.size(16.dp), tint = p.accent)
        Text(command.drop(2).trim(), style = ChatFont.code, fontWeight = FontWeight.SemiBold, color = p.accent)
    }
    if (again) {
        AlertDialog(
            onDismissRequest = { again = false },
            title = { Text(stringResource(R.string.run_again_q)) },
            text = { Text(command, style = ChatFont.small) },
            confirmButton = {
                TextButton({
                    again = false
                    send()
                }, Modifier.testTag("run-again")) { Text(stringResource(R.string.run_again)) }
            },
            dismissButton = { TextButton({ again = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

/** A note of the agent's between two lines: "Interrupted", "Compacted". */
@Composable
fun NoteRow(text: String) {
    val p = LocalPalette.current
    Row(Modifier.fillMaxWidth().padding(vertical = 4.dp).testTag("note"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.Center) {
        HorizontalDivider(Modifier.width(40.dp), thickness = 0.5.dp, color = p.secondary.copy(alpha = 0.4f))
        Text(text, Modifier.padding(horizontal = 10.dp).weight(1f, fill = false), style = ChatFont.note, color = p.secondary, maxLines = 2, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
        HorizontalDivider(Modifier.width(40.dp), thickness = 0.5.dp, color = p.secondary.copy(alpha = 0.4f))
    }
}

/** The agent is mid-turn: a spinner and "Working…" (or "Stopping…"); cut off when its computer is out of reach. */
@Composable
fun WorkingRow(stopping: Boolean, stale: Boolean) {
    val p = LocalPalette.current
    Row(Modifier.heightIn(min = 28.dp).testTag("working"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        if (stale) {
            Box(Modifier.size(8.dp).background(p.secondary.copy(alpha = 0.5f), RoundedCornerShape(4.dp)))
            Text(stringResource(R.string.cut_off), style = ChatFont.note, color = p.secondary)
        } else {
            Loader(14.dp)
            Text(stringResource(if (stopping) R.string.stopping else R.string.working_dots), style = ChatFont.note, color = p.secondary)
        }
    }
}

/** Mau's small spinner. */
@Composable
fun Loader(size: androidx.compose.ui.unit.Dp, color: Color = LocalPalette.current.secondary) {
    CircularProgressIndicator(Modifier.size(size), strokeWidth = if (size < 16.dp) 1.5.dp else 2.dp, color = color)
}

// Tool calls

/** A run of tool calls as one quiet card: the latest step shows; tap to see them all. */
@Composable
fun StepsCard(steps: List<ChatItem>, live: Boolean, open: MutableSet<ULong>, load: (ULong) -> Unit) {
    val p = LocalPalette.current
    val id = steps[0].idx
    val expanded = id in open
    val failed = steps.count { it.tool?.state == ToolState.FAILED }
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(Radius.card)).background(p.sunken).animateContentSize()) {
        if (expanded) {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 40.dp).clickable { open.remove(id) }.padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(pluralStringResource(R.plurals.n_steps, steps.size, steps.size), Modifier.weight(1f), style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = p.secondary)
                Icon(Icons.Filled.KeyboardArrowUp, null, Modifier.size(18.dp), tint = p.secondary.copy(alpha = 0.7f))
            }
            for (step in steps) {
                HorizontalDivider(Modifier.padding(start = 44.dp), thickness = 0.5.dp, color = p.secondary.copy(alpha = 0.2f))
                StepRow(step, live, open, load)
            }
        } else {
            val last = steps.last()
            Row(Modifier.fillMaxWidth().clickable { open.add(id) }.testTag("steps"), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) { StepLine(last, live) }
                // How many, and how many failed, in words: not a dot in the corner.
                if (steps.size > 1 || failed > 0) {
                    Row(Modifier.padding(end = 12.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (failed > 0) {
                            Text(pluralStringResource(R.plurals.n_failed, failed, failed), style = ChatFont.note, color = p.danger)
                            if (steps.size > 1) Text("·", style = ChatFont.note, color = p.secondary)
                        }
                        if (steps.size > 1) Text(pluralStringResource(R.plurals.n_steps, steps.size, steps.size), style = ChatFont.note, color = p.secondary)
                    }
                }
            }
        }
    }
}

@Composable
private fun StepRow(step: ChatItem, live: Boolean, open: MutableSet<ULong>, load: (ULong) -> Unit) {
    // A step's own key: its index with the top bit set, apart from the cards' keys.
    val key = step.idx or (1uL shl 63)
    val hasMore = step.detail != null || step.tool?.output != null
    val p = LocalPalette.current
    Column {
        Box(Modifier.fillMaxWidth().clickable(enabled = hasMore) {
            if (key in open) open.remove(key) else {
                open.add(key)
                if (step.clipped) load(step.idx)
            }
        }.testTag("step")) { StepLine(step, live) }
        if (key in open) {
            Column(Modifier.padding(start = 12.dp, end = 12.dp, bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                val detail = step.detail
                if (detail != null && detail != step.text.drop(2)) DiffAware(detail.take(6000))
                step.tool?.output?.let { output ->
                    CodeBlock(output.take(8000), ChatFont.caption, tint = if (step.tool?.state == ToolState.FAILED) p.danger else null)
                }
            }
        }
    }
}

/** One step: kind icon, summary, state. */
@Composable
fun StepLine(step: ChatItem, live: Boolean) {
    val p = LocalPalette.current
    Row(Modifier.fillMaxWidth().heightIn(min = 44.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(stepIcon(step.tool?.name ?: ""), null, Modifier.size(16.dp).width(22.dp), tint = p.secondary)
        Spacer(Modifier.width(10.dp))
        Text(
            if (step.text.startsWith("$ ")) step.text.drop(2) else step.text,
            Modifier.weight(1f),
            style = ChatFont.small,
            color = p.secondary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.width(4.dp))
        when {
            step.tool?.state == ToolState.RUNNING && live -> Loader(12.dp)
            step.tool?.state == ToolState.FAILED -> Icon(Icons.Filled.Warning, null, Modifier.size(16.dp), tint = p.danger)
        }
    }
}

fun stepIcon(name: String): ImageVector = when (name) {
    "Bash", "exec", "Shell", "BashOutput" -> Icons.AutoMirrored.Filled.KeyboardArrowRight
    "Read", "NotebookRead" -> Icons.AutoMirrored.Filled.List
    "Edit", "MultiEdit", "Write", "NotebookEdit" -> Icons.Filled.Edit
    "Grep", "Glob", "web_search", "WebSearch" -> Icons.Filled.Search
    "WebFetch" -> Icons.Filled.Share
    "Agent", "Task", "SendMessage" -> Icons.Filled.Person
    "TodoWrite", "TaskCreate", "TaskUpdate" -> Icons.Filled.Done
    "Skill" -> Icons.Filled.Star
    else -> Icons.Filled.Build
}

/** Where things stand, in the agent's words, for someone coming back to the session. */
@Composable
fun RecapCard(text: String) {
    val p = LocalPalette.current
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Radius.card)).background(p.surface).padding(14.dp).semantics(mergeDescendants = true) {}.testTag("recap"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(stringResource(R.string.recap), style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = p.secondary)
        SelectionContainer { Text(text, style = ChatFont.text, color = p.text) }
    }
}

/** A subagent the agent started: what it was asked to do; a tap opens its own chat. */
@Composable
fun SubagentRow(item: ChatItem, live: Boolean, open: () -> Unit) {
    val p = LocalPalette.current
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Radius.card)).background(p.sunken).clickable(onClick = open)
            .heightIn(min = 56.dp).padding(horizontal = 12.dp).semantics(mergeDescendants = true) {}.testTag("subagent"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(32.dp), contentAlignment = Alignment.Center) { Icon(Icons.Filled.Person, null, Modifier.size(18.dp), tint = p.secondary) }
        Column(Modifier.weight(1f)) {
            Text(subagentName(item), style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = p.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(stringResource(R.string.subagent), style = ChatFont.note, color = p.secondary)
        }
        when {
            item.tool?.state == ToolState.RUNNING && live -> Loader(12.dp)
            item.tool?.state == ToolState.FAILED -> Icon(Icons.Filled.Warning, null, Modifier.size(16.dp), tint = p.danger)
        }
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(18.dp), tint = p.secondary.copy(alpha = 0.7f))
    }
}

/** "Agent: Look around" → "Look around". */
fun subagentName(item: ChatItem): String = item.text.removePrefix("Agent: ")

// Pictures the agent mentions

/**
 * The pictures an agent's message mentions, under it; a tap shows one full screen. The first few
 * come from the computer by themselves; the rest, each a tap away.
 */
@Composable
fun RemoteThumbs(paths: List<String>, host: String?, fetch: suspend (String) -> File?) {
    val files = remember { mutableStateMapOf<String, File>() }
    val revision = remember { mutableStateMapOf<String, Int>() }
    val missing = remember { mutableStateMapOf<String, Boolean>() }
    var asked by remember { mutableStateOf(setOf<String>()) }
    var open by remember { mutableStateOf<String?>(null) }
    // Stacked, never a sideways scroller: the chat itself must only ever move up and down.
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        paths.forEachIndexed { i, path ->
            val fetches = RemoteImages.fetches(i, path, asked)
            LaunchedEffect(path, fetches) {
                // A copy from before shows either way: it costs the computer nothing.
                RemoteImages.cachedFile(path, host)?.let { files[path] = it }
                if (!fetches) return@LaunchedEffect
                val f = fetch(path)
                if (f != null) {
                    files[path] = f
                    revision[path] = (revision[path] ?: 0) + 1
                } else if (files[path] == null) {
                    missing[path] = true
                }
            }
            RemoteTile(path, files[path], revision[path] ?: 0, fetches, missing[path] == true) {
                if (files[path] != null) open = path else if (!fetches) asked = asked + path
            }
        }
    }
    open?.let { path ->
        files[path]?.let { f -> FullPicture(f) { open = null } }
    }
}

@Composable
private fun RemoteTile(path: String, file: File?, revision: Int, fetches: Boolean, missing: Boolean, tap: () -> Unit) {
    val p = LocalPalette.current
    val shape = RoundedCornerShape(14.dp)
    val tapToLoad = stringResource(R.string.tap_to_load)
    val photo = stringResource(R.string.photo)
    Box(Modifier.clip(shape).clickable(onClick = tap).semantics {
        contentDescription = photo
        if (!fetches && file == null) stateDescription = tapToLoad
    }.testTag("remote-image")) {
        val bitmap = file?.let { rememberBitmap(it, 640, revision) }
        if (bitmap != null) {
            // The whole picture, never cropped: as large as fits in 320 by 240, a small one scaled up too.
            val scale = minOf(320f / bitmap.width, 240f / bitmap.height)
            Image(
                bitmap, null,
                Modifier.widthIn(max = (bitmap.width * scale).dp).fillMaxWidth().aspectRatio(bitmap.width.toFloat() / bitmap.height).testTag("remote-image-loaded"),
                contentScale = ContentScale.Fit,
            )
        } else {
            Box(Modifier.size(180.dp, 120.dp).background(p.sunken), contentAlignment = Alignment.Center) {
                if (missing || !fetches) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(path.substringAfterLast('/'), Modifier.padding(horizontal = 8.dp), style = ChatFont.note, color = p.secondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (!fetches) Text(stringResource(R.string.tap_to_load), style = ChatFont.note, fontWeight = FontWeight.Medium, color = p.secondary)
                    }
                } else {
                    Loader(20.dp)
                }
            }
        }
    }
}

/** A picture full screen, on black, with Close. */
@Composable
fun FullPicture(file: File, dismiss: () -> Unit) {
    Dialog(dismiss, DialogProperties(usePlatformDefaultWidth = false)) {
        Box(Modifier.fillMaxSize().background(Color.Black).testTag("full-picture")) {
            rememberBitmap(file, 2048, 0)?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit) }
            IconButton(dismiss, Modifier.align(Alignment.TopEnd).padding(12.dp).testTag("close-picture")) {
                Icon(Icons.Filled.Close, stringResource(R.string.close), tint = Color.White)
            }
        }
    }
}

/** A picture file decoded off the main thread, no larger than `px` on its long side. */
@Composable
fun rememberBitmap(file: File, px: Int, revision: Int): ImageBitmap? {
    var bitmap by remember(file, revision) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(file, revision) {
        bitmap = withContext(Dispatchers.IO) {
            runCatching {
                val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                BitmapFactory.decodeFile(file.path, bounds)
                var sample = 1
                while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= px) sample *= 2
                BitmapFactory.decodeFile(file.path, BitmapFactory.Options().apply { inSampleSize = sample })?.asImageBitmap()
            }.getOrNull()
        }
    }
    return bitmap
}
