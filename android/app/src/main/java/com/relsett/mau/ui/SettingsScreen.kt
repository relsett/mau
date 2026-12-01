package com.relsett.mau.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Switch
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.semantics.Role
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.Holders
import com.relsett.mau.R

/**
 * Settings, from the gear over the sessions (ios/App/SettingsView.swift): Leave the demo (in
 * the demo), Connection (Computers, Relays), Sessions (the holders shown, `ListPrefs.hidden`),
 * Voice, Privacy, Help (How it works, Send log, Verbose log), About (Licenses, version).
 * Statistics and the relay's purchase are not on Android. `open` goes to one of its pages
 * (`Routes`).
 */
@Composable
fun SettingsScreen(model: AppModel, list: ListPrefs, back: () -> Unit, open: (String) -> Unit) {
    val context = LocalContext.current
    val version = remember(context) {
        val info = context.packageManager.getPackageInfo(context.packageName, 0)
        "${info.versionName} (${info.longVersionCode})"
    }
    val verbose by model.verboseLog.collectAsState()
    val sessions by model.sessions.collectAsState()
    val scope = rememberCoroutineScope()
    val ru = remember(context) { context.resources.configuration.locales[0].language == "ru" }
    Page(stringResource(R.string.settings), back, Modifier.testTag("settings")) {
        model.leaveDemo?.let { leave ->
            Section {
                SettingRow(stringResource(R.string.leave_demo), Modifier.testTag("settings-leave-demo"), color = LocalPalette.current.accent, onClick = leave)
            }
        }
        Section(stringResource(R.string.connection)) {
            // The demo started from the pairing screen has no computers of yours to manage.
            if (model.leaveDemo == null) {
                SettingRow(stringResource(R.string.computers), Modifier.testTag("menu-hosts"), onClick = { open(Routes.COMPUTERS) })
                Divider()
            }
            SettingRow(stringResource(R.string.relays), Modifier.testTag("menu-relays"), onClick = { open(Routes.RELAYS) })
        }
        // Only when the sessions are in more than one holder (hiding the only one hides all), or
        // one is still hidden from when there were more.
        val holders = Holders.present(sessions)
        if (holders.size > 1 || holders.any { it in list.hidden }) {
            Section(stringResource(R.string.sessions)) {
                val shown = holders.filterNot { it in list.hidden }
                holders.forEachIndexed { i, h ->
                    if (i > 0) Divider()
                    val on = h !in list.hidden
                    // The one holder still shown can't be hidden: the list would be empty.
                    ToggleRow(Holders.name(h), on, Modifier.testTag("holder-$h"), set = { list.show(h, it) }, enabled = !(on && shown.size == 1))
                }
            }
        }
        Section {
            SettingRow(stringResource(R.string.voice), Modifier.testTag("menu-voice"), onClick = { open(Routes.VOICE) })
        }
        Section(stringResource(R.string.privacy)) {
            SettingRow(stringResource(R.string.privacy_policy), Modifier.testTag("menu-privacy"), onClick = { Outside.open(context, privacyPolicyUrl(ru)) })
        }
        Section(stringResource(R.string.help)) {
            SettingRow(stringResource(R.string.how_it_works), Modifier.testTag("menu-guide"), onClick = { open(Routes.GUIDE) })
            Divider()
            SettingRow(stringResource(R.string.send_log), Modifier.testTag("menu-log"), onClick = {
                scope.launch(Dispatchers.Main) { Outside.share(context, model.logFile(context.cacheDir), "text/plain") }
            })
            Divider()
            ToggleRow(stringResource(R.string.verbose_log), verbose, Modifier.testTag("menu-verbose"), model::setVerboseLog)
        }
        Section(stringResource(R.string.about)) {
            SettingRow(stringResource(R.string.licenses), Modifier.testTag("menu-licenses"), onClick = { open(Routes.LICENSES) })
            Divider()
            SettingRow(stringResource(R.string.version), value = version)
        }
    }
}

/** The privacy policy on the project's site, in the app's language where there is one. */
fun privacyPolicyUrl(ru: Boolean) = "https://relsett.github.io/mau/" + if (ru) "privacy-ru.html" else "privacy.html"

/** A row with a switch: the whole row turns it. */
@Composable
fun ToggleRow(title: String, on: Boolean, modifier: Modifier = Modifier, set: (Boolean) -> Unit, enabled: Boolean = true) {
    Row(
        modifier.fillMaxWidth().toggleable(on, enabled = enabled, onValueChange = set, role = Role.Switch).heightIn(min = 52.dp).padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, Modifier.weight(1f), color = if (enabled) Color.Unspecified else LocalPalette.current.secondary)
        Switch(on, onCheckedChange = null, enabled = enabled)
    }
}

/** A pushed page of grouped rows on the page colour, as iOS's grouped lists. */
@Composable
fun Page(title: String, back: () -> Unit, modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.fillMaxSize()) {
        TopBar(title, back)
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
            content = content,
        )
    }
}

/** Rows on one card, with a header above it if it has one. */
@Composable
fun Section(header: String? = null, content: @Composable ColumnScope.() -> Unit) {
    Column {
        header?.let {
            Text(
                it,
                Modifier.padding(start = 16.dp, bottom = 6.dp),
                style = MaterialTheme.typography.labelLarge,
                color = LocalPalette.current.secondary,
            )
        }
        Surface(shape = RoundedCornerShape(Radius.card), color = LocalPalette.current.surface) {
            Column(content = content)
        }
    }
}

/** One row of a section: words, a value on the right, and what a tap does. */
@Composable
fun SettingRow(
    title: String,
    modifier: Modifier = Modifier,
    value: String? = null,
    color: Color = Color.Unspecified,
    onClick: (() -> Unit)? = null,
) {
    Row(
        modifier.fillMaxWidth()
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .heightIn(min = 52.dp)
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, Modifier.weight(1f), color = color)
        value?.let { Text(it, color = LocalPalette.current.secondary) }
    }
}

/** The line between rows of one section. */
@Composable
fun Divider() = HorizontalDivider(Modifier.padding(start = 16.dp), color = LocalPalette.current.sunken)
