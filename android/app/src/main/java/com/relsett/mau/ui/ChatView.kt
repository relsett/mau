package com.relsett.mau.ui

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.interaction.DragInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.toMutableStateList
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.Block
import com.relsett.mau.ChatFollow
import com.relsett.mau.Catalog
import com.relsett.mau.HostID
import com.relsett.mau.Markdown
import com.relsett.mau.R
import com.relsett.mau.SafeLinks
import com.relsett.mau.SessionStore
import com.relsett.mau.core.Status
import kotlinx.coroutines.launch

/**
 * The chat (ios/App/ChatView.swift): it opens at its end and stays there while news arrives,
 * unless you are reading further up; then a pill says how much came and takes you down. The list
 * runs from the bottom (its first item is the end), so it opens there and a row that grows at the
 * end grows upwards.
 */
@Composable
fun ChatView(
    model: AppModel,
    store: SessionStore,
    hasChat: Boolean,
    /** An agent that keeps a chat, just started: its first message has not come yet. */
    canChat: Boolean = false,
    /** The "working" line at the end of the chat; a session shows it above the composer instead. */
    showsWorking: Boolean = true,
    /** A subagent's chat: "<session>#<agent>". */
    openSubagent: (String) -> Unit,
    /** A file on the computer a message links to. */
    openFile: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val p = LocalPalette.current
    val blocks = store.blocks
    val working = store.status == Status.WORKING
    val lost by model.lostFlow(store.id).collectAsState()
    val sessions by model.sessions.collectAsState()
    // The agent runs "! command" in its shell (Claude Code); the others would take it as words.
    val runs = sessions.firstOrNull { it.id == store.id }?.agent?.let { Catalog.shared.agent(it, HostID.host(store.id))?.shell } == true
    // Spinners only for work the computer reports now, not for its last word before the link dropped.
    val live = working && !lost
    val empty = blocks.isEmpty() && !working && store.outbox.isEmpty()
    val agent = sessions.firstOrNull { it.id == store.id }?.agent ?: ""
    val state = rememberLazyListState()
    val follow = remember(store) { ChatFollow() }
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    val near = with(density) { 40.dp.roundToPx() }
    /** The cards and steps opened, by their keys. */
    val open = rememberSaveable(store.id, saver = ulongSetSaver) { mutableListOf<ULong>().toMutableStateList() }
    val opened = remember(open) { OpenSet(open) }
    val atEnd by remember { derivedStateOf { state.firstVisibleItemIndex == 0 && state.firstVisibleItemScrollOffset <= near } }
    // A finger moved the list (a drag, and the fling after it), until it comes to rest.
    var byFinger by remember { mutableStateOf(false) }
    LaunchedEffect(state) {
        state.interactionSource.interactions.collect { if (it is DragInteraction.Start) byFinger = true }
    }
    LaunchedEffect(state) {
        snapshotFlow { atEnd to state.isScrollInProgress }.collect { (end, scrolling) ->
            follow.moved(end, byFinger)
            if (!scrolling) byFinger = false
        }
    }
    // News: followed while the chat holds its end (put in place before it is drawn), else counted.
    val last = store.items.lastOrNull()?.idx
    val news = listOf(blocks.lastOrNull()?.id, last, working, store.outbox.size)
    val seen = remember(store) { arrayOf<Any?>(news, last, store.outbox.size) }
    SideEffect {
        if (seen[0] == news) return@SideEffect
        val before = seen[1] as ULong?
        // You sent something: that is where you want to be.
        val sent = store.outbox.size > seen[2] as Int
        seen[0] = news
        seen[1] = last
        seen[2] = store.outbox.size
        if (sent) follow.jump()
        if (sent || (follow.pinned && !byFinger)) state.requestScrollToItem(0) else follow.news(store.items, before)
    }

    var asked by remember { mutableStateOf<String?>(null) }
    val onLink: (String) -> Unit = { url ->
        val file = if (SafeLinks.opens(url)) null else SafeLinks.fileTarget(url)
        if (file != null) openFile(file) else asked = url
    }
    CompositionLocalProvider(LocalLinkHandler provides onLink) {
        Box(modifier.fillMaxSize().background(p.page)) {
            LazyColumn(
                Modifier.fillMaxSize().testTag("chat"),
                state = state,
                reverseLayout = true,
                contentPadding = PaddingValues(start = 14.dp, end = 14.dp, top = 14.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.Bottom),
            ) {
                // The end, margin included.
                item(key = "bottom") { Spacer(Modifier.height(3.dp)) }
                if (working && showsWorking) item(key = "working") { WorkingRow(store.stopping, lost) }
                // Your messages on their way, under the chat; a copy from the transcript takes each one's place.
                val box = store.outbox.asReversed()
                items(box.size, key = { "out:" + box[it].id }) { i -> OutgoingBubble(model, box[i], store, agent) }
                val reversed = blocks.asReversed()
                items(reversed.size, key = { reversed[it].id.toString() }) { i ->
                    val block = reversed[i]
                    BlockRow(model, store, block, last = i == 0, live = live, runs = runs, open = opened, openSubagent = openSubagent, openFile = openFile)
                }
                if (store.hasEarlier) item(key = "earlier") {
                    TextButton({ model.loadEarlier(store) }, Modifier.fillMaxWidth().heightIn(min = 44.dp).testTag("earlier")) {
                        Text(stringResource(R.string.earlier), style = ChatFont.note)
                    }
                }
            }
            if (empty) Placeholder(hasChat, canChat, store)
            AnimatedVisibility(!atEnd && !empty, Modifier.align(Alignment.BottomEnd).padding(14.dp), enter = fadeIn(), exit = fadeOut()) {
                Latest(follow.unseen) {
                    follow.jump()
                    scope.launch { state.scrollToItem(0) }
                }
            }
        }
    }
    asked?.let { url -> LinkDialog(url) { asked = null } }
}

