package com.relsett.mau.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.relsett.mau.R

/**
 * A pushed screen's bar: its title in the middle, the way back on the left (an arrow, or the
 * words of `close` for a screen that closes rather than goes back), or `done` on the right for
 * a sheet that is only looked at.
 */
@Composable
fun TopBar(title: String, back: () -> Unit, close: String? = null, done: String? = null) {
    Box(Modifier.fillMaxWidth().statusBarsPadding().heightIn(min = 56.dp).padding(horizontal = 4.dp)) {
        if (done != null) {
            // Where iOS puts a sheet's Done (its confirmation action): on the right, in bold.
            TextButton(back, Modifier.align(Alignment.CenterEnd).testTag("bar-close")) { Text(done, fontWeight = FontWeight.SemiBold) }
        } else if (close != null) {
            TextButton(back, Modifier.align(Alignment.CenterStart).testTag("bar-close")) { Text(close) }
        } else {
            IconButton(back, Modifier.align(Alignment.CenterStart).testTag("back")) {
                Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back))
            }
        }
        Text(
            title,
            Modifier.align(Alignment.Center).padding(horizontal = 72.dp),
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** As iOS's segmented control: the chosen one raised, no tick (New session's agent, Voice's engine). */
@Composable
fun raisedSegment() = LocalPalette.current.let { p ->
    androidx.compose.material3.SegmentedButtonDefaults.colors(
        activeContainerColor = p.surface, activeContentColor = p.text, activeBorderColor = p.sunken,
        inactiveContainerColor = p.sunken, inactiveContentColor = p.text, inactiveBorderColor = p.sunken,
    )
}

/**
 * The field of a Rename dialog: focused at once with the keyboard up and the cursor after the
 * name, as the iPhone's rename alert opens.
 */
@Composable
fun NameField(name: String, onName: (String) -> Unit, modifier: Modifier = Modifier, label: String, placeholder: String? = null) {
    val focus = remember { androidx.compose.ui.focus.FocusRequester() }
    var value by remember { mutableStateOf(androidx.compose.ui.text.input.TextFieldValue(name, androidx.compose.ui.text.TextRange(name.length))) }
    androidx.compose.material3.OutlinedTextField(
        value,
        { value = it; onName(it.text) },
        modifier.focusRequester(focus),
        label = { Text(label) },
        placeholder = placeholder?.let { { Text(it) } },
        singleLine = true,
    )
    LaunchedEffect(Unit) { focus.requestFocus() }
}
