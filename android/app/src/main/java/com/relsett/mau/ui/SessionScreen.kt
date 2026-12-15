package com.relsett.mau.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.Catalog
import com.relsett.mau.Format
import com.relsett.mau.HostID
import com.relsett.mau.core.Named
import com.relsett.mau.R
import com.relsett.mau.SessionStore
import com.relsett.mau.core.ConnState
import com.relsett.mau.core.Meta
import com.relsett.mau.core.Status
import kotlinx.coroutines.delay

/**
 * A session (ios/App/SessionView.swift): its chat, and under it what changed, the plan, what runs,
 * the question and the composer. The header is its menu: Show files, Session settings.
 */
@Composable
fun SessionScreen(
    model: AppModel,
    id: String,
    back: () -> Unit,
    /** A subagent's chat, "<session>#<agent>". */
    openSubagent: (String) -> Unit,
    /** A file on the computer the agent named (`path` as it wrote it). */
    openFile: (String) -> Unit,
    /** The files of the session (Show files). */
    openFiles: () -> Unit,
    /** Voice settings, when the mic has no engine to use yet. */
    openVoiceSettings: () -> Unit = {},
) {
    val p = LocalPalette.current
    val store = model.store(id)
    val sessions by model.sessions.collectAsState()
    val info = sessions.firstOrNull { it.id == id }
    val agent = info?.agent ?: ""
    val status = store.status ?: info?.status ?: Status.UNKNOWN
    val title = info?.let { Format.title(it.title) } ?: ""
    var settings by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().background(p.page).imePadding().testTag("session")) {
        SessionHeader(model, store, title, agent, back, openFiles = openFiles, openSettings = { settings = true })
        ChatView(
            model, store,
            hasChat = info?.hasChat ?: false,
            canChat = Catalog.shared.agent(agent, HostID.host(id))?.chat == true,
            showsWorking = false,
            openSubagent = openSubagent,
            openFile = openFile,
            modifier = Modifier.weight(1f),
        )
        BottomBar(model, store, status, agent, openSubagent, openFile, openVoiceSettings)
    }
    if (settings) SessionSettings(model, title, store, agent) { settings = false }
}

/** What changed, the plan, what runs, (the question and the composer come with android-composer). */
@Composable
private fun BottomBar(model: AppModel, store: SessionStore, status: Status, agent: String, openSubagent: (String) -> Unit, openFile: (String) -> Unit, openVoiceSettings: () -> Unit) {
    // While the agent works, its plan is part of the working line: one card, not two. A session that ended mid-turn keeps the card.
    val planInWorkingLine = status == Status.WORKING && !store.gone
    val plan = store.meta?.plan
    val showsStatus = status == Status.WORKING || !store.meta?.background.isNullOrEmpty() || store.gone
    Column(
        Modifier.fillMaxWidth().navigationBarsPadding().padding(start = 12.dp, end = 12.dp, top = 8.dp, bottom = 8.dp).testTag("bottom-bar"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Card(status != Status.WORKING && store.changes.isNotEmpty()) { ChangesCard(model, store, store.changes, openFile) }
        Card(!planInWorkingLine && Plan.shows(plan)) { plan?.let { PlanCard(it) } }
        Card(showsStatus) { StatusCard(model, store, status, if (Plan.shows(plan)) plan else null, openSubagent) }
        val form = store.form
        Card(!store.checkQuestion && status == Status.BLOCKED && form != null && form.questions.isNotEmpty()) { form?.let { FormCard(model, store, it) } }
        // A long question scrolls past half the screen.
        val cap = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp / 2).dp
        Card(!store.checkQuestion && status == Status.BLOCKED && (form == null || form.questions.isEmpty()) && store.choices.isNotEmpty()) { QuestionCard(model, store, cap) }
        val blocked = agent == "agy" && status == Status.BLOCKED
        if (store.checkQuestion) {
            Loader(18.dp, LocalPalette.current.secondary)
        } else if (blocked && form?.questions.isNullOrEmpty() && store.choices.isEmpty() && !store.gone) {
            Text(stringResource(R.string.check_computer), Modifier.testTag("check-computer"), color = LocalPalette.current.text)
        } else if (store.questionClosed) {
            Text(stringResource(R.string.question_closed), Modifier.testTag("question-closed"), color = LocalPalette.current.text)
            LaunchedEffect(store) {
                try { kotlinx.coroutines.delay(4000) } finally { store.questionClosed = false }
            }
        }
        Composer(model, store, agent, enabled = !store.gone && !store.checkQuestion && !blocked, openVoiceSettings = openVoiceSettings)
    }
}

