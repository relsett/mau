package com.relsett.mau.ui

import android.icu.text.DateFormat
import android.icu.text.MeasureFormat
import android.icu.util.Measure
import android.icu.util.MeasureUnit
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.spring
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.mutableFloatStateOf
import kotlinx.coroutines.Job
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Edit
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import kotlin.math.abs
import kotlin.math.roundToInt
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Clear
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.foundation.Canvas
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.Connection
import com.relsett.mau.Format
import com.relsett.mau.HostID
import com.relsett.mau.Holders
import com.relsett.mau.LinkState
import com.relsett.mau.R
import com.relsett.mau.SessionList
import com.relsett.mau.core.AgentUsage
import com.relsett.mau.core.ConnState
import com.relsett.mau.sayFor
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.Status
import com.relsett.mau.sortMs
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.util.Calendar
import java.util.Date
import java.util.Locale

/** A holder's workspace (`SessionList.Group`) opened on a screen of its own. */
data class WorkspaceRef(val holder: String, val key: String)

/**
 * The sessions (ios/App/SessionsView.swift): Recent, what ran lately by status; or a
 * holder's tab (`Holders`: Herdr, Codex, tmux), what needs you on top and under it the holder's
 * own workspaces, each a row that opens its sessions (`onOpenWorkspace`). Above them a search,
 * the computers when there are several, and the accounts' limits once one runs low. A tap opens
 * a session (`onOpen`); a long press renames or closes it. `prefs`: the tab and computer kept,
 * and the holders Settings hides.
 *
 * `workspace`: one workspace's sessions, newest first, with Back (`back`) and its own search;
 * it goes back by itself once the workspace is gone.
 *
 * `onNewSession(host, folder, space, holder)`: Start agent and + (all null: the computer picked
 * above the list, any folder; the holder of the tab, or the workspace's space).
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun SessionsScreen(
    model: AppModel,
    prefs: ListPrefs,
    openSettings: () -> Unit,
    onOpen: (String) -> Unit = {},
    onNewSession: (host: String?, folder: String?, space: String?, holder: String?) -> Unit = { _, _, _, _ -> },
    onOpenWorkspace: (WorkspaceRef) -> Unit = {},
    workspace: WorkspaceRef? = null,
    back: () -> Unit = {},
) {
    val sessions by model.sessions.collectAsState()
    val loaded by model.list.loaded.collectAsState()
    val unpaired by model.connection.unpaired.collectAsState()
    val seen by model.list.lastSeen.collectAsState()
    val usage by model.list.usage.collectAsState()
    val ticket by model.ticket.collectAsState()
    val extras by model.extras.collectAsState()
    val primaryName by model.primaryName.collectAsState()
    val p = LocalPalette.current
    var query by rememberSaveable { mutableStateOf("") }
    var confirmForget by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<Pair<String, String>?>(null) }
    var closing by remember { mutableStateOf<SessionInfo?>(null) }
    var failure by remember { mutableStateOf<Pair<Int, Throwable>?>(null) }

    // Each computer: does it answer now, and has it been away a while (its sessions as they were).
    val primaryLink = links(model.connection)
    val extraLinks = extras.associate { h -> key(h.host) { h.host to links(h.connection) } }
    fun linkOf(id: String) = HostID.host(id)?.let { extraLinks[it] } ?: primaryLink

    // A session that just went quiet moves down once it has settled.
    var tick by remember { mutableIntStateOf(0) }
    LaunchedEffect(sessions, tick) {
        val at = model.list.settlesAt() ?: return@LaunchedEffect
        delay(at - System.currentTimeMillis() + 200)
        tick++
    }

    // The computer picked above the list; one since forgotten shows every computer again.
    val chosen = when {
        prefs.host == "mac" && ticket != null && extras.isNotEmpty() -> "mac"
        extras.any { it.host == prefs.host } -> prefs.host
        else -> ""
    }
    val chosenExtra = extras.firstOrNull { it.host == chosen }
    val chosenExtraName = chosenExtra?.name?.collectAsState()?.value
    val chosenName = when (chosen) {
        "" -> null
        "mac" -> primaryName
        else -> chosenExtraName
    }
    val chosenHost = if (chosen == "" || chosen == "mac") null else chosen
    fun onChosen(s: SessionInfo) = when (chosen) {
        "" -> true
        "mac" -> HostID.host(s.id) == null
        else -> HostID.host(s.id) == chosen
    }

    val status: (SessionInfo) -> Status = { model.list.steadyStatus(it) }
    val isUnread: (SessionInfo) -> Boolean = { model.list.isUnread(it, seen) }
    val onHost = remember(sessions, chosen) { sessions.filter(::onChosen) }
    // A holder hidden in Settings: its tab and its sessions, everywhere in the list.
    val here = remember(onHost, prefs.hidden) {
        val hidden = Holders.hiding(prefs.hidden, onHost)
        onHost.filterNot { it.backend in hidden }
    }
    val holders = remember(here) { Holders.present(here) }
    val current = ListPrefs.current(prefs.tab, holders)
    // A workspace's screen: its group as its holder has it now, on whichever computer it is.
    val group = workspace?.let { w ->
        remember(sessions, w) { SessionList.groups(sessions.filter { it.backend == w.holder }).firstOrNull { it.key == w.key } }
    }
    // Gone once it was there: not while the list (or its computer's) is still on its way, as
    // after Android brings the screen back.
    if (workspace != null) {
        var seen by remember(workspace) { mutableStateOf(false) }
        LaunchedEffect(group == null) { if (group != null) seen = true else if (seen) back() }
    }
    val shown = remember(here, query, current, group) {
        if (workspace != null) (group?.sessions ?: emptyList()).filter { SessionList.matches(it, query) }
        else here.filter { SessionList.matches(it, query) && (current == ListPrefs.RECENT || it.backend == current) }
    }
    val now = remember(sessions, tick, query) { System.currentTimeMillis() }
    val open: (String) -> Unit = { id ->
        model.markSeen(id)
        onOpen(id)
    }

    // The card swiped open to its actions: one at a time, put back as the list scrolls.
    var swiped by remember { mutableStateOf<String?>(null) }
    fun LazyListScope.rows(list: List<SessionInfo>, section: String, place: (SessionInfo) -> String?) {
        // If a session starts working and moves to the top, stay in the workspace.
        items(list, key = { "$section/${it.id}/${it.instance}" }) { s ->
            val link = linkOf(s.id)
            SessionCard(
                s, place(s), unread = isUnread(s), status = status(s), stale = link.lost, live = link.answers,
                swiped = swiped == s.id,
                onSwiped = { on -> if (on) swiped = s.id else if (swiped == s.id) swiped = null },
                open = { open(s.id) },
                rename = { renaming = s.id to Format.title(s.title) },
                close = { closing = s },
                modifier = Modifier.animateItem(),
            )
        }
    }

    val page = workspace?.let { "workspace:${it.holder}:${it.key}" } ?: current
    val listState = if (query.isEmpty() && sessions.isNotEmpty()) prefs.position(chosen, page)
        else key(chosen, page) { rememberLazyListState() }
    // While you scroll the list, nothing in it moves: the news waits for you to stop.
    LaunchedEffect(listState) {
        snapshotFlow { listState.isScrollInProgress }.collect {
            model.list.freeze(it)
            if (it) swiped = null
        }
    }
    DisposableEffect(listState) { onDispose { model.list.freeze(false) } }

    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        // A workspace's screen: Back, + and its name stay while its sessions scroll.
        if (workspace != null) {
            val first = group?.sessions?.firstOrNull()
            Column(Modifier.padding(horizontal = 8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    IconButton(back, Modifier.testTag("back")) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back), tint = p.accent)
                    }
                    Spacer(Modifier.weight(1f))
                    // A new one in this workspace: only Herdr's spaces can be asked for.
                    if (first != null && group.space != null) {
                        IconButton({ onNewSession(HostID.host(first.id), first.cwd, group.space, first.backend) }, Modifier.testTag("new-session")) {
                            Icon(Icons.Filled.Add, stringResource(R.string.list_new_session), tint = p.accent)
                        }
                    }
                }
                Text(
                    group?.name ?: "",
                    Modifier.padding(horizontal = 8.dp),
                    style = MaterialTheme.typography.headlineLarge,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                // Its own computer's link, whichever is picked above the list.
                val host = first?.let { HostID.host(it.id) }
                if (!unpaired) LinkLine(extras.firstOrNull { it.host == host }?.connection ?: model.connection)
            }
        }
        LazyColumn(
            Modifier.fillMaxWidth().weight(1f).testTag("sessions"),
            state = listState,
            contentPadding = PaddingValues(bottom = 16.dp + WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()),
        ) {
            if (workspace != null) {
                item(key = "search") { SearchField(query) { query = it } }
                if (shown.isEmpty() && query.isNotEmpty()) item(key = "no-results") { Quiet(stringResource(R.string.list_no_results, query), "no-results") }
                // A workspace can hold several folders: the card names its own.
                rows(shown, "workspace") { s -> Format.folder(s.cwd).takeIf { group != null && !group.byFolder && !it.equals(group.name, ignoreCase = true) } }
                return@LazyColumn
            }
            item(key = "top") {
                Column(Modifier.padding(horizontal = 8.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        IconButton(openSettings, Modifier.testTag("menu")) {
                            Icon(Icons.Filled.Settings, stringResource(R.string.settings), tint = p.accent)
                        }
                        Spacer(Modifier.weight(1f))
                        IconButton({ onNewSession(chosenHost, null, null, current.takeIf { it != ListPrefs.RECENT }) }, Modifier.testTag("new-session")) {
                            Icon(Icons.Filled.Add, stringResource(R.string.list_new_session), tint = p.accent)
                        }
                    }
                    Text(
                        stringResource(R.string.sessions),
                        Modifier.padding(horizontal = 8.dp),
                        style = MaterialTheme.typography.headlineLarge,
                        fontWeight = FontWeight.Bold,
                    )
                    if (!unpaired) LinkLine(model.listLink)
                }
            }
            model.leaveDemo?.let { leave -> item(key = "demo") { DemoCard(leave) } }
            if (unpaired && !model.isDemo) {
                item(key = "unpaired") { UnpairedCard(rescan = { model.repairing.value = true }, forget = { confirmForget = true }) }
            }
            when {
                sessions.isEmpty() && loaded -> item(key = "empty") {
                    // Only when the computer is there to start it.
                    EmptyState(start = if (!unpaired && primaryLink.online) ({ onNewSession(chosenHost, null, null, null) }) else null)
                }
                // Turned away, the computer sends no list: the card above says what to do.
                sessions.isEmpty() && unpaired -> {}
                sessions.isEmpty() -> item(key = "loading") {
                    Box(Modifier.fillMaxWidth().padding(48.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator(Modifier.size(30.dp)) }
                }
                else -> {
                    item(key = "search") { SearchField(query) { query = it } }
                    stickyHeader(key = "tabs") {
                        Column(Modifier.fillMaxWidth().background(p.page)) {
                            TabSwitch(holders, current, prefs::choose)
                            if (extras.isNotEmpty()) HostRow(chosen, prefs::pick) { chip ->
                                chip(stringResource(R.string.list_all_computers), "", null)
                                if (ticket != null) chip(primaryName, "mac", primaryLink.answers)
                                for (h in extras) chip(h.name.collectAsState().value, h.host, extraLinks[h.host]?.answers ?: false)
                            }
                        }
                    }
                    // The limits are the primary's: not over another computer's sessions alone.
                    if (query.isEmpty() && chosenHost == null && Limits.shows(usage)) item(key = "usage") { LimitsLine(usage) }
                    if (shown.isEmpty() && query.isEmpty() && chosenName != null) {
                        // One computer picked, and nothing runs there yet.
                        item(key = "host-empty") { Quiet(stringResource(R.string.list_no_agents_on, chosenName), "host-empty") }
                    } else if (shown.isEmpty()) {
                        item(key = "no-results") { Quiet(stringResource(R.string.list_no_results, query), "no-results") }
                    }
                    val place: (SessionInfo) -> String? = { it.group.ifEmpty { Format.folder(it.cwd) } }
                    val recent = current == ListPrefs.RECENT
                    val searching = query.isNotEmpty()
                    val sections = SessionList.sections(shown, searching, status, isUnread, now, recent)
                    val top = listOf(
                        R.string.list_waiting_for_you to sections.waiting,
                        R.string.list_new_replies to sections.unread,
                        R.string.list_working to sections.working,
                        R.string.list_others to sections.others,
                    )
                    for ((title, list) in top) {
                        if (list.isEmpty() || (title == R.string.list_others && !recent && !searching)) continue
                        item(key = "top:$title") { SectionTitle(stringResource(title), Modifier.padding(start = 20.dp, end = 20.dp, top = 14.dp, bottom = 4.dp)) }
                        rows(list, "top:$title", place)
                    }
                    if (recent) {
                        if (shown.isNotEmpty() && top.all { it.second.isEmpty() }) {
                            item(key = "nothing-recent") { Quiet(stringResource(R.string.list_nothing_recent), "nothing-recent") }
                        }
                    } else if (!searching) {
                        val groups = SessionList.groups(here.filter { it.backend == current })
                        if (groups.isNotEmpty()) item(key = "workspaces") {
                            SectionTitle(stringResource(R.string.list_workspaces), Modifier.padding(start = 20.dp, end = 20.dp, top = 14.dp, bottom = 4.dp))
                        }
                        groups.forEachIndexed { i, g ->
                            item(key = "workspace:" + g.key) {
                                WorkspaceRow(g, first = i == 0, last = i == groups.lastIndex, status, isUnread, Modifier.animateItem()) {
                                    onOpenWorkspace(WorkspaceRef(g.sessions[0].backend, g.key))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if (confirmForget) {
        AlertDialog(
            onDismissRequest = { confirmForget = false },
            title = { Text(stringResource(R.string.forget_computer_q)) },
            confirmButton = {
                TextButton({
                    confirmForget = false
                    model.forget()
                }, Modifier.testTag("confirm-forget")) { Text(stringResource(R.string.forget), color = p.danger) }
            },
            dismissButton = { TextButton({ confirmForget = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    renaming?.let { (id, title) ->
        // An empty name gives back the agent's own (the field's placeholder says so).
        var name by remember(id) { mutableStateOf(title) }
        AlertDialog(
            onDismissRequest = { renaming = null },
            title = { Text(stringResource(R.string.rename)) },
            text = {
                NameField(name, { name = it }, Modifier.testTag("rename-field"), stringResource(R.string.name), stringResource(R.string.list_agents_name))
            },
            confirmButton = {
                TextButton({
                    renaming = null
                    // Unchanged, the agent's own title stays its own (not pinned as a name).
                    if (name.trim() != title) act(model, R.string.list_rename_failed, { failure = it }) { model.rename(id, name.trim()) }
                }, Modifier.testTag("rename-save")) { Text(stringResource(R.string.save)) }
            },
            dismissButton = { TextButton({ renaming = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    closing?.let { s ->
        AlertDialog(
            onDismissRequest = { closing = null },
            title = { Text(Format.title(s.title)) },
            confirmButton = {
                TextButton({
                    closing = null
                    act(model, R.string.list_close_failed, { failure = it }) { model.close(s.id) }
                }, Modifier.testTag("confirm-close")) { Text(stringResource(R.string.list_close_session), color = p.danger) }
            },
            dismissButton = { TextButton({ closing = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    failure?.let { (title, e) ->
        AlertDialog(
            onDismissRequest = { failure = null },
            title = { Text(stringResource(title)) },
            text = { Text(failureText(e)) },
            confirmButton = { TextButton({ failure = null }) { Text(stringResource(R.string.list_ok)) } },
        )
    }
}

/**
 * Asks a computer for something in the model's scope, so that leaving the list (a session opened
 * meanwhile) does not cancel it; a failure is said, under `title`.
 */
