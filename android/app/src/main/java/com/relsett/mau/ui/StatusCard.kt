package com.relsett.mau.ui

import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.relsett.mau.AppModel
import com.relsett.mau.R
import com.relsett.mau.SessionStore
import com.relsett.mau.core.BgTask
import com.relsett.mau.core.PlanStep
import com.relsett.mau.core.Status
import com.relsett.mau.sayFor
import kotlinx.coroutines.delay

/**
 * What the agent is doing, just above the composer (ios/App/StatusCard.swift): working (with Stop
 * beside it), and what it left running in the background, which a tap lists. The one place for Stop.
 */
@Composable
fun StatusCard(model: AppModel, store: SessionStore, status: Status, plan: List<PlanStep>?, openSubagent: (String) -> Unit) {
    val p = LocalPalette.current
    val lost by model.lostFlow(store.id).collectAsState()
    var open by rememberSaveable { mutableStateOf(false) }
    var watching by remember { mutableStateOf<BgTask?>(null) }
    val tasks = store.meta?.background ?: emptyList()
    val working = status == Status.WORKING && !store.gone
    val steps = if (working) plan else null
    // Opened for the plan while it worked: the turn over, the card starts folded again.
    LaunchedEffect(steps == null) { if (steps == null && tasks.isEmpty()) open = false }
    Column(Modifier.card().animateContentSize().padding(start = 16.dp, end = 6.dp).testTag(if (working) "working" else "status")) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (tasks.isEmpty() && steps == null) {
                Box(Modifier.weight(1f).heightIn(min = 44.dp), contentAlignment = Alignment.CenterStart) { Line(store, working, lost, tasks, null) }
            } else {
                Row(
                    Modifier.weight(1f).heightIn(min = 44.dp).clickable { open = !open }.semantics(mergeDescendants = true) {}
                        .testTag(if (steps != null) "plan" else "background"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    Box(Modifier.weight(1f)) { Line(store, working, lost, tasks, steps) }
                    Icon(Icons.Filled.KeyboardArrowUp, null, Modifier.size(18.dp).rotate(if (open) 180f else 0f), tint = p.secondary)
                }
            }
            if (working && !lost) Stop(model, store)
        }
        if (open && steps != null) {
            PlanSteps(steps, Modifier.padding(top = 2.dp, bottom = if (tasks.isEmpty()) 10.dp else 6.dp, end = 10.dp))
        }
        if (open && tasks.isNotEmpty()) {
            var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
            LaunchedEffect(Unit) {
                while (true) {
                    delay(30_000)
                    now = System.currentTimeMillis()
                }
            }
            Column(Modifier.padding(end = 10.dp).testTag("background-tasks")) {
                for (t in tasks) {
                    HorizontalDivider(thickness = 0.5.dp, color = p.secondary.copy(alpha = 0.2f))
                    // A subagent opens its chat; a command or a watcher, its output.
                    val tap: (() -> Unit)? = when {
                        t.kind == "agent" && t.call.isNotEmpty() -> ({ openSubagent("${store.id}#${t.call}") })
                        t.output != null -> ({ watching = t })
                        else -> null
                    }
                    TaskRow(t, now, tap)
                }
            }
        }
    }
    watching?.let { TaskOutputView(model, it, store) { watching = null } }
}

