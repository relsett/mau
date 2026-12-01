package com.relsett.mau.ui

import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import com.relsett.mau.AppModel
import com.relsett.mau.R

/**
 * Settings → Computers (HostsSettings in ios/App/SettingsView.swift): the one paired first and
 * each one added, each a page to rename or forget it, and adding one. `open(null)`: the primary.
 */
@Composable
fun ComputersScreen(model: AppModel, back: () -> Unit, open: (String?) -> Unit, add: () -> Unit) {
    val ticket by model.ticket.collectAsState()
    val primaryName by model.primaryName.collectAsState()
    val extras by model.extras.collectAsState()
    Page(stringResource(R.string.computers), back, Modifier.testTag("computers")) {
        if (ticket != null || extras.isNotEmpty()) {
            Section {
                if (ticket != null) SettingRow(primaryName, Modifier.testTag("host"), onClick = { open(null) })
                extras.forEachIndexed { i, h ->
                    if (i > 0 || ticket != null) Divider()
                    val name by h.name.collectAsState()
                    SettingRow(name, Modifier.testTag("host"), onClick = { open(h.host) })
                }
            }
        }
        Section {
            SettingRow(stringResource(R.string.add_computer), Modifier.testTag("add-host"), color = LocalPalette.current.accent, onClick = add)
        }
    }
}

/** One computer: rename it, or forget it (HostPage). `host` null: the one paired first. */
@Composable
fun ComputerScreen(model: AppModel, host: String?, back: () -> Unit) {
    val extras by model.extras.collectAsState()
    val extra = host?.let { h -> extras.firstOrNull { it.host == h } }
    val primaryName by model.primaryName.collectAsState()
    val ticket by model.ticket.collectAsState()
    // Forgotten (here or by the pairing screen meanwhile): nothing to show.
    val gone = if (host == null) ticket == null else extra == null
    LaunchedEffect(gone) { if (gone) back() }
    if (gone) return
    val title = extra?.let { it.name.collectAsState().value } ?: primaryName
    var renaming by remember { mutableStateOf(false) }
    var forgetting by remember { mutableStateOf(false) }
    val p = LocalPalette.current
    Page(title, back, Modifier.testTag("computer")) {
        Section {
            SettingRow(stringResource(R.string.rename), Modifier.testTag("rename-host"), color = p.accent, onClick = { renaming = true })
        }
        Section {
            SettingRow(stringResource(R.string.forget_computer), Modifier.testTag("forget-host"), color = p.danger, onClick = { forgetting = true })
        }
    }
    if (renaming) {
        var name by remember { mutableStateOf(title) }
        AlertDialog(
            onDismissRequest = { renaming = false },
            title = { Text(stringResource(R.string.computer_name)) },
            text = {
                OutlinedTextField(name, { name = it }, Modifier.testTag("host-name-field"), label = { Text(stringResource(R.string.name)) }, singleLine = true)
            },
            confirmButton = {
                TextButton({
                    renaming = false
                    if (extra != null) model.renameHost(extra, name) else model.renamePrimary(name)
                }, Modifier.testTag("save-name")) { Text(stringResource(R.string.save)) }
            },
            dismissButton = { TextButton({ renaming = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
    if (forgetting) {
        AlertDialog(
            onDismissRequest = { forgetting = false },
            title = { Text(if (extra == null) stringResource(R.string.forget_computer_q) else stringResource(R.string.forget_named_q, title)) },
            text = if (extra != null) ({ Text(stringResource(R.string.keeps_running)) }) else null,
            confirmButton = {
                TextButton({
                    forgetting = false
                    if (extra != null) model.forgetHost(extra) else model.forget()
                }, Modifier.testTag("confirm-forget")) { Text(stringResource(R.string.forget), color = p.danger) }
            },
            dismissButton = { TextButton({ forgetting = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}
