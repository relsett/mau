package com.relsett.mau.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.HostRef
import com.relsett.mau.R
import com.relsett.mau.RelayStanding
import com.relsett.mau.core.Relay
import com.relsett.mau.core.RelayCheck
import com.relsett.mau.core.checkRelay
import com.relsett.mau.core.normalizeRelayUrl
import com.relsett.mau.sayFor
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Settings → Relays (RelaysView in ios/App/Relays.swift): the relays the phone knows, adding one
 * (checked from the phone first), removing one, ours too (and putting it back), where the phone
 * stands with ours (`MauRelaySection`), and which relay each computer listens on: picking another
 * asks it to move, and the phone follows.
 */
@Composable
fun RelaysScreen(model: AppModel, back: () -> Unit) {
    val context = LocalContext.current
    val list = model.relays
    val state by list.state.collectAsState()
    // What the computers' rows show changes with these.
    val ticket by model.ticket.collectAsState()
    val extras by model.extras.collectAsState()
    val primaryName by model.primaryName.collectAsState()
    val hosts = remember(ticket, extras, primaryName) { model.hostRefs }
    /** Where a computer was moved to on this screen, until its ticket says so too. */
    val movedTo = remember { mutableStateMapOf<String, String>() }
    var adding by remember { mutableStateOf(false) }
    var moving by remember { mutableStateOf<Pair<HostRef, String>?>(null) }
    var busy by remember { mutableStateOf<String?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val p = LocalPalette.current
    val oursName = stringResource(R.string.mau_relay)
    fun name(url: String) = if (list.isOurs(url)) oursName else list.name(url)

    fun move(h: HostRef, url: String) {
        busy = h.id
        val relay = if (list.isOurs(url)) null else list.relay(url) ?: Relay(url, null)
        scope.launch(Dispatchers.Main) {
            try {
                // The phone follows the computer there: it has to get in too.
                if (withContext(Dispatchers.IO) { checkRelay(relay ?: Relay(list.ours, null)) } != RelayCheck.OK) {
                    failure = context.getString(R.string.relay_unreachable)
                    return@launch
                }
                model.moveHost(h.id, relay)
                movedTo[h.id] = url
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failure = e.sayFor(context)
            } finally {
                busy = null
            }
        }
    }

    Page(stringResource(R.string.relays), back, Modifier.testTag("relays")) {
        Section {
            list.all(state).forEachIndexed { i, r ->
                if (i > 0) Divider()
                Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 16.dp).testTag("relay-row"), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                        Text(name(r.url))
                        if (!list.isOurs(r.url)) Text(r.url, color = p.secondary, style = MaterialTheme.typography.bodySmall)
                    }
                    IconButton({ list.remove(r.url) }, Modifier.testTag("remove-relay")) {
                        Icon(Icons.Filled.Close, stringResource(R.string.relay_remove), tint = p.secondary)
                    }
                }
            }
            if (list.all(state).isNotEmpty()) Divider()
            SettingRow(stringResource(R.string.add_relay), Modifier.testTag("add-relay"), color = p.accent, onClick = { adding = true })
            if (state.hidesOurs) {
                Divider()
                SettingRow(stringResource(R.string.add_mau_relay), Modifier.testTag("restore-mau-relay"), color = p.accent, onClick = { list.add(Relay(list.ours, null)) })
            }
        }
        if (!state.hidesOurs && model.usesOurRelay) MauRelaySection(model)
        if (hosts.isNotEmpty()) {
            Section(stringResource(R.string.computers)) {
                hosts.forEachIndexed { i, h ->
                    if (i > 0) Divider()
                    val current = movedTo[h.id] ?: h.relay ?: list.ours
                    // The list, and where the computer is now even if that relay has left it.
                    val choices = list.all(state).map { it.url } + if (list.relay(current) == null) listOf(current) else emptyList()
                    HostRelayRow(h.name, name(current), choices.map { it to name(it) }, busy == h.id, enabled = busy == null, tag = "relay-picker-${h.id}") { url ->
                        if (url != current) moving = h to url
                    }
                }
            }
        }
    }

    if (adding) AddRelayDialog(model, close = { adding = false })
    moving?.let { (h, url) ->
        AlertDialog(
            onDismissRequest = { moving = null },
            title = { Text(stringResource(R.string.move_q, h.name, name(url))) },
            text = { Text(stringResource(R.string.move_note)) },
            confirmButton = {
                TextButton({
                    moving = null
                    move(h, url)
                }, Modifier.testTag("confirm-move")) { Text(stringResource(R.string.move)) }
            },
            dismissButton = { TextButton({ moving = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    failure?.let { message ->
        AlertDialog(
            onDismissRequest = { failure = null },
            title = { Text(stringResource(R.string.cant_switch_relay)) },
            text = { Text(message) },
            confirmButton = { TextButton({ failure = null }) { Text(stringResource(R.string.relay_ok)) } },
        )
    }
}

/**
 * Where the phone stands with our relay (RelayLicenseSection on iOS): its trial, its license (a
 * purchase, a grant, or a computer's it is paired with), or the trial over, with the free way on.
 * The purchase and Restore only where RuStore can sell it on this phone. Nothing until the server
 * has answered.
 */
@Composable
private fun MauRelaySection(model: AppModel) {
    val context = LocalContext.current
    val standing by model.license.collectAsState()
    val unsent by model.purchaseUnsent.collectAsState()
    val price by model.licensePrice.collectAsState()
    val busy by model.purchaseBusy.collectAsState()
    val dark = isSystemInDarkTheme()
    val scope = rememberCoroutineScope()
    var failure by remember { mutableStateOf<Int?>(null) }
    var nothingToRestore by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        model.refreshLicense()
        model.loadLicensePrice()
    }
    fun run(failed: Int, action: suspend () -> Unit) {
        if (busy) return
        scope.launch {
            try {
                action()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failure = failed
            }
        }
    }
    if (failure != null) {
        AlertDialog(
            onDismissRequest = { failure = null },
            title = { Text(stringResource(failure!!)) },
            confirmButton = { TextButton({ failure = null }) { Text(stringResource(R.string.relay_ok)) } },
            modifier = Modifier.testTag("purchase-failed"),
        )
    }
    if (nothingToRestore) {
        AlertDialog(
            onDismissRequest = { nothingToRestore = false },
            title = { Text(stringResource(R.string.nothing_to_restore)) },
            confirmButton = { TextButton({ nothingToRestore = false }, Modifier.testTag("nothing-to-restore-ok")) { Text(stringResource(R.string.relay_ok)) } },
            modifier = Modifier.testTag("nothing-to-restore"),
        )
    }
    val phase = RelayStanding.of(standing, System.currentTimeMillis() / 1000, unsent) ?: return
    val text = when (phase) {
        RelayStanding.Licensed -> stringResource(R.string.relay_licensed)
        RelayStanding.NotStarted -> stringResource(R.string.relay_not_started)
        is RelayStanding.Trial -> pluralStringResource(R.plurals.relay_trial_days, phase.daysLeft, phase.daysLeft)
        RelayStanding.LastDay -> stringResource(R.string.relay_last_day)
        RelayStanding.Over -> stringResource(R.string.relay_trial_over)
    }
    Section(stringResource(R.string.mau_relay)) {
        SettingRow(text, Modifier.testTag("relay-standing"))
        if (phase != RelayStanding.Licensed && price != null) {
            Divider()
            SettingRow(stringResource(R.string.relay_buy), Modifier.testTag("relay-buy"), value = price, color = LocalPalette.current.accent, onClick = {
                run(R.string.cant_buy) { model.buyLicense(dark) }
            })
            Divider()
            SettingRow(stringResource(R.string.relay_restore), Modifier.testTag("relay-restore"), color = LocalPalette.current.accent, onClick = {
                run(R.string.cant_restore) { if (!model.restoreLicense()) nothingToRestore = true }
            })
        }
        if (phase == RelayStanding.Over) {
            Divider()
            SettingRow(stringResource(R.string.relay_own_free), Modifier.testTag("relay-own-guide"), color = LocalPalette.current.accent, onClick = {
                Outside.open(context, RelayStanding.OWN_RELAY_GUIDE)
            })
        }
    }
}

/** A computer and the relay it listens on; a tap lists the others to move it to. */
@Composable
private fun HostRelayRow(host: String, relay: String, choices: List<Pair<String, String>>, busy: Boolean, enabled: Boolean, tag: String, pick: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(host, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (busy) {
                CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
            } else {
                TextButton({ open = true }, Modifier.testTag(tag), enabled = enabled) { Text(relay, maxLines = 1) }
            }
        }
        DropdownMenu(open, { open = false }, Modifier.testTag("relay-choices")) {
            for ((url, name) in choices) {
                DropdownMenuItem({ Text(name) }, {
                    open = false
                    pick(url)
                }, Modifier.testTag("relay-choice"))
            }
        }
    }
}

/** A relay to add: its address and token, checked from this phone before it joins the list. */
@Composable
private fun AddRelayDialog(model: AppModel, close: () -> Unit) {
    val context = LocalContext.current
    var url by remember { mutableStateOf("") }
    var token by remember { mutableStateOf("") }
    var checking by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    fun check() {
        val address = normalizeRelayUrl(url)
        if (address == null) {
            problem = context.getString(R.string.not_relay_address)
            return
        }
        val relay = Relay(address, token.trim().ifEmpty { null })
        problem = null
        checking = true
        scope.launch(Dispatchers.Main) {
            val found = withContext(Dispatchers.IO) { checkRelay(relay) }
            checking = false
            when (found) {
                RelayCheck.OK -> if (model.relays.add(relay)) close() else problem = context.getString(R.string.relay_not_kept)
                RelayCheck.BAD_ADDRESS -> problem = context.getString(R.string.not_relay_address)
                RelayCheck.NO_ANSWER -> problem = context.getString(R.string.relay_refused)
            }
        }
    }
    AlertDialog(
        onDismissRequest = { if (!checking) close() },
        title = { Text(stringResource(R.string.add_relay)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(
                    url,
                    { url = it },
                    Modifier.fillMaxWidth().testTag("relay-url"),
                    placeholder = { Text("relay.example.com") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
                )
                OutlinedTextField(
                    token,
                    { token = it },
                    Modifier.fillMaxWidth().testTag("relay-token"),
                    placeholder = { Text(stringResource(R.string.token_optional)) },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
                )
                problem?.let { Text(it, Modifier.testTag("relay-problem"), color = LocalPalette.current.danger) }
            }
        },
        confirmButton = {
            if (checking) {
                CircularProgressIndicator(Modifier.padding(12.dp).size(20.dp), strokeWidth = 2.dp)
            } else {
                TextButton(::check, Modifier.testTag("relay-add"), enabled = url.isNotBlank()) { Text(stringResource(R.string.add)) }
            }
        },
        dismissButton = { TextButton(close, enabled = !checking) { Text(stringResource(R.string.cancel)) } },
    )
}