/** Cards come up from the composer and go back into it, never pop. */
@Composable
private fun Card(shown: Boolean, content: @Composable () -> Unit) {
    AnimatedVisibility(shown, enter = slideInVertically { it / 2 } + fadeIn(), exit = slideOutVertically { it / 2 } + fadeOut()) { content() }
}

/** How the session's link stands, said under its title when it is not fine (LinkWatch in ios/App/RootView.swift). */
enum class SessionLink { Fine, Connecting, Updating, Offline, Lost }

/**
 * The session's title with one quiet line under it (ios/App/SessionHeader.swift): how the link
 * stands when it is not fine, else the model, the agent's mode when it is not the usual one, and how
 * full the context is. It is the session's menu: its files and its settings.
 */
@Composable
private fun SessionHeader(model: AppModel, store: SessionStore, title: String, agent: String, back: () -> Unit, openFiles: () -> Unit, openSettings: () -> Unit) {
    val p = LocalPalette.current
    var menu by remember { mutableStateOf(false) }
    val link = sessionLink(model, store)
    Box(Modifier.fillMaxWidth().statusBarsPadding().heightIn(min = 56.dp).padding(horizontal = 4.dp)) {
        IconButton(back, Modifier.align(Alignment.CenterStart).testTag("back")) {
            Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back))
        }
        // A long title ends in "…" before the back button.
        Box(Modifier.align(Alignment.Center).padding(horizontal = 52.dp)) {
            Column(
                Modifier.widthIn(min = 120.dp).heightIn(min = 44.dp).clickable { menu = true }.padding(horizontal = 8.dp, vertical = 4.dp)
                    .semantics(mergeDescendants = true) {}.testTag("session-header"),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(title, Modifier.weight(1f, fill = false), style = ChatFont.heading, color = p.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Icon(Icons.Filled.KeyboardArrowDown, null, Modifier.size(16.dp).background(p.sunken, androidx.compose.foundation.shape.CircleShape), tint = p.secondary)
                }
                when {
                    link != SessionLink.Fine -> LinkLabel(link)
                    else -> metaLine(store.meta, Catalog.shared.agent(agent, HostID.host(store.id))?.modes.orEmpty(), p)?.let {
                        Text(it, Modifier.testTag("meta-line"), style = ChatFont.note, fontWeight = FontWeight.Medium, color = p.secondary, maxLines = 1)
                    }
                }
            }
            DropdownMenu(menu, { menu = false }) {
                DropdownMenuItem(text = { Text(stringResource(R.string.show_files)) }, onClick = {
                    menu = false
                    openFiles()
                }, modifier = Modifier.testTag("session-files"))
                DropdownMenuItem(text = { Text(stringResource(R.string.session_settings)) }, onClick = {
                    menu = false
                    openSettings()
                }, modifier = Modifier.testTag("session-settings"))
            }
        }
    }
}

/**
 * "Opus 5.5 · Plan · 42%": the mode when it is not the agent's usual one (the first of `modes`);
 * the context turns orange, then red, as it fills.
 */
