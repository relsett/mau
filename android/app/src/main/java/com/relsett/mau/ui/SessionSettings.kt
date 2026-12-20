package com.relsett.mau.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.relsett.mau.AppModel
import com.relsett.mau.Catalog
import com.relsett.mau.HostID
import com.relsett.mau.Format
import com.relsett.mau.R
import com.relsett.mau.SessionModels
import com.relsett.mau.SessionStore
import com.relsett.mau.core.AgentModel
import com.relsett.mau.core.Named
import com.relsett.mau.core.Status
import com.relsett.mau.sayFor
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The session's settings (ios/App/SessionSettings.swift): its whole title, the context, the agent's
 * mode, the model and the effort, as far as its computer says the agent has them (`AgentSpec`).
 * One way to choose each, and the sheet stays open while you change things.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SessionSettings(model: AppModel, title: String, store: SessionStore, agent: String, dismiss: () -> Unit) {
    val p = LocalPalette.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var switching by remember { mutableStateOf<String?>(null) }
    var failed by remember { mutableStateOf<String?>(null) }
    var renaming by remember { mutableStateOf<String?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    /** A model asked for and not yet reported back by the agent. */
    var askedModel by remember { mutableStateOf<String?>(null) }
    var picking by remember { mutableStateOf(false) }
    val meta = store.meta
    val host = HostID.host(store.id)
    val spec = Catalog.shared.agent(agent, host)
    /** The models it can switch to mid-session. */
    val offered = if (spec?.switchModel != null) spec.models.filter { SessionModels.plain(it.id) } else emptyList()
    val segmented = SessionModels.segmented(offered)
    val efforts = if (spec?.effortCommand != null) spec.efforts else emptyList()
    /** The model and effort wait for the end of the turn. */
    val waits = spec?.idleOnly == true && store.status == Status.WORKING
    val running = SessionModels.running(meta?.model, offered)
    // The models of the session's computer as they are now (Oh My Pi's change).
    LaunchedEffect(store.id) { model.refreshCapabilities(host) }
    // The agent reports the model asked for (Claude Code at once, the others with their next reply): until then the sheet shows that one.
    LaunchedEffect(running) { if (askedModel != null && askedModel == running) askedModel = null }
    fun switchModel(id: String) {
        val command = spec?.switchModel ?: return
        if (id.isEmpty() || id == (askedModel ?: running)) return
        askedModel = id
        model.send(SessionModels.fill(command, id), store)
        // One that changes it at once and has not after a while did not take it.
        if (spec.idleOnly) return
        scope.launch {
            delay(8_000)
            if (askedModel == id) askedModel = null
        }
    }
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(dismiss, sheetState = sheet, containerColor = p.page, modifier = Modifier.testTag("session-settings-sheet")) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).navigationBarsPadding(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Box(Modifier.fillMaxWidth()) {
                Text(
                    meta?.model ?: Format.agent(agent),
                    Modifier.align(Alignment.Center).padding(horizontal = 72.dp),
                    style = ChatFont.heading,
                    color = p.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                TextButton(dismiss, Modifier.align(Alignment.CenterEnd).testTag("settings-done")) { Text(stringResource(R.string.done), fontWeight = FontWeight.SemiBold) }
            }
            Group {
                Text(title, Modifier.padding(16.dp).testTag("full-title"), style = ChatFont.heading, color = p.text)
                TextButton(
                    { renaming = title },
                    Modifier.padding(start = 4.dp).testTag("rename"),
                    enabled = !store.id.contains("#") && model.reaches(store.id),
                ) { Text(stringResource(R.string.rename)) }
            }
            meta?.contextPct?.let { c ->
                Group {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row {
                            Text(stringResource(R.string.context), Modifier.weight(1f), style = ChatFont.text, color = p.text)
                            Text("${Math.round(c)}%", style = ChatFont.text, color = contextColor(c, p))
                        }
                        LinearProgressIndicator({ (c / 100).toFloat().coerceIn(0f, 1f) }, Modifier.fillMaxWidth(), color = contextColor(c, p), trackColor = p.sunken, drawStopIndicator = {})
                    }
                    spec?.compact?.let { compact ->
                        TextButton({ model.send(compact, store) }, Modifier.padding(start = 4.dp).testTag("compact")) { Text(stringResource(R.string.compact)) }
                    }
                }
            }
            val modes = spec?.modes.orEmpty()
            if (modes.isNotEmpty()) {
                Header(stringResource(R.string.mode), busy = switching != null)
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().testTag("mode")) {
                    modes.forEachIndexed { i, m ->
                        SegmentedButton(
                            selected = (meta?.mode ?: modes[0].id) == m.id,
                            onClick = {
                                if (switching != null) return@SegmentedButton
                                switching = m.id
                                failed = null
                                scope.launch {
                                    try {
                                        model.setMode(m.id, store)
                                    } catch (e: Exception) {
                                        failed = e.sayFor(context)
                                    }
                                    switching = null
                                }
                            },
                            shape = SegmentedButtonDefaults.itemShape(i, modes.size),
                            modifier = Modifier.testTag("mode-${m.id}"),
                            icon = {},
                            colors = segmentColors(),
                        ) { Fitting(Catalog.shared.word(m.name)) }
                    }
                }
                failed?.let { Text(it, style = ChatFont.note, color = p.danger) }
            }
            if (segmented) {
                Header(stringResource(R.string.model), busy = askedModel != null)
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().testTag("model")) {
                    offered.forEachIndexed { i, m ->
                        SegmentedButton(
                            selected = (askedModel ?: running) == m.id,
                            onClick = { switchModel(m.id) },
                            enabled = !waits,
                            shape = SegmentedButtonDefaults.itemShape(i, offered.size),
                            modifier = Modifier.testTag("model-${m.id}"),
                            icon = {},
                            colors = segmentColors(),
                        ) { Fitting(m.name) }
                    }
                }
            }
            val list = offered.isNotEmpty() && !segmented
            if (list || efforts.isNotEmpty()) {
                Group {
                    if (list) {
                        Row(
                            Modifier.fillMaxWidth().clickable(enabled = !waits) { picking = true }.heightIn(min = 48.dp).padding(horizontal = 16.dp).testTag("model"),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Text(stringResource(R.string.model), style = ChatFont.text, color = if (waits) p.secondary else p.text, maxLines = 1)
                            Text(
                                offered.firstOrNull { it.id == (askedModel ?: running) }?.name ?: meta?.model ?: "",
                                Modifier.weight(1f),
                                style = ChatFont.text,
                                color = p.secondary,
                                textAlign = TextAlign.End,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(18.dp), tint = p.secondary)
                        }
                    }
                    if (efforts.isNotEmpty()) {
                        Effort(efforts, enabled = !waits) { e -> spec?.effortCommand?.let { model.send(SessionModels.fill(it, e), store) } }
                    }
                }
                if (waits) Text(stringResource(R.string.model_when_done), Modifier.padding(horizontal = 16.dp), style = ChatFont.note, color = p.secondary)
            }
            Spacer(Modifier.height(16.dp))
        }
    }
    if (picking) {
        SessionModelList(offered, selection = askedModel ?: running ?: "", dismiss = { picking = false }) { id ->
            picking = false
            switchModel(id)
        }
    }
    renaming?.let { start ->
        var name by remember { mutableStateOf(start) }
        AlertDialog(
            onDismissRequest = { renaming = null },
            title = { Text(stringResource(R.string.rename)) },
            // An empty name gives back the agent's own (the prompt says so).
            text = {
                NameField(name, { name = it }, Modifier.testTag("rename-field"), stringResource(R.string.name), stringResource(R.string.agents_name))
            },
            confirmButton = {
                TextButton({
                    renaming = null
                    val t = name.trim()
                    scope.launch {
                        try {
                            model.rename(store.id, t)
                        } catch (e: Exception) {
                            failure = e.sayFor(context)
                        }
                    }
                }, Modifier.testTag("rename-save")) { Text(stringResource(R.string.save)) }
            },
            dismissButton = { TextButton({ renaming = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    failure?.let { why ->
        AlertDialog(
            onDismissRequest = { failure = null },
            title = { Text(stringResource(R.string.rename_failed)) },
            text = { Text(why) },
            confirmButton = { TextButton({ failure = null }) { Text(stringResource(R.string.ok)) } },
        )
    }
}

@Composable
private fun segmentColors() = LocalPalette.current.let { p ->
    SegmentedButtonDefaults.colors(
        activeContainerColor = p.accent.copy(alpha = 0.16f), activeContentColor = p.accent, activeBorderColor = p.secondary.copy(alpha = 0.4f),
        inactiveContainerColor = p.surface, inactiveContentColor = p.text, inactiveBorderColor = p.secondary.copy(alpha = 0.4f),
    )
}

/** A segment's word, smaller rather than cut ("Спрашивать" in four segments). */
@Composable
private fun Fitting(text: String) {
    androidx.compose.foundation.text.BasicText(
        text,
        maxLines = 1,
        style = ChatFont.text.copy(color = androidx.compose.material3.LocalContentColor.current),
        autoSize = androidx.compose.foundation.text.TextAutoSize.StepBased(minFontSize = 10.sp, maxFontSize = 16.sp),
    )
}

/** The colour of a share used: orange, then red, as it fills. */
fun contextColor(used: Double, p: Palette) = when {
    used >= 90 -> p.danger
    used >= 75 -> p.attention
    else -> p.accent
}

@Composable
private fun Group(content: @Composable () -> Unit) {
    Surface(Modifier.fillMaxWidth(), shape = RoundedCornerShape(Radius.card), color = LocalPalette.current.surface) {
        Column { content() }
    }
}

@Composable
private fun Header(text: String, busy: Boolean) {
    Row(Modifier.padding(start = 16.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(text.uppercase(), style = ChatFont.note, color = LocalPalette.current.secondary)
        if (busy) Loader(12.dp)
    }
}

/** How hard the agent thinks, from the next turn on. */
@Composable
private fun Effort(efforts: List<Named>, enabled: Boolean, pick: (String) -> Unit) {
    val p = LocalPalette.current
    var open by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.fillMaxWidth().clickable(enabled = enabled) { open = true }.heightIn(min = 48.dp).padding(horizontal = 16.dp).testTag("effort"),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(stringResource(R.string.effort), Modifier.weight(1f), style = ChatFont.text, color = if (enabled) p.text else p.secondary)
            Icon(Icons.Filled.KeyboardArrowDown, null, Modifier.size(18.dp), tint = p.secondary)
        }
        DropdownMenu(open, { open = false }) {
            efforts.forEach { e ->
                DropdownMenuItem(text = { Text(Catalog.shared.word(e.name)) }, onClick = {
                    open = false
                    pick(e.id)
                }, modifier = Modifier.testTag("effort-${e.id}"))
            }
        }
    }
}

/** The agent's models (ios/App/ModelList.swift); a long list (Oh My Pi's catalog) can be searched. */
@Composable
fun SessionModelList(models: List<AgentModel>, selection: String, dismiss: () -> Unit, pick: (String) -> Unit) {
    val p = LocalPalette.current
    var query by remember { mutableStateOf("") }
    val q = query.trim().lowercase()
    val shown = if (q.isEmpty()) models else models.filter { it.name.lowercase().contains(q) || it.id.lowercase().contains(q) }
    Dialog(dismiss, DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize(), color = p.page) {
            Column {
                TopBar(stringResource(R.string.model), back = dismiss)
                if (models.size > 12) {
                    OutlinedTextField(query, { query = it }, Modifier.fillMaxWidth().padding(horizontal = 16.dp).testTag("model-search"),
                        singleLine = true, placeholder = { Text(stringResource(R.string.search)) })
                }
                LazyColumn(Modifier.fillMaxSize()) {
                    items(shown, key = { it.id }) { m ->
                        Row(
                            Modifier.fillMaxWidth().clickable { pick(m.id) }.heightIn(min = 48.dp).padding(horizontal = 16.dp).testTag("model-row"),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(m.name, Modifier.weight(1f), style = ChatFont.text, color = p.text)
                            if (m.id == selection) Icon(Icons.Filled.Check, null, Modifier.size(18.dp), tint = p.accent)
                        }
                    }
                }
            }
        }
    }
}
