package com.relsett.mau.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Clear
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import android.icu.text.DateFormat
import android.icu.text.MeasureFormat
import android.icu.util.Measure
import android.icu.util.MeasureUnit
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import java.util.Date
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.Catalog
import com.relsett.mau.Format
import com.relsett.mau.Holders
import com.relsett.mau.HostID
import com.relsett.mau.R
import com.relsett.mau.core.AgentModel
import com.relsett.mau.core.Dir
import com.relsett.mau.core.PastSession
import com.relsett.mau.core.Space
import com.relsett.mau.sayFor
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/** Where to start: a group's "New session here" fills it in. */
data class NewSessionPreset(
    val folder: String? = null,
    /** The Herdr space to open it in. */
    val space: String? = null,
    /** The computer it is on (`HostID`; null: the primary). */
    val host: String? = null,
    /** The holder to open it in (`SessionInfo.backend`): the list's tab or the group's. */
    val holder: String? = null,
)

private const val CODEX_APP = "codex-app"
private const val NEW_SPACE = "new"

/** A holder and the space in it; space null: the one last started in, else its first. */
private data class Place(val holder: String, val space: String? = null)

/** A computer from before holders on spaces has only Herdr TUI's. */
private fun List<Space>.of(holder: String) = filter { (it.holder ?: "herdr") == holder || (holder == "" && it.holder == null) }

/**
 * New Session (ios/App/NewSessionView.swift): the computer, the agent and, under it, where it
 * runs (the holder; for Codex its app first), then the workspace (the holder's own spaces, or a
 * new one named here), the folder (the workspace's own, or any through the browser) and the
 * model; or a past conversation to continue. The first message is typed in the session.
 * Folders, models, spaces and past conversations load side by side, each part filling as its
 * answer comes; the pages over it (folders, models, spaces) do not stop them. `onStart` gets the
 * new session's id.
 */