@Composable
private fun metaLine(meta: Meta?, modes: List<Named>, p: Palette): AnnotatedString? {
    meta ?: return null
    val parts = mutableListOf<AnnotatedString>()
    meta.model?.let { parts += AnnotatedString(it) }
    meta.mode?.takeIf { it != modes.firstOrNull()?.id }?.let { m -> modes.firstOrNull { it.id == m }?.let { parts += AnnotatedString(Catalog.shared.word(it.name)) } }
    meta.contextPct?.let { c ->
        val pct = "${Math.round(c)}%"
        parts += if (c >= 75) buildAnnotatedString { withStyle(SpanStyle(color = contextColor(c, p))) { append(pct) } } else AnnotatedString(pct)
    }
    if (parts.isEmpty()) return null
    return buildAnnotatedString {
        parts.forEachIndexed { i, part ->
            if (i > 0) append(" · ")
            append(part)
        }
    }
}

/** The link of the session's own computer, a moment late so a quick reconnect never flashes; "Updating…" until its first news. */
@Composable
fun sessionLink(model: AppModel, store: SessionStore): SessionLink {
    val c = model.link(store.id)
    val state by c.state.collectAsState()
    val lost by c.lost.collectAsState()
    val now = when {
        lost -> SessionLink.Lost
        state is ConnState.Online -> if (!store.fresh && !store.gone && !model.isDemo) SessionLink.Updating else SessionLink.Fine
        state is ConnState.Connecting -> SessionLink.Connecting
        else -> SessionLink.Offline
    }
    var shown by remember { mutableStateOf(SessionLink.Fine) }
    LaunchedEffect(now) {
        if (now != SessionLink.Fine && now != SessionLink.Lost && shown == SessionLink.Fine) delay(com.relsett.mau.LinkState.SAY_AFTER_MS)
        shown = now
    }
    return shown
}

/** The link in a few words, with a spinner while it is on its way back. */
@Composable
private fun LinkLabel(state: SessionLink) {
    val p = LocalPalette.current
    Row(Modifier.testTag(if (state == SessionLink.Lost) "connection-lost" else "connection"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        when (state) {
            SessionLink.Connecting, SessionLink.Updating -> Loader(11.dp)
            SessionLink.Lost -> Icon(Icons.Filled.Warning, null, Modifier.size(12.dp), tint = p.attention)
            else -> {}
        }
        val words = when (state) {
            SessionLink.Fine -> return@Row
            SessionLink.Connecting -> R.string.connecting
            SessionLink.Updating -> R.string.updating
            SessionLink.Offline -> R.string.offline
            SessionLink.Lost -> R.string.cant_reach
        }
        Text(stringResource(words), style = ChatFont.note, fontWeight = FontWeight.Medium, color = p.secondary, maxLines = 1)
    }
}

/** A subagent's own chat, read-only: it takes its orders from the agent, not from you. */
@Composable
fun SubagentScreen(model: AppModel, id: String, back: () -> Unit, openSubagent: (String) -> Unit, openFile: (String) -> Unit) {
    val p = LocalPalette.current
    val store = model.store(id)
    val parent = id.substringBefore('#')
    val agent = id.substringAfter('#', "")
    val item = model.store(parent).items.lastOrNull { it.tool?.agent == agent }
    val title = item?.let(::subagentName) ?: stringResource(R.string.subagent)
    val link = sessionLink(model, store)
    Column(Modifier.fillMaxSize().background(p.page).navigationBarsPadding().testTag("subagent-screen")) {
        Box(Modifier.fillMaxWidth().statusBarsPadding().heightIn(min = 56.dp).padding(horizontal = 4.dp)) {
            IconButton(back, Modifier.align(Alignment.CenterStart).testTag("back")) {
                Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back))
            }
            Column(Modifier.align(Alignment.Center).padding(horizontal = 60.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(title, style = ChatFont.heading, color = p.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (link != SessionLink.Fine) LinkLabel(link)
            }
        }
        if (store.gone && store.items.isEmpty()) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text(stringResource(R.string.no_chat), style = ChatFont.heading, color = p.secondary)
            }
        } else {
            ChatView(model, store, hasChat = true, openSubagent = openSubagent, openFile = openFile, modifier = Modifier.weight(1f))
        }
    }
}