/** The steps and cards opened, as a set the rows can change. */
class OpenSet(private val list: MutableList<ULong>) : AbstractMutableSet<ULong>() {
    override val size: Int get() = list.size
    override fun add(element: ULong): Boolean = if (element in list) false else list.add(element)
    override fun iterator(): MutableIterator<ULong> = list.iterator()
    override fun contains(element: ULong): Boolean = element in list
    override fun remove(element: ULong): Boolean = list.remove(element)
}

private val ulongSetSaver = androidx.compose.runtime.saveable.listSaver<MutableList<ULong>, Long>(
    save = { it.map(ULong::toLong) },
    restore = { it.map(Long::toULong).toMutableStateList() },
)

@Composable
private fun BlockRow(
    model: AppModel,
    store: SessionStore,
    block: Block,
    last: Boolean,
    live: Boolean,
    runs: Boolean,
    open: MutableSet<ULong>,
    openSubagent: (String) -> Unit,
    openFile: (String) -> Unit,
) {
    val p = LocalPalette.current
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        block.day?.let { DayRow(it) }
        when (val k = block.kind) {
            is Block.Kind.User -> {
                val from = k.item.from
                if (from != null) {
                    Column(Modifier.fillMaxWidth().padding(top = 10.dp), horizontalAlignment = Alignment.Start, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        PeerBubble(from, k.item.text)
                        Stamp(k.item.atMs, Modifier.padding(start = 4.dp))
                    }
                } else {
                    Column(Modifier.fillMaxWidth().padding(top = 10.dp), horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        UserBubble(k.text)
                        Stamp(k.item.atMs, Modifier.padding(end = 4.dp))
                    }
                }
            }
            is Block.Kind.Assistant -> Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                val run = if (runs) RunCommands(
                    done = { "${k.item.idx} $it" in store.ran },
                    send = {
                        // Sent through the outbox: one that does not go stays there with a Retry.
                        store.ran = store.ran + "${k.item.idx} $it"
                        model.send(it, store, input = com.relsett.mau.Telemetry.Input.RUN)
                    },
                ) else null
                MessageMenu(remember(k.item.text) { Markdown.plain(k.item.text) }) {
                    Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(Radius.card)).background(p.surface).padding(14.dp).testTag("message")) {
                        AssistantText(k.item.text, run)
                    }
                }
                if (k.pictures.isNotEmpty()) {
                    Box(Modifier.padding(top = 4.dp)) {
                        RemoteThumbs(k.pictures, HostID.host(store.id)) { model.remoteImage(it, store.id) }
                    }
                }
                // The files it names (a report, a page), each a card that opens it.
                val files = remember(k.item.text) { com.relsett.mau.AgentFiles.cards(k.item.text) }
                if (files.isNotEmpty()) FileCards(model, store.id.substringBefore('#'), files, open = openFile)
                Stamp(k.item.atMs, Modifier.padding(start = 4.dp))
            }
            is Block.Kind.Note -> NoteRow(k.item.text)
            is Block.Kind.Recap -> RecapCard(k.item.text)
            is Block.Kind.Agent -> SubagentRow(k.item, live) { openSubagent("${store.id}#${k.item.tool?.agent ?: ""}") }
            is Block.Kind.Steps -> StepsCard(k.steps, live && last, open) { model.loadFull(it, store) }
        }
    }
}