@Composable
fun NewSessionScreen(model: AppModel, preset: NewSessionPreset, close: () -> Unit, onStart: (String) -> Unit) {
    val context = LocalContext.current
    val ticket by model.ticket.collectAsState()
    val primaryName by model.primaryName.collectAsState()
    val extras by model.extras.collectAsState()
    val scope = rememberCoroutineScope()

    // The computer it starts on: "" for the primary, else another's 16 hex digits.
    var host by remember { mutableStateOf(preset.host ?: if (ticket == null) extras.firstOrNull()?.host ?: "" else "") }
    /** The agent last started; the computer's first when it has not that one. */
    var savedAgent by remember { mutableStateOf(model.prefs.newSessionAgent) }
    var folders by remember { mutableStateOf<List<String>?>(null) }
    var loadFailed by remember { mutableStateOf<String?>(null) }
    /** The folder picked by hand; null: the space's own. */
    var folder by remember { mutableStateOf<String?>(null) }
    var spaces by remember { mutableStateOf<List<Space>>(emptyList()) }
    /** The holders a session can start in now; null from a computer before them, which picks. */
    var starts by remember { mutableStateOf<List<String>?>(null) }
    /** The holders a space can be made in now; null from a computer before them: Herdr TUI. */
    var makes by remember { mutableStateOf<List<String>?>(null) }
    /** Picked on the switch or in the list of spaces; null: the preset's, else the last. */
    var picked by remember { mutableStateOf<Place?>(null) }
    /** The computer has said where it can start (or that it cannot say): until then a Start would leave the holder and the space to the computer. */
    var placed by remember { mutableStateOf(false) }
    /** A draft per computer, kept only while this sheet is open. */
    val spaceNames = remember { mutableStateMapOf<String, String>() }
    val draftHost = host
    val spaceName = spaceNames[draftHost].orEmpty()
    var focusName by remember(host) { mutableStateOf(false) }
    var modelPick by remember { mutableIntStateOf(0) }
    var past by remember { mutableStateOf<List<PastSession>>(emptyList()) }
    var starting by remember { mutableStateOf(false) }
    var startFailed by remember { mutableStateOf<String?>(null) }
    var resuming by remember { mutableStateOf<String?>(null) }
    var resumeFailed by remember { mutableStateOf<Pair<String, String>?>(null) }
    /** The pages over the form: the folder browser's way down, or the folder, model or space list. */
    val browsing = remember { mutableStateListOf<String>() }
    var picking by remember { mutableStateOf<String?>(null) }
    var reload by remember { mutableIntStateOf(0) }
    /** The loads besides the folders' that have answered (empty when the link failed): Retry asks those again. */
    val done = remember { mutableSetOf<Loads>() }

    val chosenHost = host.ifEmpty { null }
    /** The agents the chosen computer starts, in its order. */
    val agents = Catalog.shared.starting(chosenHost)
    /** The agents to pick from: the Codex app is a place for Codex, picked on the switch below. */
    val pickable = agents.filter { it.id != CODEX_APP }
    // Codex picked in the Codex app before it was a place is Codex.
    val want = if (savedAgent == CODEX_APP) "codex" else savedAgent
    val agent = if (pickable.any { it.id == want }) want else pickable.firstOrNull()?.id ?: want
    /** The holders this agent can start in, in the list's order; for Codex its app first. "": a computer from before them, which picks for itself. */
    val places = run {
        val order = Catalog.shared.holderOrder
        val list = (starts ?: listOf(if (spaces.isEmpty()) "" else "herdr")).withIndex()
            .sortedBy { (i, h) -> order.indexOf(h).takeIf { it >= 0 } ?: (order.size + i) }.map { it.value }
        if (agent == "codex" && agents.any { it.id == CODEX_APP }) listOf(CODEX_APP) + list else list
    }
    val sessions by model.sessions.collectAsState()
    /** A computer from before it said so makes a space only in Herdr TUI. */
    fun canMake(holder: String) = makes?.contains(holder) ?: (holder == "herdr" && spaces.of(holder).isNotEmpty())
    /** The space of the session last started in the holder, then the one kept with it: for once that session is gone, or not listed yet with its space. */
    fun lastSpaces(holder: String): List<String> {
        val last = model.prefs.newSessionLast("$host|$holder")
        val session = last.firstOrNull() ?: return emptyList()
        return listOfNotNull(sessions.firstOrNull { it.id == session }?.space, last.getOrNull(1))
    }
    /** The space it opens in: the one picked, else the group's, else the one last started in, else the first; a new one where there is none yet. null: the holder has no spaces. */
    fun spaceIn(holder: String, picked: Place?): String? {
        val here = spaces.of(holder)
        val new = if (canMake(holder)) NEW_SPACE else null
        fun real(id: String?) = here.firstOrNull { it.id == id }?.id
        picked?.takeIf { it.holder == holder }?.space?.let { id -> (if (id == NEW_SPACE) new else real(id))?.let { return it } }
        if (chosenHost == preset.host) real(preset.space)?.let { return it }
        return lastSpaces(holder).firstNotNullOfOrNull { real(it) } ?: here.firstOrNull()?.id ?: new
    }
    /**
     * Where it starts with `picked`. The holder: picked on the switch, else the preset's (its tab
     * or group), else the one this agent was last started in, else the one last started in, else
     * the first. With the space it opens in there.
     */
    fun placeWith(picked: Place?): Place? {
        val mine = chosenHost == preset.host
        // Codex picked in the Codex app before it was a place starts there still.
        val last = model.prefs.newSessionHolder.ifEmpty { if (savedAgent == CODEX_APP) CODEX_APP else "" }
        val known = listOfNotNull(picked?.holder, if (mine) preset.holder else null, model.prefs.newSessionHolderOf(agent).ifEmpty { null }, last)
        val holder = known.firstOrNull { it in places } ?: places.firstOrNull() ?: return null
        return Place(holder, spaceIn(holder, picked))
    }
    val place = placeWith(picked)
    /** The folder the place's space works in: the computer's word, else its sessions' here. */
    fun ownFolder(p: Place?): String? {
        val space = p?.let { at -> spaces.of(at.holder).firstOrNull { it.id == at.space } } ?: return null
        return space.folder ?: sessions.firstOrNull { it.space == space.id && HostID.host(it.id) == chosenHost }?.cwd
    }
    // Where it starts: the folder picked by hand, else the group's, else the space's own, else
    // the one last worked in.
    val shownFolder = folder ?: (if (picked == null && chosenHost == preset.host) preset.folder else null) ?: ownFolder(place) ?: folders?.firstOrNull()
    /** Another holder or space: the folder follows to the space's own; with none to follow (a new space, tmux) it stays where it was. */
    fun pick(p: Place) {
        val before = shownFolder
        picked = p
        folder = if (ownFolder(placeWith(p)) == null) before else null
    }
    /** The agent the computer is asked for: Codex in the Codex app is its own. */
    val started = if (place?.holder == CODEX_APP) CODEX_APP else agent
    val modelsHere = agents.firstOrNull { it.id == started }?.models.orEmpty()
    // The chosen agent's model; one it no longer offers counts as the default.
    val chosenModel = remember(started, modelsHere, modelPick) { model.prefs.newSessionModel(started).takeIf { m -> modelsHere.any { it.id == m } } ?: "" }
    // The Codex app is asked for as an agent, as computers before places know it.
    val holderAsked = if (starts == null || place?.holder == CODEX_APP) null else place?.holder
    /** The name of the space made for it; null: called after its folder. */
    val nameAsked = spaceName.trim().takeIf { starts != null && place?.space == NEW_SPACE && it.isNotEmpty() }
    /** The next one starts where this one did. */
    fun remember(at: Place?, session: String) {
        // "": a computer from before places picked for itself.
        if (at == null || at.holder.isEmpty()) return
        model.prefs.newSessionHolder = at.holder
        model.prefs.setNewSessionHolder(agent, at.holder)
        // A new space's id is the session's to tell, once it is listed.
        at.space?.let { model.prefs.setNewSessionLast("$host|${at.holder}", session, it.takeIf { id -> id != NEW_SPACE }) }
    }

    suspend fun loadFolders() {
        loadFailed = null
        try {
            folders = model.folders()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            loadFailed = e.sayFor(context)
        }
    }

    // Everything here is the chosen computer's: another computer starts over. All four at once,
    // each part filled as its answer comes: the past conversations take the computer longest
    // (it reads their transcripts) and must not hold the rest up.
    LaunchedEffect(host) {
        model.newSessionHost = chosenHost
        folders = null
        folder = null
        spaces = emptyList()
        starts = null
        makes = null
        placed = false
        past = emptyList()
        picked = null
        done.clear()
        coroutineScope {
            launch { loadFolders() }
            launch { past = model.recent(); done += Loads.PAST }
            // The agents and their models as the computer has them now.
            launch { if (model.refreshCapabilities(chosenHost)) done += Loads.MODELS }
            launch {
                val p = model.places()
                spaces = p.spaces
                starts = p.starts
                makes = p.makes
                placed = true
                done += Loads.SPACES
            }
        }
    }
    // Retry: the folders again, and what came back empty with them (the same failed link); not
    // one still on its way, and nothing for a computer no longer chosen.
    LaunchedEffect(reload) {
        if (reload == 0) return@LaunchedEffect
        val h = chosenHost
        coroutineScope {
            launch { loadFolders() }
            if (Loads.MODELS !in done) launch { if (model.refreshCapabilities(h)) done += Loads.MODELS }
            if (spaces.isEmpty() && starts == null && Loads.SPACES in done) launch {
                val p = model.places()
                if (model.newSessionHost != h) return@launch
                spaces = p.spaces
                starts = p.starts
                makes = p.makes
                placed = true
            }
            if (past.isEmpty() && Loads.PAST in done) launch { model.recent().let { if (model.newSessionHost == h) past = it } }
        }
    }

    /** Picks a past conversation up where it was: in its own folder, in the place shown. */
    fun resume(p: PastSession) {
        if (resuming != null || starting || !placed) return
        resuming = p.id
        resumeFailed = null
        val at = place
        val (holder, name) = holderAsked to nameAsked
        scope.launch(Dispatchers.Main) {
            try {
                val id = model.newSession(p.agent, p.cwd, null, resume = p.id, space = at?.space, holder = holder, spaceName = name, host = chosenHost)
                remember(at, id)
                resuming = null
                onStart(id)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                resuming = null
                resumeFailed = p.id to e.sayFor(context)
            }
        }
    }

    fun start() {
        val f = shownFolder ?: return
        if (starting || resuming != null) return
        starting = true
        startFailed = null
        val at = place
        val (holder, name) = holderAsked to nameAsked
        val (agentAsked, modelAsked) = started to chosenModel
        scope.launch(Dispatchers.Main) {
            try {
                val id = model.newSession(agentAsked, f, null, space = at?.space, model = modelAsked.ifEmpty { null }, holder = holder, spaceName = name, host = chosenHost)
                remember(at, id)
                starting = false
                onStart(id)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                starting = false
                startFailed = e.sayFor(context)
            }
        }
    }

    // The pages over the form. The loads above stay composed under them, so they go on.
    when {
        browsing.isNotEmpty() -> {
            BackHandler { browsing.removeAt(browsing.lastIndex) }
            FolderBrowser(
                model,
                browsing.last(),
                back = { browsing.removeAt(browsing.lastIndex) },
                open = { browsing.add(it) },
                pick = { chosen ->
                    folders?.let { if (chosen !in it) folders = listOf(chosen) + it }
                    folder = chosen
                    browsing.clear()
                    picking = null
                },
            )
            return
        }
        picking == "folders" -> {
            BackHandler { picking = null }
            SubPage(stringResource(R.string.folder), back = { picking = null }) {
                Section {
                    FolderRows(folders, shownFolder, loadFailed, pick = {
                        folder = it
                        picking = null
                    }, other = { browsing.add("") }, retry = { reload++ })
                }
            }
            return
        }
        picking == "model" -> {
            BackHandler { picking = null }
            ModelList(modelsHere, chosenModel, back = { picking = null }) {
                model.prefs.setNewSessionModel(started, it)
                modelPick++
                picking = null
            }
            return
        }
        picking == "space" && place?.space != null -> {
            BackHandler { picking = null }
            SpaceList(spaces.of(place.holder), canMake(place.holder), place.space, back = { picking = null }) {
                pick(Place(place.holder, it))
                focusName = it == NEW_SPACE && starts != null
                picking = null
            }
            return
        }
    }

    val p = LocalPalette.current
    Column(Modifier.fillMaxSize().testTag("new-session-sheet")) {
        TopBar(stringResource(R.string.new_session), close, close = stringResource(R.string.cancel))
        Column(
            Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            if (extras.isNotEmpty()) {
                val names = (if (ticket != null) listOf("" to primaryName) else emptyList()) + extras.map { it.host to it.name.value }
                Section {
                    Picker(stringResource(R.string.computer), names.firstOrNull { it.first == host }?.second ?: "", names, Modifier.testTag("host")) { host = it }
                }
            }
            // Who, and under it where.
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Segments(pickable.map { it.id to Catalog.shared.word(it.name) }, agent, "agent", Modifier.testTag("agent")) {
                    savedAgent = it
                    model.prefs.newSessionAgent = it
                }
                if (place != null && places.size > 1) {
                    val names = places.map { it to placeName(it) }
                    Segments(names, place.holder, "holder") { if (it != place.holder) pick(Place(it)) }
                }
            }
            Section {
                place?.space?.let { space ->
                    SettingRow(
                        stringResource(R.string.workspace),
                        Modifier.testTag("space"),
                        value = if (space == NEW_SPACE) stringResource(R.string.space_new) else spaces.firstOrNull { it.id == space }?.name ?: space,
                        onClick = { picking = "space" },
                    )
                    Divider()
                    // A computer from before names calls it after its folder.
                    if (space == NEW_SPACE && starts != null) {
                        val focus = remember { FocusRequester() }
                        val field = remember { BringIntoViewRequester() }
                        NameRow(spaceName, shownFolder?.let { Format.folder(it) } ?: "", Modifier.focusRequester(focus).bringIntoViewRequester(field)) {
                            spaceNames[draftHost] = it
                        }
                        // Returning from Folder or Model keeps the draft without reopening the keyboard.
                        LaunchedEffect(Unit) {
                            if (focusName) {
                                focusName = false
                                focus.requestFocus()
                                field.bringIntoView()
                            }
                        }
                        Divider()
                    }
                }
                when {
                    // With no folder yet (a computer that has worked in none), the way to Other….
                    shownFolder != null || folders != null -> Row(
                        Modifier.fillMaxWidth().clickable { picking = "folders" }.heightIn(min = 52.dp).padding(horizontal = 16.dp).testTag("folder"),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(stringResource(R.string.folder))
                        Text(shownFolder?.let { shortPath(it) } ?: "", Modifier.weight(1f).padding(start = 12.dp), color = p.secondary, textAlign = TextAlign.End, maxLines = 1, overflow = TextOverflow.StartEllipsis)
                    }
                    loadFailed != null -> Column(Modifier.padding(horizontal = 16.dp, vertical = 10.dp)) {
                        Text(loadFailed!!, color = p.secondary, style = MaterialTheme.typography.bodySmall)
                        TextButton({ reload++ }, Modifier.heightIn(min = 44.dp)) { Text(stringResource(R.string.ns_retry)) }
                    }
                    else -> Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(stringResource(R.string.folder), Modifier.weight(1f))
                        CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                    }
                }
                if (modelsHere.isNotEmpty()) {
                    Divider()
                    SettingRow(
                        stringResource(R.string.ns_model),
                        Modifier.testTag("model"),
                        value = modelsHere.firstOrNull { it.id == chosenModel }?.name ?: stringResource(R.string.model_default),
                        onClick = { picking = "model" },
                    )
                }
            }
            val continuable = past.filter { it.agent == started }.take(15)
            if (continuable.isNotEmpty()) {
                Section(stringResource(R.string.continue_past)) {
                    continuable.forEachIndexed { i, s ->
                        if (i > 0) Divider()
                        PastRow(s, resuming == s.id, resumeFailed?.takeIf { it.first == s.id }?.second, enabled = resuming == null && !starting) { resume(s) }
                    }
                }
            }
        }
        // Start, under the form: what went wrong last, then the button.
        Column(
            Modifier.fillMaxWidth().imePadding().navigationBarsPadding().padding(horizontal = 16.dp, vertical = 10.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            startFailed?.let { Text(it, Modifier.testTag("start-error"), color = p.danger, style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center) }
            // Not while a past conversation is being picked up: that would make two sessions.
            Button(::start, Modifier.fillMaxWidth().heightIn(min = 52.dp).testTag("start"), enabled = shownFolder != null && placed && agent.isNotEmpty() && !starting && resuming == null) {
                if (starting) {
                    CircularProgressIndicator(Modifier.size(18.dp), color = Color.White, strokeWidth = 2.dp)
                } else {
                    Text(stringResource(if (startFailed != null) R.string.ns_retry else R.string.start_agent), style = MaterialTheme.typography.titleMedium)
                }
            }
        }
    }
}

