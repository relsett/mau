package com.relsett.mau.ui

import android.icu.text.DateFormat
import android.icu.text.MeasureFormat
import android.icu.util.Measure
import android.icu.util.MeasureUnit
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.Connection
import com.relsett.mau.Format
import com.relsett.mau.LinkState
import com.relsett.mau.R
import com.relsett.mau.SessionList
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.Status
import com.relsett.mau.sortMs
import kotlinx.coroutines.delay
import java.util.Date
import java.util.Locale

/**
 * The sessions (ios/App/SessionsView.swift), for now in their spaces and folders. The full list
 * (tabs, unread, search, limits, folding, the host filter) grows here.
 */
@Composable
fun SessionsScreen(model: AppModel, openSettings: () -> Unit) {
    val sessions by model.sessions.collectAsState()
    val loaded by model.list.loaded.collectAsState()
    val unpaired by model.connection.unpaired.collectAsState()
    val p = LocalPalette.current
    var confirmForget by remember { mutableStateOf(false) }
    val groups = remember(sessions) { SessionList.groups(sessions) }
    LazyColumn(
        Modifier.fillMaxSize().testTag("sessions"),
        contentPadding = PaddingValues(bottom = 16.dp + WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()),
    ) {
        item(key = "top") {
            Column(Modifier.statusBarsPadding().padding(horizontal = 8.dp)) {
                IconButton(openSettings, Modifier.testTag("menu")) {
                    Icon(Icons.Filled.Settings, stringResource(R.string.settings), tint = p.accent)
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
            sessions.isEmpty() && loaded -> item(key = "empty") { EmptyState() }
            // Turned away, the computer sends no list: the card above says what to do.
            sessions.isEmpty() && unpaired -> {}
            sessions.isEmpty() -> item(key = "loading") {
                Box(Modifier.fillMaxWidth().padding(48.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator(Modifier.size(30.dp)) }
            }
            else -> for (g in groups) {
                item(key = "group:" + g.key) { GroupHeader(g.name) }
                items(g.sessions, key = { it.id }) { s ->
                    // A space can hold several folders: the card names its own.
                    val folder = Format.folder(s.cwd)
                    SessionCard(s, place = if (g.space != null && !folder.equals(g.name, ignoreCase = true)) folder else null)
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
            TextButton({ connection.wake() }, Modifier.testTag("try-again")) { Text(stringResource(R.string.try_again)) }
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

/** Paired, and nothing runs yet: how an agent shows up here. */
@Composable
private fun EmptyState() {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 64.dp).testTag("sessions-empty"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(stringResource(R.string.no_agents), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold)
        Text(stringResource(R.string.no_agents_hint), color = LocalPalette.current.secondary, textAlign = TextAlign.Center)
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

@Composable
private fun GroupHeader(name: String) {
    Text(
        name,
        Modifier.padding(start = 20.dp, end = 20.dp, top = 18.dp, bottom = 4.dp).testTag("project"),
        style = MaterialTheme.typography.titleSmall,
        fontWeight = FontWeight.SemiBold,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

/**
 * A session in the list: its card says what it is; one sign at the edge says how it stands (the
 * waiting cat: waiting for you; a spinner: working).
 */
@Composable
private fun SessionCard(s: SessionInfo, place: String?) {
    val p = LocalPalette.current
    val waiting = s.status == Status.BLOCKED
    val shape = RoundedCornerShape(Radius.card)
    Surface(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 5.dp).testTag("session-row"),
        shape = shape,
        // Waiting for you: the one warm card in the list.
        color = if (waiting) p.attention.copy(alpha = 0.10f).compositeOver(p.surface) else p.surface,
        border = if (waiting) BorderStroke(1.5.dp, p.attention.copy(alpha = 0.8f)) else null,
    ) {
        Column(Modifier.heightIn(min = 70.dp).padding(horizontal = 16.dp, vertical = 14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.Top) {
                Text(
                    Format.title(s.title),
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.bodyLarge,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.width(8.dp))
                Age(s.sortMs)
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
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
                val working = stringResource(R.string.working)
                when (s.status) {
                    Status.BLOCKED -> Image(painterResource(R.drawable.cat_waiting), null, Modifier.size(40.dp))
                    Status.WORKING -> CircularProgressIndicator(
                        Modifier.size(16.dp).semantics { contentDescription = working },
                        strokeWidth = 2.dp,
                        color = p.secondary,
                    )
                    else -> {}
                }
            }
        }
    }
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