private fun act(model: AppModel, title: Int, failed: (Pair<Int, Throwable>) -> Unit, ask: suspend () -> Unit) {
    model.scope.launch {
        try {
            ask()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            failed(title to e)
        }
    }
}

/** A computer's link as the list shows it. */
private data class Links(val online: Boolean, val lost: Boolean) {
    /** It answers now: what is asked of it can be done. */
    val answers: Boolean get() = online && !lost
}

@Composable
private fun links(c: Connection): Links {
    val state by c.state.collectAsState()
    val lost by c.lost.collectAsState()
    return Links(state is ConnState.Online, lost)
}

/** What went wrong, in words for the screen (`sayFor`, ErrorWords.kt). */
@Composable
private fun failureText(e: Throwable): String = e.sayFor(LocalContext.current)

/** The search over every session: title, folder, agent. */
@Composable
private fun SearchField(query: String, change: (String) -> Unit) {
    val p = LocalPalette.current
    BasicTextField(
        query, change,
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp).testTag("search"),
        singleLine = true,
        textStyle = MaterialTheme.typography.bodyLarge.copy(color = p.text),
        cursorBrush = SolidColor(p.accent),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        decorationBox = { field ->
            Row(
                Modifier.background(p.sunken, CircleShape).heightIn(min = 44.dp).padding(start = 12.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Filled.Search, null, Modifier.size(20.dp), tint = p.secondary)
                Box(Modifier.weight(1f).padding(horizontal = 8.dp)) {
                    if (query.isEmpty()) Text(stringResource(R.string.list_search), style = MaterialTheme.typography.bodyLarge, color = p.secondary)
                    field()
                }
                if (query.isNotEmpty()) {
                    IconButton({ change("") }, Modifier.size(36.dp).testTag("search-clear")) {
                        Icon(Icons.Filled.Clear, stringResource(R.string.cancel), Modifier.size(18.dp), tint = p.secondary)
                    }
                }
            }
        },
    )
}