/**
 * One of a few, as a segmented control: they share the width while they fit, and more than fit
 * scroll sideways, each as wide as the widest, so the type keeps its size. Each is "<tag>-<id>"
 * to the tests.
 */
@Composable
private fun Segments(items: List<Pair<String, String>>, selection: String, tag: String, modifier: Modifier = Modifier, pick: (String) -> Unit) {
    val p = LocalPalette.current
    val scroll = rememberScrollState()
    val chosen = remember { BringIntoViewRequester() }
    // The chosen one is on screen when the row scrolls.
    LaunchedEffect(selection, items.size) { runCatching { chosen.bringIntoView() } }
    BoxWithConstraints(modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(p.sunken)) {
        Row(Modifier.horizontalScroll(scroll).widthIn(min = maxWidth).width(IntrinsicSize.Max).padding(3.dp)) {
            for ((id, name) in items) {
                val on = id == selection
                Box(
                    Modifier.weight(1f).then(if (on) Modifier.bringIntoViewRequester(chosen) else Modifier)
                        .clip(RoundedCornerShape(9.dp)).background(if (on) p.surface else Color.Transparent)
                        .semantics { selected = on }.clickable { pick(id) }.heightIn(min = 38.dp).padding(horizontal = 16.dp).testTag("$tag-$id"),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(name, maxLines = 1, softWrap = false, fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal, style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
    }
}

/** The name of a new space, typed on its row; `hint`: what it is called when left empty. */
@Composable
private fun NameRow(name: String, hint: String, modifier: Modifier, change: (String) -> Unit) {
    val p = LocalPalette.current
    Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(stringResource(R.string.name))
        val end = TextStyle(textAlign = TextAlign.End)
        TextField(
            name,
            change,
            modifier.weight(1f).testTag("space-name"),
            textStyle = MaterialTheme.typography.bodyLarge.merge(end),
            placeholder = { Text(hint, Modifier.fillMaxWidth(), color = p.secondary, textAlign = TextAlign.End, maxLines = 1, overflow = TextOverflow.Ellipsis) },
            singleLine = true,
            colors = TextFieldDefaults.colors(
                focusedContainerColor = Color.Transparent, unfocusedContainerColor = Color.Transparent,
                focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent,
            ),
        )
    }
}

private enum class Loads { MODELS, SPACES, PAST }

/** The folder page's rows: a few recent folders, the chosen one always among them, and "Other…" for the browser. */
@Composable
private fun ColumnScope.FolderRows(folders: List<String>?, folder: String?, failed: String?, pick: (String) -> Unit, other: () -> Unit, retry: () -> Unit) {
    val p = LocalPalette.current
    when {
        folders != null -> {
            val shown = folders.take(6).let { if (folder != null && folder !in it) listOf(folder) + it else it }
            for (path in shown) {
                Row(
                    Modifier.fillMaxWidth().semantics { selected = folder == path }.clickable { pick(path) }.heightIn(min = 60.dp)
                        .padding(horizontal = 16.dp, vertical = 6.dp).testTag("folder-row"),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(Format.folder(path), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Medium)
                        Text(shortPath(path), color = p.secondary, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.StartEllipsis)
                    }
                    if (folder == path) Icon(Icons.Filled.Check, null, tint = p.accent)
                }
                Divider()
            }
            SettingRow(stringResource(R.string.other_folder), Modifier.testTag("other-folder"), color = p.accent, onClick = other)
        }
        failed != null -> {
            Column(Modifier.padding(horizontal = 16.dp, vertical = 10.dp)) {
                Text(failed, color = p.secondary, style = MaterialTheme.typography.bodySmall)
                TextButton(retry, Modifier.heightIn(min = 44.dp)) { Text(stringResource(R.string.ns_retry)) }
            }
        }
        else -> Loading()
    }
}

/** A path with the home folder as "~" (Format.shortPath on iOS). */
fun shortPath(path: String): String = Regex("^/(Users|home)/[^/]+").replace(path, "~")

@Composable
private fun Loading() {
    Box(Modifier.fillMaxWidth().heightIn(min = 52.dp), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp)
    }
}

@Composable
private fun PastRow(s: PastSession, resuming: Boolean, failed: String?, enabled: Boolean, tap: () -> Unit) {
    val p = LocalPalette.current
    Row(
        Modifier.fillMaxWidth().clickable(enabled = enabled, onClick = tap).heightIn(min = 52.dp).padding(horizontal = 16.dp, vertical = 8.dp).testTag("past-session"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(s.title, fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text("${Format.folder(s.cwd)} · ${Format.agent(s.agent)}", color = p.secondary, style = MaterialTheme.typography.bodySmall)
            failed?.let { Text(it, color = p.danger, style = MaterialTheme.typography.bodySmall) }
        }
        when {
            resuming -> CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
            failed != null -> Row(Modifier.testTag("resume-failed"), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.Refresh, null, Modifier.size(16.dp), tint = p.danger)
                Text(stringResource(R.string.ns_retry), color = p.danger, style = MaterialTheme.typography.labelLarge)
            }
            else -> Text(age(s.lastMs), color = p.secondary, style = MaterialTheme.typography.bodySmall)
        }
    }
}

/** "now", "5 min", "2 hr", "3 days", then the date: how long ago, without "ago" (as the list says it). */
@Composable
private fun age(ms: Long): String {
    val locale = LocalConfiguration.current.locales[0]
    val secs = (System.currentTimeMillis() - ms).coerceAtLeast(0) / 1000
    if (secs < 60) return stringResource(R.string.now)
    val f = MeasureFormat.getInstance(locale, MeasureFormat.FormatWidth.SHORT)
    return when {
        secs < 3600 -> f.format(Measure(secs / 60, MeasureUnit.MINUTE))
        secs < 86_400 -> f.format(Measure(secs / 3600, MeasureUnit.HOUR))
        secs < 7 * 86_400 -> f.format(Measure(secs / 86_400, MeasureUnit.DAY))
        else -> DateFormat.getInstanceForSkeleton("dMMM", locale).format(Date(ms))
    }
}

/** A row whose value is picked from a menu. */
@Composable
private fun Picker(title: String, value: String, choices: List<Pair<String, String>>, modifier: Modifier = Modifier, pick: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        SettingRow(title, modifier, value = value, onClick = { open = true })
        DropdownMenu(open, { open = false }) {
            for ((id, name) in choices) {
                DropdownMenuItem({ Text(name) }, {
                    open = false
                    pick(id)
                }, Modifier.testTag("host-choice"))
            }
        }
    }
}

