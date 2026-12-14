package com.relsett.mau.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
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
    /** The group's name. */
    val name: String? = null,
    /** The computer it is on (`HostID`; null: the primary). */
    val host: String? = null,
    /** The holder to open it in (`SessionInfo.backend`): the list's tab or the group's. */
    val holder: String? = null,
)

private const val CODEX_APP = "codex-app"
private const val NEW_SPACE = "new"

/** A holder and its space; space null: the folder's own, else the holder's first choice. */
private data class Place(val holder: String, val space: String? = null)

/** A computer from before holders on spaces has only Herdr TUI's. */
private fun List<Space>.of(holder: String) = filter { (it.holder ?: "herdr") == holder || (holder == "" && it.holder == null) }

/**
 * New Session (ios/App/NewSessionView.swift): the computer, the agent, a folder (recent ones, or
 * any through the browser), the model, where it runs (a holder and its space), a first message; or a past conversation
 * to continue. Folders, models, spaces and past conversations load side by side, each section
 * filling as its answer comes; the pages over it (folders, models, spaces) do not stop them.
 * `onStart` gets the new session's id.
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
    var folder by remember { mutableStateOf<String?>(null) }
    var spaces by remember { mutableStateOf<List<Space>>(emptyList()) }
    /** The holders a session can start in now; null from a computer before them, which picks. */
    var starts by remember { mutableStateOf<List<String>?>(null) }
    /** Picked on Where; null: the preset's, else the one last started in. */
    var picked by remember { mutableStateOf<Place?>(null) }
    var modelPick by remember { mutableIntStateOf(0) }
    var past by remember { mutableStateOf<List<PastSession>>(emptyList()) }
    var prompt by remember { mutableStateOf("") }
    var starting by remember { mutableStateOf(false) }
    var startFailed by remember { mutableStateOf<String?>(null) }
    var resuming by remember { mutableStateOf<String?>(null) }
    var resumeFailed by remember { mutableStateOf<Pair<String, String>?>(null) }
    /** The pages over the form: the folder browser's way down, or the model or space list. */
    val browsing = remember { mutableStateListOf<String>() }
    var picking by remember { mutableStateOf<String?>(null) }
    var reload by remember { mutableIntStateOf(0) }
    /** The loads besides the folders' that have answered (empty when the link failed): Retry asks those again. */
    val done = remember { mutableSetOf<Loads>() }

    val chosenHost = host.ifEmpty { null }
    /** The agents the chosen computer starts, in its order. */
    val agents = Catalog.shared.starting(chosenHost)
    /** The agents to pick from: the Codex app is a place for Codex, picked on Where. */
    val pickable = agents.filter { it.id != CODEX_APP }
    // Codex picked in the Codex app before it was a place is Codex.
    val want = if (savedAgent == CODEX_APP) "codex" else savedAgent
    val agent = if (pickable.any { it.id == want }) want else pickable.firstOrNull()?.id ?: want
    /** The holders this agent can start in, in the list's order. "": a computer from before them, which picks for itself. */
    val places = run {
        val order = Catalog.shared.holderOrder
        val list = (starts ?: listOf(if (spaces.isEmpty()) "" else "herdr")).withIndex()
            .sortedBy { (i, h) -> order.indexOf(h).takeIf { it >= 0 } ?: (order.size + i) }.map { it.value }
        // Last: Codex starts in a terminal unless the Codex app is picked.
        if (agent == "codex" && agents.any { it.id == CODEX_APP }) list + CODEX_APP else list
    }
    // Where it starts: picked on Where, else the preset's holder (its tab or group), else the one
    // last started in, else the first.
    val place = picked?.takeIf { it.holder in places } ?: run {
        val mine = chosenHost == preset.host
        // Codex picked in the Codex app before it was a place starts there still.
        val last = model.prefs.newSessionHolder.ifEmpty { if (savedAgent == CODEX_APP) CODEX_APP else "" }
        val holder = listOfNotNull(if (mine) preset.holder else null, last).firstOrNull { it in places } ?: places.firstOrNull()
        holder?.let { h -> Place(h, if (mine) preset.space?.takeIf { id -> spaces.of(h).any { it.id == id } } else null) }
    }
    val sessions by model.sessions.collectAsState()
    /** The space the computer is asked for: the one picked, else the one the folder's sessions are in; null lets the computer find the folder's own (it sees all of them), else make one. */
    fun askedFor(p: Place): String? {
        p.space?.let { return it }
        val here = spaces.of(p.holder)
        return sessions.firstOrNull { s -> s.cwd == folder && HostID.host(s.id) == chosenHost && here.any { it.id == s.space } }?.space
    }
    /** The space shown: the one asked for, else a new workspace in Herdr TUI and the first space in Herdr GUI, as the computer does. */
    fun spaceFor(p: Place): String? {
        val here = spaces.of(p.holder)
        if (here.isEmpty()) return null
        return askedFor(p) ?: if (p.holder == "herdr-gui") here.first().id else NEW_SPACE
    }
    /** The agent the computer is asked for: Codex in the Codex app is its own. */
    val started = if (place?.holder == CODEX_APP) CODEX_APP else agent
    val modelsHere = agents.firstOrNull { it.id == started }?.models.orEmpty()
    // The chosen agent's model; one it no longer offers counts as the default.
    val chosenModel = remember(started, modelsHere, modelPick) { model.prefs.newSessionModel(started).takeIf { m -> modelsHere.any { it.id == m } } ?: "" }
    // The Codex app is asked for as an agent, as computers before places know it.
    val holderAsked = if (starts == null || place?.holder == CODEX_APP) null else place?.holder

    suspend fun loadFolders() {
        loadFailed = null
        // The preset's folder is on the preset's computer only.
        val presetFolder = if (chosenHost == preset.host) preset.folder else null
        try {
            var list = model.folders()
            if (presetFolder != null && presetFolder !in list) list = listOf(presetFolder) + list
            folders = list
            if (folder == null) folder = presetFolder ?: list.firstOrNull()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            loadFailed = e.sayFor(context)
        }
    }

    // Everything here is the chosen computer's: another computer starts over. All four at once,
    // each section filled as its answer comes: the past conversations take the computer longest
    // (it reads their transcripts) and must not hold the rest up.
    LaunchedEffect(host) {
        model.newSessionHost = chosenHost
        folders = null
        folder = null
        spaces = emptyList()
        starts = null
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
            }
            if (past.isEmpty() && Loads.PAST in done) launch { model.recent().let { if (model.newSessionHost == h) past = it } }
        }
    }

    fun resume(p: PastSession) {
        if (resuming != null || starting) return
        resuming = p.id
        resumeFailed = null
        scope.launch(Dispatchers.Main) {
            try {
                // In the place picked, its own folder's space there.
                val id = model.newSession(p.agent, p.cwd, null, resume = p.id, holder = holderAsked, host = chosenHost)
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
        val f = folder ?: return
        if (starting || resuming != null) return
        starting = true
        startFailed = null
        val text = prompt.trim()
        scope.launch(Dispatchers.Main) {
            try {
                val at = place
                val id = model.newSession(started, f, text.ifEmpty { null }, space = at?.let { askedFor(it) }, model = chosenModel.ifEmpty { null }, holder = holderAsked, host = chosenHost)
                if (at != null) model.prefs.newSessionHolder = at.holder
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
                pick = { picked ->
                    folders?.let { if (picked !in it) folders = listOf(picked) + it }
                    folder = picked
                    browsing.clear()
                },
            )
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
        picking == "space" && place != null -> {
            BackHandler { picking = null }
            PlaceList(places, spaces, Place(place.holder, spaceFor(place)), { placeName(it) }, back = { picking = null }) {
                picked = it
                picking = null
            }
            return
        }
    }

    val p = LocalPalette.current
    Column(Modifier.fillMaxSize().testTag("new-session-sheet")) {
        TopBar(stringResource(R.string.new_session), close, close = stringResource(R.string.cancel))
        preset.name?.let {
            Text(it, Modifier.fillMaxWidth().padding(bottom = 4.dp), color = p.secondary, style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center)
        }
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
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().testTag("agent")) {
                pickable.forEachIndexed { i, a ->
                    val id = a.id
                    SegmentedButton(
                        selected = agent == id,
                        onClick = {
                            savedAgent = id
                            model.prefs.newSessionAgent = id
                        },
                        shape = SegmentedButtonDefaults.itemShape(i, pickable.size),
                        modifier = Modifier.testTag("agent-$id"),
                        colors = raisedSegment(),
                        icon = {},
                    ) { Text(Catalog.shared.word(a.name), maxLines = 1) }
                }
            }
            Section(stringResource(R.string.folder)) { FolderRows(folders, folder, loadFailed, pick = { folder = it }, other = { browsing.add("") }, retry = { reload++ }) }
            if (modelsHere.isNotEmpty()) {
                Section {
                    SettingRow(
                        stringResource(R.string.ns_model),
                        Modifier.testTag("model"),
                        value = modelsHere.firstOrNull { it.id == chosenModel }?.name ?: stringResource(R.string.model_default),
                        onClick = { picking = "model" },
                    )
                }
            }
            if (place != null && (places.size > 1 || spaces.of(place.holder).isNotEmpty())) {
                Section {
                    // "Herdr GUI · mau"; with one holder, the space alone.
                    val newSpace = stringResource(R.string.new_workspace)
                    val space = spaceFor(place)?.let { id -> if (id == NEW_SPACE) newSpace else spaces.firstOrNull { it.id == id }?.name ?: id }
                    val shown = if (places.size == 1 && space != null) space else listOfNotNull(placeName(place.holder), space).joinToString(" · ")
                    SettingRow(stringResource(R.string.where), Modifier.testTag("space"), value = shown, onClick = { picking = "space" })
                }
            }
            Section {
                TextField(
                    prompt,
                    { prompt = it },
                    Modifier.fillMaxWidth().testTag("prompt"),
                    placeholder = { Text(stringResource(R.string.first_message)) },
                    minLines = 2,
                    maxLines = 6,
                    colors = TextFieldDefaults.colors(
                        focusedContainerColor = Color.Transparent, unfocusedContainerColor = Color.Transparent,
                        focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent,
                    ),
                )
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
            Button(::start, Modifier.fillMaxWidth().heightIn(min = 52.dp).testTag("start"), enabled = folder != null && agent.isNotEmpty() && !starting && resuming == null) {
                if (starting) {
                    CircularProgressIndicator(Modifier.size(18.dp), color = Color.White, strokeWidth = 2.dp)
                } else {
                    Text(stringResource(if (startFailed != null) R.string.ns_retry else R.string.start_agent), style = MaterialTheme.typography.titleMedium)
                }
            }
        }
    }
}

private enum class Loads { MODELS, SPACES, PAST }

/** A few recent folders, the chosen one always among them, and "Other…" for the browser. */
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
private fun PickRow(name: String, picked: Boolean, tag: String, tap: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().semantics { selected = picked }.clickable(onClick = tap).heightIn(min = 48.dp).padding(horizontal = 16.dp).testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(name, Modifier.weight(1f))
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

/** The holder's name on Where: the Codex app by its agent's, a computer that picks for itself "Automatic". */
@Composable
private fun placeName(holder: String): String = when (holder) {
    "" -> stringResource(R.string.automatic)
    CODEX_APP -> Catalog.shared.word("agent.codex-app")
    else -> Holders.name(holder)
}

/** Where a new session opens: each holder's spaces under its name (Herdr TUI's after New workspace), then the holders without spaces. */
@Composable
private fun PlaceList(places: List<String>, spaces: List<Space>, selection: Place, name: @Composable (String) -> String, back: () -> Unit, pick: (Place) -> Unit) {
    SubPage(stringResource(R.string.where), back) {
        for (holder in places.filter { spaces.of(it).isNotEmpty() }) {
            Section(if (places.size > 1) name(holder) else null) {
                val rows = (if (holder == "herdr-gui") emptyList() else listOf(Place(holder, NEW_SPACE) to stringResource(R.string.new_workspace))) +
                    spaces.of(holder).map { Place(holder, it.id) to it.name }
                rows.forEachIndexed { i, (p, label) ->
                    if (i > 0) Divider()
                    PickRow(label, selection == p, "place-row") { pick(p) }
                }
            }
        }
        val bare = places.filter { spaces.of(it).isEmpty() }
        if (bare.isNotEmpty()) {
            Section {
                bare.forEachIndexed { i, holder ->
                    if (i > 0) Divider()
                    PickRow(name(holder), selection == Place(holder), "place-row") { pick(Place(holder)) }
                }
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