/**
 * Tab widths in one row: equal when every tab fits in an equal slot, stretched to fill
 * `available` when their natural widths fit, or natural widths for horizontal scrolling.
 */
internal fun tabWidths(natural: List<Int>, available: Int, spacing: Int): List<Int> {
    if (natural.isEmpty()) return emptyList()
    val gaps = spacing * (natural.size - 1)
    val total = natural.sum() + gaps
    if (available <= total) return natural
    val equal = (available - gaps) / natural.size
    if (natural.max() <= equal) {
        // Spread any remainder pixels so the tabs fill `available` without a gap.
        val rem = (available - gaps) - equal * natural.size
        return List(natural.size) { i -> equal + if (i < rem) 1 else 0 }
    }
    val extra = (available - total) / natural.size
    val rem = (available - total) - extra * natural.size
    return natural.mapIndexed { i, w -> w + extra + if (i < rem) 1 else 0 }
}

/**
 * Recent, then a tab for each holder: big and easy to hit, the highlight sliding from one to the
 * other, scrolling sideways once the labels would crowd each other. A holder's name is its
 * product's own, not translated.
 */
@Composable
private fun TabSwitch(holders: List<String>, current: String, choose: (String) -> Unit) {
    val p = LocalPalette.current
    val density = LocalDensity.current
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val tabs = listOf(ListPrefs.RECENT to stringResource(R.string.list_recent)) + holders.map { it to Holders.name(it) }
    val selected = tabs.indexOfFirst { it.first == current }.coerceAtLeast(0)
    val scroll = rememberScrollState()
    val slots = remember { mutableStateMapOf<String, Pair<Int, Int>>() }
    val pillX = remember { Animatable(0f) }
    val pillW = remember { Animatable(0f) }
    var placed by remember { mutableStateOf(false) }
    var lastTab by remember { mutableStateOf(current) }

    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val marginPx = with(density) { 16.dp.roundToPx() }
        val trackPadPx = with(density) { 2.dp.roundToPx() }
        val spacingPx = with(density) { 4.dp.roundToPx() }
        val minTabPx = with(density) { 44.dp.roundToPx() }
        val availablePx = (constraints.maxWidth - marginPx * 2 - trackPadPx * 2).coerceAtLeast(0)

        val currentSlot = slots[current]
        LaunchedEffect(current, currentSlot, availablePx, scroll.maxValue) {
            val (x, w) = currentSlot ?: return@LaunchedEffect
            val scrollTo = (x + w / 2 - availablePx / 2).coerceIn(0, scroll.maxValue)
            if (!placed) {
                pillX.snapTo(x.toFloat())
                pillW.snapTo(w.toFloat())
                placed = true
                lastTab = current
                scroll.scrollTo(scrollTo)
            } else if (lastTab != current) {
                lastTab = current
                val spec = spring<Float>(stiffness = Spring.StiffnessMediumLow)
                launch { pillX.animateTo(x.toFloat(), spec) }
                launch { pillW.animateTo(w.toFloat(), spec) }
                // Own child job so a user drag interrupting scroll does not cancel the pill animation.
                launch { scroll.animateScrollTo(scrollTo) }
            } else {
                pillX.snapTo(x.toFloat())
                pillW.snapTo(w.toFloat())
                launch { scroll.scrollTo(scrollTo) }
            }
        }

        Box(Modifier.fillMaxWidth().horizontalScroll(scroll).padding(horizontal = 16.dp, vertical = 4.dp)) {
            Box(Modifier.background(p.sunken, CircleShape).padding(2.dp).testTag("sessions-tab")) {
                Layout(
                    content = {
                        Box(Modifier.shadow(2.dp, CircleShape).background(p.surface, CircleShape))
                        for ((t, words) in tabs) {
                            val on = current == t
                            Box(
                                Modifier.heightIn(min = 44.dp).clip(CircleShape)
                                    .onPlaced { coords ->
                                        val parentW = coords.parentLayoutCoordinates?.size?.width ?: 0
                                        val physX = coords.positionInParent().x.roundToInt()
                                        val w = coords.size.width
                                        // Logical start offset so RTL placeRelative and horizontalScroll both agree.
                                        val logicalX = if (rtl) (parentW - physX - w).coerceAtLeast(0) else physX
                                        val pos = logicalX to w
                                        if (slots[t] != pos) slots[t] = pos
                                    }
                                    .selectable(selected = on, role = Role.Tab) { choose(t) }.testTag("tab-$t"),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    words, Modifier.padding(horizontal = 14.dp), fontWeight = FontWeight.SemiBold,
                                    color = if (on) p.text else p.secondary, maxLines = 1, softWrap = false,
                                )
                            }
                        }
                    },
                ) { measurables, _ ->
                    val pillMeasurable = measurables[0]
                    val tabMeasurables = measurables.subList(1, measurables.size)
                    val natural = tabMeasurables.map { it.maxIntrinsicWidth(Constraints.Infinity).coerceAtLeast(minTabPx) }
                    val widths = tabWidths(natural, availablePx, spacingPx)
                    val height = tabMeasurables.maxOfOrNull { it.minIntrinsicHeight(Constraints.Infinity) }
                        ?.coerceAtLeast(minTabPx) ?: minTabPx
                    val tabPlaceables = tabMeasurables.mapIndexed { i, m ->
                        m.measure(Constraints.fixed(widths[i], height))
                    }
                    val xs = IntArray(widths.size)
                    var cursor = 0
                    for (i in widths.indices) {
                        xs[i] = cursor
                        cursor += widths[i] + if (i < widths.lastIndex) spacingPx else 0
                    }
                    val selW = (if (placed) pillW.value.roundToInt() else widths.getOrElse(selected) { 0 })
                        .coerceIn(0, cursor)
                    val selX = (if (placed) pillX.value.roundToInt() else xs.getOrElse(selected) { 0 })
                        .coerceIn(0, (cursor - selW).coerceAtLeast(0))
                    val pillPlaceable = pillMeasurable.measure(Constraints.fixed(selW, height))
                    layout(cursor, height) {
                        pillPlaceable.placeRelative(selX, 0)
                        for (i in tabPlaceables.indices) {
                            tabPlaceables[i].placeRelative(xs[i], 0)
                        }
                    }
                }
            }
        }
    }
}