/** A page over New Session: its bar, and the rows. */
@Composable
private fun SubPage(title: String, back: () -> Unit, action: (@Composable () -> Unit)? = null, content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxSize()) {
        Box {
            TopBar(title, back)
            action?.let { Box(Modifier.align(Alignment.BottomEnd).padding(end = 4.dp, bottom = 4.dp)) { it() } }
        }
        Column(
            Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
            content = content,
        )
    }
}

/** A row that is picked, with a tick when it is the one. */
@Composable
private fun PickRow(name: String, picked: Boolean, tag: String, color: Color = Color.Unspecified, tap: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().semantics { selected = picked }.clickable(onClick = tap).heightIn(min = 48.dp).padding(horizontal = 16.dp).testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(name, Modifier.weight(1f), color = color)
        if (picked) Icon(Icons.Filled.Check, null, tint = LocalPalette.current.accent)
    }
}

/** The agent's models (ios/App/ModelList.swift); a long list (Oh My Pi's catalog) can be searched. "Default": the agent's own choice. */
@Composable
private fun ModelList(models: List<AgentModel>, selection: String, back: () -> Unit, pick: (String) -> Unit) {
    var query by remember { mutableStateOf("") }
    val q = query.trim().lowercase()
    val shown = if (q.isEmpty()) models else models.filter { it.name.lowercase().contains(q) || it.id.lowercase().contains(q) }
    SubPage(stringResource(R.string.ns_model), back) {
        if (models.size > 12) SearchField(query, stringResource(R.string.ns_search)) { query = it }
        Section {
            if (q.isEmpty()) PickRow(stringResource(R.string.model_default), selection == "", "model-row") { pick("") }
            shown.forEachIndexed { i, m ->
                if (i > 0 || q.isEmpty()) Divider()
                PickRow(m.name, selection == m.id, "model-row") { pick(m.id) }
            }
        }
    }
}