/** Nothing to show yet: loading, an empty chat, or a session without one. */
@Composable
private fun Placeholder(hasChat: Boolean, canChat: Boolean, store: SessionStore) {
    val p = LocalPalette.current
    Box(Modifier.fillMaxSize().testTag("chat-placeholder"), contentAlignment = Alignment.Center) {
        when {
            hasChat && !store.fresh && !store.gone -> Loader(26.dp)
            else -> Text(
                stringResource(if (hasChat || canChat) R.string.no_messages else R.string.no_chat),
                style = ChatFont.heading,
                color = p.secondary,
            )
        }
    }
}

/** Down to the end, saying how many messages came while you read. */
@Composable
private fun Latest(unseen: Int, jump: () -> Unit) {
    val p = LocalPalette.current
    val label = stringResource(R.string.latest)
    Surface(
        Modifier.heightIn(min = 44.dp).widthIn(min = 44.dp).clip(CircleShape).clickable(onClick = jump)
            .semantics {
                contentDescription = label
                stateDescription = unseen.toString()
            }
            .testTag("to-bottom"),
        shape = CircleShape,
        color = if (unseen > 0) p.fill else p.surface,
        shadowElevation = 3.dp,
    ) {
        Row(Modifier.heightIn(min = 44.dp).padding(horizontal = if (unseen > 0) 14.dp else 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Icon(Icons.Filled.KeyboardArrowDown, null, Modifier.size(24.dp), tint = if (unseen > 0) Color.White else p.text)
            if (unseen > 0) Text(pluralStringResource(R.plurals.n_new, unseen, unseen), style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = Color.White)
        }
    }
}

/**
 * A link in what an agent wrote opens only once you have seen where it goes: a web or mail link
 * asks first, naming its host; any other scheme is only offered to copy.
 */
@Composable
fun LinkDialog(url: String, dismiss: () -> Unit) {
    val context = LocalContext.current
    val clipboard = LocalClipboardManager.current
    val opens = SafeLinks.opens(url)
    AlertDialog(
        onDismissRequest = dismiss,
        modifier = Modifier.testTag("link-dialog"),
        title = { Text(if (opens) stringResource(R.string.open_link_q, SafeLinks.destination(url)) else stringResource(R.string.cant_open_link)) },
        text = { Text(url.take(400), style = ChatFont.note) },
        confirmButton = {
            Column(horizontalAlignment = Alignment.End) {
                if (opens) TextButton({
                    dismiss()
                    try {
                        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                    } catch (_: ActivityNotFoundException) {
                    }
                }, Modifier.testTag("link-open")) { Text(stringResource(R.string.open)) }
                TextButton({
                    clipboard.setText(AnnotatedString(url))
                    dismiss()
                }, Modifier.testTag("link-copy")) { Text(stringResource(R.string.copy_link)) }
                TextButton(dismiss) { Text(stringResource(R.string.cancel)) }
            }
        },
    )
}