/** The computers above the list, when there is more than one: all of them, or one at a time. */
@Composable
private fun HostRow(chosen: String, pick: (String) -> Unit, chips: @Composable (chip: @Composable (String, String, Boolean?) -> Unit) -> Unit) {
    val p = LocalPalette.current
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 4.dp).testTag("host-filter"),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        chips { name, tag, online ->
            val on = chosen == tag
            Row(
                Modifier.clip(CircleShape)
                    .background(if (on) p.accent.copy(alpha = 0.22f) else p.secondary.copy(alpha = 0.12f))
                    .border(1.dp, if (on) p.accent else Color.Transparent, CircleShape)
                    .selectable(selected = on, role = Role.Tab) { pick(tag) }
                    .heightIn(min = 34.dp).padding(horizontal = 12.dp)
                    .testTag("host-chip"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (online != null) {
                    Box(Modifier.size(7.dp).background(if (online) p.added else p.secondary.copy(alpha = 0.5f), CircleShape).testTag(if (online) "host-online" else "host-offline"))
                }
                Text(name, style = MaterialTheme.typography.bodyMedium, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1)
            }
        }
    }
}

/** The accounts' limits, once one runs low (75%). */
object Limits {
    fun shows(usage: List<AgentUsage>): Boolean = usage.any { u -> u.limits.any { it.usedPct >= 75 } }
}