/** The holder's name on the switch: the Codex app by its agent's, a computer that picks for itself "Automatic". */
@Composable
private fun placeName(holder: String): String = when (holder) {
    "" -> stringResource(R.string.automatic)
    CODEX_APP -> Catalog.shared.word("agent.codex-app")
    else -> Holders.name(holder)
}

/** The holder's spaces as its sidebar has them, then a new one where it can be made. */
@Composable
private fun SpaceList(spaces: List<Space>, makes: Boolean, selection: String, back: () -> Unit, pick: (String) -> Unit) {
    SubPage(stringResource(R.string.workspace), back) {
        Section {
            spaces.forEachIndexed { i, s ->
                if (i > 0) Divider()
                PickRow(s.name, selection == s.id, "place-row") { pick(s.id) }
            }
            if (makes) {
                if (spaces.isNotEmpty()) Divider()
                PickRow(stringResource(R.string.new_workspace), selection == NEW_SPACE, "place-row", color = LocalPalette.current.accent) { pick(NEW_SPACE) }
            }
        }
    }
}

@Composable
private fun SearchField(query: String, hint: String, change: (String) -> Unit) {
    OutlinedTextField(
        query,
        change,
        Modifier.fillMaxWidth().testTag("folder-filter"),
        placeholder = { Text(hint) },
        leadingIcon = { Icon(Icons.Filled.Search, null) },
        trailingIcon = if (query.isEmpty()) null else ({ IconButton({ change("") }) { Icon(Icons.Filled.Clear, stringResource(R.string.clear)) } }),
        singleLine = true,
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
    )
}

