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
)

/**
 * New Session (ios/App/NewSessionView.swift): the computer, the agent, a folder (recent ones, or
 * any through the browser), the model, the Herdr space, a first message; or a past conversation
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
    /** null: where the folder already runs; "new": a new space; else a space's id. */
    var space by remember { mutableStateOf<String?>(null) }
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
    val agent = if (agents.any { it.id == savedAgent }) savedAgent else agents.firstOrNull()?.id ?: savedAgent
    val modelsHere = agents.firstOrNull { it.id == agent }?.models.orEmpty()
    // The chosen agent's model; one it no longer offers counts as the default.
    val chosenModel = remember(agent, modelsHere, modelPick) { model.prefs.newSessionModel(agent).takeIf { m -> modelsHere.any { it.id == m } } ?: "" }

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
        past = emptyList()
        space = null
        done.clear()
        coroutineScope {
            launch { loadFolders() }
            launch { past = model.recent(); done += Loads.PAST }
            // The agents and their models as the computer has them now.
            launch { if (model.refreshCapabilities(chosenHost)) done += Loads.MODELS }
            launch {
                val s = model.spaces()
                if (chosenHost == preset.host) space = preset.space
                spaces = s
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
            if (spaces.isEmpty() && Loads.SPACES in done) launch {
                val s = model.spaces()
                if (model.newSessionHost != h) return@launch
                if (h == preset.host && space == null) space = preset.space
                spaces = s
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
                val id = model.newSession(p.agent, p.cwd, null, resume = p.id, host = chosenHost)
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
                val id = model.newSession(agent, f, text.ifEmpty { null }, space = space, model = chosenModel.ifEmpty { null }, host = chosenHost)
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
                model.prefs.setNewSessionModel(agent, it)
                modelPick++
                picking = null
            }
            return
        }
        picking == "space" -> {
            BackHandler { picking = null }
            SpaceList(spaces, space, back = { picking = null }) {
                space = it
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
                agents.forEachIndexed { i, a ->
                    val id = a.id
                    SegmentedButton(
                        selected = agent == id,
                        onClick = {
                            savedAgent = id
                            model.prefs.newSessionAgent = id
                        },
                        shape = SegmentedButtonDefaults.itemShape(i, agents.size),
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
            if (spaces.isNotEmpty()) {
                Section {
                    val shown = when (space) {
                        null -> stringResource(R.string.automatic)
                        "new" -> stringResource(R.string.new_workspace)
                        else -> spaces.firstOrNull { it.id == space }?.name ?: stringResource(R.string.automatic)
                    }
                    SettingRow(stringResource(R.string.workspace), Modifier.testTag("space"), value = shown, onClick = { picking = "space" })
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
            val continuable = past.filter { it.agent == agent }.take(15)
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

/** Where the session opens: where its folder already runs, a new space, or one of Herdr's. */
@Composable
private fun SpaceList(spaces: List<Space>, selection: String?, back: () -> Unit, pick: (String?) -> Unit) {
    SubPage(stringResource(R.string.workspace), back) {
        Section {
            PickRow(stringResource(R.string.automatic), selection == null, "space-row") { pick(null) }
            Divider()
            PickRow(stringResource(R.string.new_workspace), selection == "new", "space-row") { pick("new") }
            for (s in spaces) {
                Divider()
                PickRow(s.name, selection == s.id, "space-row") { pick(s.id) }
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