private fun usageColor(used: Double, p: Palette): Color = when {
    used >= 90 -> p.danger
    used >= 75 -> p.attention
    else -> p.accent
}

/**
 * The limits at the top of the list, in words (LimitsLine in ios/App/UsageViews.swift):
 * "Codex has used 88% of the weekly limit · resets Sun 01:00".
 */
@Composable
private fun LimitsLine(usage: List<AgentUsage>) {
    val p = LocalPalette.current
    val locale = LocalConfiguration.current.locales[0]
    Column(
        Modifier.padding(start = 20.dp, end = 20.dp, top = 6.dp, bottom = 4.dp).semantics(mergeDescendants = true) {}.testTag("usage"),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        for (u in usage) for (l in u.limits.filter { it.usedPct >= 75 }) {
            val color = usageColor(l.usedPct, p)
            val pct = "${Math.round(l.usedPct)}%"
            val line = stringResource(R.string.list_limit_used, Format.agent(u.agent), pct, phrase(l.label))
            val resets = if (l.resetsMs > 0) " · " + stringResource(R.string.list_resets, resetsAt(l.resetsMs, locale)) else ""
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                UsageRing(l.usedPct, color)
                // One text, so a long line wraps as a sentence, not in columns.
                Text(
                    buildAnnotatedString {
                        val at = line.indexOf(pct)
                        if (at < 0) append(line) else {
                            append(line.substring(0, at))
                            withStyle(SpanStyle(color = color, fontWeight = FontWeight.Bold)) { append(pct) }
                            append(line.substring(at + pct.length))
                        }
                        append(resets)
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = p.secondary,
                )
            }
        }
    }
}