/** One sign and a few words: "Working… · 2 in background". */
@Composable
private fun Line(store: SessionStore, working: Boolean, lost: Boolean, tasks: List<BgTask>, steps: List<PlanStep>?) {
    val p = LocalPalette.current
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        when {
            store.gone -> Text(stringResource(R.string.session_ended), style = ChatFont.text, color = p.secondary)
            working && lost -> {
                Box(Modifier.size(8.dp).background(p.secondary.copy(alpha = 0.5f), CircleShape))
                Text(stringResource(R.string.cut_off), style = ChatFont.text, color = p.secondary)
            }
            else -> {
                MovingCat(Moment.Reading, 36.dp)
                val bg = when {
                    tasks.isEmpty() -> null
                    tasks.size == 1 -> stringResource(R.string.in_background) + " · " + tasks[0].text
                    else -> stringResource(R.string.n_in_background, tasks.size)
                }
                // Our own words, not the agent's status line: it is in English and changes every second.
                val doing = if (!working) null else stringResource(if (store.stopping) R.string.stopping else R.string.working_dots)
                Column {
                    Row {
                        doing?.let { Text(it, style = ChatFont.text, color = p.text, maxLines = 1) }
                        bg?.let { Text((if (doing != null) " · " else "") + it, style = ChatFont.text, color = if (doing != null) p.secondary else p.text, maxLines = if (doing != null) 1 else 2, overflow = TextOverflow.Ellipsis) }
                    }
                    if (steps != null) Text(Plan.current(steps), style = ChatFont.note, color = p.secondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

@Composable
private fun Stop(model: AppModel, store: SessionStore) {
    val p = LocalPalette.current
    val label = stringResource(R.string.stop)
    Box(
        Modifier.heightIn(min = 44.dp).clip(CircleShape).clickable(enabled = !store.stopping) { model.stop(store) }
            .semantics { contentDescription = label }.testTag("stop"),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.widthIn(min = 64.dp).heightIn(min = 34.dp).background(p.sunken, CircleShape).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) {
            if (store.stopping) Loader(14.dp, p.danger) else Text(label, style = ChatFont.text, fontWeight = FontWeight.SemiBold, color = p.danger)
        }
    }
}

@Composable
private fun TaskRow(t: BgTask, now: Long, tap: (() -> Unit)?) {
    val p = LocalPalette.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(enabled = tap != null) { tap?.invoke() }.testTag("background-task"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(
            when (t.kind) {
                "agent" -> Icons.Filled.Person
                "monitor" -> Icons.Filled.Search
                else -> Icons.AutoMirrored.Filled.KeyboardArrowRight
            },
            null, Modifier.size(16.dp), tint = p.secondary,
        )
        Text(t.text, Modifier.weight(1f), style = ChatFont.text, color = p.text)
        Text(elapsed(t.sinceMs, now), style = ChatFont.note, color = p.secondary)
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(16.dp), tint = p.secondary.copy(alpha = 0.6f))
    }
}

/** "3 min", "1 h 20 min". */
@Composable
private fun elapsed(ms: Long, now: Long): String {
    val locale = androidx.compose.ui.platform.LocalConfiguration.current.locales[0]
    val secs = maxOf(0L, (now - ms) / 1000)
    val f = android.icu.text.MeasureFormat.getInstance(locale, android.icu.text.MeasureFormat.FormatWidth.SHORT)
    return if (secs < 3600) {
        f.format(android.icu.util.Measure(secs / 60, android.icu.util.MeasureUnit.MINUTE))
    } else {
        f.formatMeasures(
            android.icu.util.Measure(secs / 3600, android.icu.util.MeasureUnit.HOUR),
            android.icu.util.Measure((secs % 3600) / 60, android.icu.util.MeasureUnit.MINUTE),
        )
    }
}

/**
 * A background command's or watcher's output as Claude Code writes it, live (ios/App/TaskOutputView.swift):
 * its last lines every second, with how long it has run.
 */
@Composable
fun TaskOutputView(model: AppModel, task: BgTask, store: SessionStore, dismiss: () -> Unit) {
    val p = LocalPalette.current
    val context = LocalContext.current
    var text by remember { mutableStateOf<String?>(null) }
    var failed by remember { mutableStateOf<String?>(null) }
    val running = store.meta?.background?.any { it.call == task.call } ?: false
    LaunchedEffect(task.output) {
        val path = task.output ?: return@LaunchedEffect
        while (true) {
            try {
                text = model.taskOutput(path)
                failed = null
            } catch (e: Exception) {
                failed = e.sayFor(context)
            }
            delay(1000)
        }
    }
    Dialog(dismiss, DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize(), color = p.page) {
            Column {
                TopBar(task.text, back = dismiss, close = stringResource(R.string.done))
                Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (running) {
                        Loader(14.dp)
                        var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
                        LaunchedEffect(Unit) {
                            while (true) {
                                delay(1000)
                                now = System.currentTimeMillis()
                            }
                        }
                        val secs = maxOf(0L, (now - task.sinceMs) / 1000)
                        Text(
                            if (secs >= 3600) "%d:%02d:%02d".format(secs / 3600, secs % 3600 / 60, secs % 60) else "%d:%02d".format(secs / 60, secs % 60),
                            style = ChatFont.small, fontWeight = FontWeight.SemiBold, color = p.text,
                        )
                    } else {
                        Icon(Icons.Filled.CheckCircle, null, Modifier.size(16.dp), tint = p.added)
                        Text(stringResource(R.string.finished), style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = p.text)
                    }
                }
                val scroll = rememberScrollState()
                // The end of the output is what matters: it opens there and stays while more comes.
                LaunchedEffect(text) { scroll.scrollTo(scroll.maxValue) }
                Box(Modifier.weight(1f).fillMaxWidth().verticalScroll(scroll).padding(16.dp)) {
                    val t = text
                    when {
                        !t.isNullOrEmpty() -> SelectionContainer { Text(t, Modifier.testTag("task-output"), style = ChatFont.caption, color = p.text) }
                        failed != null -> Text(failed ?: "", style = ChatFont.note, color = p.secondary)
                        t != null -> Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            // Some tasks only wait and print at the end: say what they wait on.
                            Text(stringResource(R.string.no_output), style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = p.secondary)
                            task.command?.let { CodeBlock(it, ChatFont.caption, tint = p.secondary, modifier = Modifier.testTag("task-command")) }
                        }
                        else -> Box(Modifier.fillMaxWidth().heightIn(min = 120.dp), contentAlignment = Alignment.Center) { Loader(22.dp) }
                    }
                }
            }
        }
    }
}
