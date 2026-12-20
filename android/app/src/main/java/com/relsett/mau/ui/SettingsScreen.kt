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
import androidx.compose.material3.Icon
import androidx.compose.foundation.layout.size
import androidx.compose.ui.res.painterResource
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
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.Holders
import com.relsett.mau.R
import com.relsett.mau.Telemetry

/**
 * Settings, from the gear over the sessions (ios/App/SettingsView.swift): Leave the demo (in
 * the demo), Connection (Computers, Relays), Sessions (the holders shown, `ListPrefs.hidden`),
 * Voice, Privacy (anonymous statistics, policy), Help (How it works, Send log, Verbose log),
 * About (Licenses, version). The relay's purchase is not on Android. `open` goes to one of its
 * pages (`Routes`).
 */
@Composable
fun SettingsScreen(model: AppModel, list: ListPrefs, back: () -> Unit, open: (String) -> Unit) {
    val context = LocalContext.current
    val version = remember(context) {
        val info = context.packageManager.getPackageInfo(context.packageName, 0)
        "${info.versionName} (${info.longVersionCode})"
    }
    val verbose by model.verboseLog.collectAsState()
    val statistics by Telemetry.shared.enabled.collectAsState()
    val sessions by model.sessions.collectAsState()
    val scope = rememberCoroutineScope()
    val ru = LocalConfiguration.current.locales[0].language == "ru"
    Page(stringResource(R.string.settings), back, Modifier.testTag("settings")) {
        model.leaveDemo?.let { leave ->
            Section {
                SettingRow(stringResource(R.string.leave_demo), Modifier.testTag("settings-leave-demo"), color = LocalPalette.current.accent, onClick = leave)
            }
        }
        Section(stringResource(R.string.connection)) {
            // The demo started from the pairing screen has no computers of yours to manage.
            if (model.leaveDemo == null) {
                SettingRow(stringResource(R.string.computers), Modifier.testTag("menu-hosts"), icon = R.drawable.ic_setting_computers, onClick = { open(Routes.COMPUTERS) })
                Divider(ICON_INSET)
            }
            SettingRow(stringResource(R.string.relays), Modifier.testTag("menu-relays"), icon = R.drawable.ic_setting_relays, onClick = { open(Routes.RELAYS) })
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
            SettingRow(stringResource(R.string.voice), Modifier.testTag("menu-voice"), icon = R.drawable.ic_setting_voice, onClick = { open(Routes.VOICE) })
        }
        Section(stringResource(R.string.privacy)) {
            ToggleRow(
                stringResource(R.string.share_statistics),
                statistics,
                Modifier.testTag("menu-statistics"),
                set = { Telemetry.shared.isEnabled = it },
                icon = R.drawable.ic_setting_statistics,
            )
            Divider(ICON_INSET)
            SettingRow(stringResource(R.string.privacy_policy), Modifier.testTag("menu-privacy"), icon = R.drawable.ic_setting_privacy, onClick = { Outside.open(context, privacyPolicyUrl(ru)) })
        }
        Section(stringResource(R.string.help)) {
            SettingRow(stringResource(R.string.how_it_works), Modifier.testTag("menu-guide"), icon = R.drawable.ic_setting_guide, onClick = { open(Routes.GUIDE) })
            Divider(ICON_INSET)
            SettingRow(stringResource(R.string.send_log), Modifier.testTag("menu-log"), icon = R.drawable.ic_setting_send_log, onClick = {
                scope.launch(Dispatchers.Main) { Outside.share(context, model.logFile(context.cacheDir), "text/plain") }
            })
            Divider(ICON_INSET)
            ToggleRow(stringResource(R.string.verbose_log), verbose, Modifier.testTag("menu-verbose"), model::setVerboseLog, icon = R.drawable.ic_setting_verbose_log)
        }
        Section(stringResource(R.string.about)) {
            SettingRow(stringResource(R.string.licenses), Modifier.testTag("menu-licenses"), icon = R.drawable.ic_setting_licenses, onClick = { open(Routes.LICENSES) })
            Divider(ICON_INSET)
            SettingRow(stringResource(R.string.version), value = version, icon = R.drawable.ic_setting_version)
        }
    }
}

/** The privacy policy on the project's site, in the app's language where there is one. */
fun privacyPolicyUrl(ru: Boolean) = "https://relsett.github.io/mau/" + if (ru) "privacy-ru.html" else "privacy.html"

/** A row with a switch: the whole row turns it. `icon`: a drawable before the words, as Settings' rows have. */
@Composable
fun ToggleRow(title: String, on: Boolean, modifier: Modifier = Modifier, set: (Boolean) -> Unit, enabled: Boolean = true, icon: Int? = null) {
    Row(
        modifier.fillMaxWidth().toggleable(on, enabled = enabled, onValueChange = set, role = Role.Switch).heightIn(min = 52.dp).padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon?.let { RowIcon(it) }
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

/** One row of a section: its icon (Settings' rows, as on iOS), words, a value on the right, and what a tap does. */
@Composable
fun SettingRow(
    title: String,
    modifier: Modifier = Modifier,
    value: String? = null,
    color: Color = Color.Unspecified,
    icon: Int? = null,
    onClick: (() -> Unit)? = null,
) {
    Row(
        modifier.fillMaxWidth()
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .heightIn(min = 52.dp)
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        icon?.let { RowIcon(it) }
        if (value == null) {
            Text(title, Modifier.weight(1f), color = color)
        } else {
            Text(title, color = color, maxLines = 1)
            Text(
                value,
                Modifier.weight(1f).padding(start = 12.dp),
                color = LocalPalette.current.secondary,
                textAlign = TextAlign.End,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** A row's icon in the accent colour, as iOS tints a list's labels. */
@Composable
private fun RowIcon(icon: Int) {
    Icon(painterResource(icon), null, Modifier.padding(end = 16.dp).size(22.dp), tint = LocalPalette.current.accent)
}

/** Where the line between Settings' rows starts: under the words, past the icon. */
private val ICON_INSET = 54.dp

/** The line between rows of one section, from `start`. */
@Composable
fun Divider(start: Dp = 16.dp) = HorizontalDivider(Modifier.padding(start = start), color = LocalPalette.current.sunken)