/** "7d" → "the weekly limit", "5h" → "the 5-hour limit": the limit inside a sentence. */
@Composable
private fun phrase(label: String): String {
    val n = label.dropLast(1).toIntOrNull()
    return when {
        n == null -> stringResource(R.string.list_limit_other, label)
        label.endsWith("h") -> pluralStringResource(R.plurals.list_limit_hours, n, n)
        label.endsWith("d") && n == 7 -> stringResource(R.string.list_limit_weekly)
        label.endsWith("d") -> pluralStringResource(R.plurals.list_limit_days, n, n)
        else -> stringResource(R.string.list_limit_other, label)
    }
}

/** "14:00" today, "Fri 01:00" later. */
private fun resetsAt(ms: Long, locale: Locale): String {
    val then = Calendar.getInstance().apply { timeInMillis = ms }
    val today = Calendar.getInstance()
    val sameDay = then.get(Calendar.YEAR) == today.get(Calendar.YEAR) && then.get(Calendar.DAY_OF_YEAR) == today.get(Calendar.DAY_OF_YEAR)
    return DateFormat.getInstanceForSkeleton(if (sameDay) "jmm" else "EEEjmm", locale).format(Date(ms))
}

/** How much of a limit is used, as a small ring: full at 100%, starting at the top. */
@Composable
private fun UsageRing(used: Double, color: Color) {
    val track = LocalPalette.current.text.copy(alpha = 0.15f)
    Canvas(Modifier.size(12.dp)) {
        val stroke = Stroke(width = 2.dp.toPx(), cap = StrokeCap.Round)
        drawCircle(track, style = Stroke(width = 2.dp.toPx()))
        drawArc(color, -90f, 360f * (used.coerceIn(2.0, 100.0) / 100).toFloat(), useCenter = false, style = stroke)
    }
}

/** One line where something is not there: a computer with nothing running, a search with no match. */
@Composable
private fun Quiet(words: String, tag: String) {
    Text(
        words,
        Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 40.dp).testTag(tag),
        style = MaterialTheme.typography.titleMedium,
        fontWeight = FontWeight.SemiBold,
        color = LocalPalette.current.secondary,
        textAlign = TextAlign.Center,
    )
}

@Composable
private fun SectionTitle(words: String, modifier: Modifier = Modifier) {
    Text(
        words,
        modifier,
        style = MaterialTheme.typography.titleSmall,
        fontWeight = FontWeight.SemiBold,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

/**
 * A holder's workspace in its tab: its name, a dot while a session in it waits for you (orange),
 * works or has a reply to read, how many sessions it holds. The rows join into one card.
 */
@Composable
private fun WorkspaceRow(
    g: SessionList.Group, first: Boolean, last: Boolean, status: (SessionInfo) -> Status, unread: (SessionInfo) -> Boolean,
    modifier: Modifier = Modifier, open: () -> Unit,
) {
    val p = LocalPalette.current
    val states = g.sessions.map(status)
    val sign = when {
        Status.BLOCKED in states -> p.attention to stringResource(R.string.list_waiting_for_you)
        Status.WORKING in states -> p.accent to stringResource(R.string.list_working)
        g.sessions.any(unread) -> p.accent to stringResource(R.string.list_unread)
        else -> null
    }
    val top = if (first) Radius.card else 0.dp
    val bottom = if (last) Radius.card else 0.dp
    val shape = RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom)
    Column(modifier.fillMaxWidth().padding(horizontal = 16.dp).clip(shape).background(p.surface).clickable(role = Role.Button, onClick = open).testTag("workspace")) {
        if (!first) Box(Modifier.padding(start = 16.dp).fillMaxWidth().height(0.5.dp).background(p.secondary.copy(alpha = 0.3f)))
        Row(
            Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(g.name, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, color = p.text)
            sign?.let { (color, words) ->
                Box(Modifier.size(8.dp).background(color, CircleShape).semantics { contentDescription = words })
            }
            Text("${g.sessions.size}", style = MaterialTheme.typography.bodySmall, color = p.secondary)
            Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(18.dp), tint = p.secondary)
        }
    }
}

/** Paired, and nothing runs yet: how an agent shows up here, and the way to start one. */
@Composable
private fun EmptyState(start: (() -> Unit)?) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 48.dp).testTag("sessions-empty"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        CatImage(Cat.Thinking, 150.dp)
        Text(stringResource(R.string.no_agents), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold)
        Text(stringResource(R.string.no_agents_hint), color = LocalPalette.current.secondary, textAlign = TextAlign.Center)
        if (start != null) {
            Button(start, Modifier.padding(top = 8.dp).testTag("empty-start")) { Text(stringResource(R.string.list_start_agent)) }
        }
    }
}

/**
 * The link under the title, a moment late so a quick reconnect never flashes (LinkWatch in
 * ios/App/RootView.swift): "Connecting…" once it lasts, "No connection" with Try again, nothing
 * when online.
 */
