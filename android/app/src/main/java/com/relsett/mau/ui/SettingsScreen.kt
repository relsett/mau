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
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.R

/**
 * Settings, from the gear over the sessions (ios/App/SettingsView.swift): so far the computers
 * and the version. Relays, voice, privacy and help come with their own screens.
 */
@Composable
fun SettingsScreen(model: AppModel, back: () -> Unit, openComputers: () -> Unit) {
    val context = LocalContext.current
    val version = remember(context) {
        val info = context.packageManager.getPackageInfo(context.packageName, 0)
        "${info.versionName} (${info.longVersionCode})"
    }
    Page(stringResource(R.string.settings), back, Modifier.testTag("settings")) {
        model.leaveDemo?.let { leave ->
            Section {
                SettingRow(stringResource(R.string.leave_demo), Modifier.testTag("settings-leave-demo"), color = LocalPalette.current.accent, onClick = leave)
            }
        }
        // The demo's computer is not there to manage.
        if (!model.isDemo) {
            Section(stringResource(R.string.connection)) {
                SettingRow(stringResource(R.string.computers), Modifier.testTag("menu-hosts"), onClick = openComputers)
            }
        }
        Section {
            SettingRow(stringResource(R.string.version), value = version)
        }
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