/** The computer's folders, one level at a time; Choose takes the one shown. `path` "": home. */
@Composable
private fun FolderBrowser(model: AppModel, path: String, back: () -> Unit, open: (String) -> Unit, pick: (String) -> Unit) {
    var dir by remember(path) { mutableStateOf<Dir?>(null) }
    var failed by remember(path) { mutableStateOf(false) }
    var attempt by remember(path) { mutableIntStateOf(0) }
    // A home folder holds hundreds: type a few letters instead of scrolling for one.
    var query by remember(path) { mutableStateOf("") }
    LaunchedEffect(path, attempt) {
        failed = false
        try {
            dir = model.dir(path)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            failed = true
        }
    }
    val d = dir
    SubPage(d?.let { Format.folder(it.path) } ?: "", back, action = {
        TextButton({ d?.let { pick(it.path) } }, Modifier.testTag("choose-folder"), enabled = d != null) { Text(stringResource(R.string.choose)) }
    }) {
        when {
            d != null -> {
                val q = query.trim()
                val children = if (q.isEmpty()) d.children else d.children.filter { it.contains(q, ignoreCase = true) }
                if (d.children.size > 15) SearchField(query, stringResource(R.string.find_folder)) { query = it }
                Section {
                    if (children.isEmpty()) {
                        Text(stringResource(R.string.no_folders), Modifier.padding(16.dp), color = LocalPalette.current.secondary)
                    }
                    children.forEachIndexed { i, name ->
                        if (i > 0) Divider()
                        Row(
                            Modifier.fillMaxWidth().clickable { open(if (d.path == "/") "/$name" else "${d.path}/$name") }
                                .heightIn(min = 48.dp).padding(horizontal = 16.dp).testTag("browse-row"),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(name, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Spacer(Modifier.width(8.dp))
                            Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = LocalPalette.current.secondary)
                        }
                    }
                }
            }
            failed -> TextButton({ attempt++ }) { Text(stringResource(R.string.ns_retry)) }
            else -> Loading()
        }
    }
}