@Composable
private fun LinkLine(connection: Connection) {
    val state by connection.state.collectAsState()
    val lost by connection.lost.collectAsState()
    val now = LinkState.of(state, lost)
    var shown by rememberSaveable { mutableStateOf(LinkState.Fine) }
    LaunchedEffect(now) {
        if (now != LinkState.Fine && shown == LinkState.Fine) delay(LinkState.SAY_AFTER_MS)
        shown = now
    }
    val p = LocalPalette.current
    when (shown) {
        LinkState.Fine -> {}
        LinkState.Connecting -> Row(
            Modifier.padding(horizontal = 8.dp, vertical = 6.dp).testTag("connecting"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 1.5.dp, color = p.secondary)
            Text(stringResource(R.string.connecting), style = MaterialTheme.typography.bodyMedium, color = p.secondary)
        }
        LinkState.Offline -> Row(
            Modifier.padding(start = 8.dp).testTag("offline"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(stringResource(R.string.no_connection), style = MaterialTheme.typography.bodyMedium, color = p.secondary)
            TextButton({ connection.retry() }, Modifier.testTag("try-again")) { Text(stringResource(R.string.try_again)) }
        }
    }
}

/** The demo says it is one, and how to leave it for pairing. */
@Composable
private fun DemoCard(leave: () -> Unit) {
    Card(Modifier.testTag("demo-banner")) {
        Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.demo), Modifier.weight(1f), fontWeight = FontWeight.SemiBold)
            Button(leave, Modifier.testTag("leave-demo")) { Text(stringResource(R.string.connect_a_computer)) }
        }
    }
}

/** The computer no longer knows this phone: say so, keep everything, and offer a new code. */
@Composable
private fun UnpairedCard(rescan: () -> Unit, forget: () -> Unit) {
    Card(Modifier.testTag("unpaired")) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(stringResource(R.string.forgot_phone), fontWeight = FontWeight.SemiBold)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Button(rescan, Modifier.weight(1f).testTag("rescan")) { Text(stringResource(R.string.scan_again)) }
                TextButton(forget, Modifier.padding(start = 8.dp)) { Text(stringResource(R.string.forget), color = LocalPalette.current.danger) }
            }
        }
    }
}


@Composable
private fun Card(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Surface(
        modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
        shape = RoundedCornerShape(Radius.card),
        color = LocalPalette.current.surface,
        content = content,
    )
}


/** "now", "5 min", "2 hr", "3 days", then the date: how long ago, without "ago". */
@Composable
private fun Age(ms: Long) {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(30_000)
            now = System.currentTimeMillis()
        }
    }
    val locale = LocalConfiguration.current.locales[0]
    Text(
        age(ms, now, stringResource(R.string.now), locale),
        style = MaterialTheme.typography.bodySmall,
        color = LocalPalette.current.secondary,
        maxLines = 1,
    )
}

private fun age(ms: Long, now: Long, nowWord: String, locale: Locale): String {
    if (ms <= 0) return ""
    val secs = (now - ms) / 1000
    if (secs < 60) return nowWord
    val f = MeasureFormat.getInstance(locale, MeasureFormat.FormatWidth.SHORT)
    return when {
        secs < 3600 -> f.format(Measure(secs / 60, MeasureUnit.MINUTE))
        secs < 86_400 -> f.format(Measure(secs / 3600, MeasureUnit.HOUR))
        secs < 7 * 86_400 -> f.format(Measure(secs / 86_400, MeasureUnit.DAY))
        else -> DateFormat.getInstanceForSkeleton("dMMM", locale).format(Date(ms))
    }
}

/**
 * A session in the list: its card says what it is; one sign at the edge says how it stands (the
 * waiting cat: waiting for you; the reading cat: working; the dozing cat: a reply to read). A tap
 * opens it; a long press, or a swipe to the left (Rename and Close under it, as iOS's swipe
 * actions), renames or closes it, while its computer answers.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SessionCard(
    s: SessionInfo, place: String?, unread: Boolean, status: Status, stale: Boolean, live: Boolean,
    swiped: Boolean, onSwiped: (Boolean) -> Unit,
    open: () -> Unit, rename: () -> Unit, close: () -> Unit, modifier: Modifier = Modifier,
) {
    val p = LocalPalette.current
    // A question for you, and the computer still there to take the answer.
    val waiting = status == Status.BLOCKED && !stale
    val shape = RoundedCornerShape(Radius.card)
    var menu by remember { mutableStateOf(false) }
    // How far the card is swiped to the left (0: closed; -reveal: its actions show). Moved at
    // once while dragged, animated only to where it settles.
    val reveal = with(LocalDensity.current) { SWIPE_REVEAL.toPx() }
    var dx by remember { mutableFloatStateOf(0f) }
    val showsActions by remember { derivedStateOf { dx < 0f } }
    val scope = rememberCoroutineScope()
    var settling by remember { mutableStateOf<Job?>(null) }
    fun settle(open: Boolean) {
        settling?.cancel()
        settling = scope.launch { animate(dx, if (open) -reveal else 0f) { v, _ -> dx = v } }
        onSwiped(open)
    }
    // Another card swiped open, or the list scrolled: this one goes back.
    LaunchedEffect(swiped) { if (!swiped && dx < 0f) settle(false) }
    Box(modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 5.dp)) {
        if (showsActions) {
            Row(Modifier.matchParentSize(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
                SwipeAction(Icons.Filled.Edit, stringResource(R.string.rename), p.fill, live, "swipe-rename") {
                    settle(false)
                    rename()
                }
                SwipeAction(Icons.Filled.Close, stringResource(R.string.close), p.danger, live, "swipe-close") {
                    settle(false)
                    close()
                }
            }
        }
        Surface(
            Modifier.fillMaxWidth()
                .offset { IntOffset(dx.roundToInt(), 0) }
                .draggable(
                    rememberDraggableState { d -> dx = (dx + d).coerceIn(-reveal, 0f) },
                    Orientation.Horizontal,
                    onDragStarted = { settling?.cancel() },
                    onDragStopped = { v -> settle(if (abs(v) > FLING) v < 0 else dx < -reveal / 2) },
                )
                .clip(shape)
                // Open, a tap puts the card back rather than opening the session.
                .combinedClickable(onLongClick = { menu = true }, onClick = { if (dx < 0f) settle(false) else open() })
                .testTag("session-row"),
            shape = shape,
            // Waiting for you: the one warm card in the list.
            color = if (waiting) p.attention.copy(alpha = 0.10f).compositeOver(p.surface) else p.surface,
            border = if (waiting) BorderStroke(1.5.dp, p.attention.copy(alpha = 0.8f)) else null,
        ) {
            Column(Modifier.heightIn(min = 70.dp).padding(horizontal = 16.dp, vertical = 14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Row(verticalAlignment = Alignment.Top) {
                    if (unread) {
                        val words = stringResource(R.string.list_unread)
                        Box(
                            Modifier.padding(top = 7.dp, end = 8.dp).size(9.dp).background(p.accent, CircleShape)
                                .semantics { contentDescription = words }.testTag("unread"),
                        )
                    }
                    Text(
                        Format.title(s.title),
                        Modifier.weight(1f),
                        style = MaterialTheme.typography.bodyLarge,
                        fontWeight = if (unread) FontWeight.Bold else FontWeight.SemiBold,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Spacer(Modifier.width(8.dp))
                    Age(s.sortMs)
                }
                Row(Modifier.heightIn(min = 24.dp), verticalAlignment = Alignment.CenterVertically) {
                    val small = MaterialTheme.typography.bodySmall
                    if (waiting) {
                        Text(stringResource(R.string.waiting_answer), style = small, fontWeight = FontWeight.SemiBold, color = p.attention, maxLines = 1)
                        Text(" · ", style = small, color = p.secondary)
                    }
                    Text(
                        listOfNotNull(place, Format.agent(s.agent)).joinToString(" · "),
                        Modifier.weight(1f),
                        style = small,
                        color = p.secondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    StatusSign(status, stale, unread, phase(s.id))
                }
            }
        }
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem(
                { Text(stringResource(R.string.rename)) },
                onClick = {
                    menu = false
                    rename()
                },
                enabled = live,
                modifier = Modifier.testTag("menu-rename"),
            )
            DropdownMenuItem(
                { Text(stringResource(R.string.list_close_session), color = if (live) p.danger else p.secondary) },
                onClick = {
                    menu = false
                    close()
                },
                enabled = live,
                modifier = Modifier.testTag("menu-close"),
            )
        }
    }
}

/** How far a card swipes to show its actions: two of them and the gaps. */
private val SWIPE_REVEAL = 84.dp * 2 + 16.dp

/** A swipe this fast (px/s) opens or closes the actions whatever the distance. */
private const val FLING = 800f

/** One of the actions under a swiped card: its icon and word on its colour, as on iOS. */
@Composable
private fun SwipeAction(icon: ImageVector, words: String, color: Color, enabled: Boolean, tag: String, act: () -> Unit) {
    Column(
        Modifier.width(84.dp).fillMaxHeight().clip(RoundedCornerShape(Radius.card))
            .background(if (enabled) color else color.copy(alpha = 0.4f))
            .clickable(enabled = enabled, role = Role.Button, onClick = act)
            .testTag(tag),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
    ) {
        Icon(icon, null, Modifier.size(22.dp), tint = Color.White)
        Text(words, style = MaterialTheme.typography.labelSmall, color = Color.White, maxLines = 1)
    }
}

/**
 * One sign per state at the card's edge. Without the computer the status is only the last one
 * known: the cat is still and grey.
 */
@Composable
private fun StatusSign(status: Status, stale: Boolean, unread: Boolean, phase: Double) {
    val size = 48.dp
    val m = Modifier.padding(start = 8.dp).then(if (stale) Modifier.alphaOf(0.35f) else Modifier)
    when (status) {
        Status.BLOCKED -> CatImage(Cat.Waiting, size, stringResource(R.string.list_waiting_for_you), m)
        Status.WORKING -> MovingCat(Moment.Reading, size, still = stale, label = stringResource(R.string.working), modifier = m)
        // Done, with a reply you have not read: the cat that waited dozes off. Read, no cat.
        else -> if (unread) MovingCat(Moment.Dozing, size, still = stale, phase = phase, label = stringResource(R.string.list_finished), modifier = m)
    }
}

private fun Modifier.alphaOf(a: Float) = this.then(Modifier.graphicsLayer { alpha = a })

/** The same for a session every launch, spread over 0…1 (FNV-1a, as SessionCard.phase on iOS). */
internal fun phase(id: String): Double {
    var h = 2166136261u
    for (b in id.toByteArray()) h = (h xor b.toUByte().toUInt()) * 16777619u
    return (h % 1000u).toDouble() / 1000
}
