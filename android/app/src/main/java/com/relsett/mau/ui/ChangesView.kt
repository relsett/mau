package com.relsett.mau.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.relsett.mau.AppModel
import com.relsett.mau.DiffLines
import com.relsett.mau.R
import com.relsett.mau.SessionStore
import com.relsett.mau.TurnChanges
import com.relsett.mau.core.ChatItem

/** "3 files changed" above the composer (ios/App/ChangesView.swift); a tap lists them with their diffs. */
@Composable
fun ChangesCard(model: AppModel, store: SessionStore, files: List<TurnChanges.File>, openFile: (String) -> Unit) {
    val p = LocalPalette.current
    var open by remember { mutableStateOf(false) }
    Row(
        Modifier.card().clickable { open = true }.heightIn(min = 44.dp).padding(horizontal = 16.dp).semantics(mergeDescendants = true) {}.testTag("changes"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(Icons.Filled.Edit, null, Modifier.size(16.dp), tint = p.accent)
        Text(pluralStringResource(R.plurals.n_files_changed, files.size, files.size), style = ChatFont.text, fontWeight = FontWeight.SemiBold, color = p.accent, maxLines = 1)
        Text(files.joinToString(", ") { it.name }, Modifier.weight(1f), style = ChatFont.text, color = p.secondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(16.dp), tint = p.secondary)
    }
    if (open) ChangesView(model, store, openFile) { open = false }
}

/** Every file changed this turn, each with its edits as diffs; a file's name opens it whole. */
@Composable
fun ChangesView(model: AppModel, store: SessionStore, openFile: (String) -> Unit, dismiss: () -> Unit) {
    val p = LocalPalette.current
    val files = TurnChanges.of(store.items)
    /** How many lines of each edit show, past the first `CAP`. */
    val shown = remember { mutableStateMapOf<ULong, Int>() }
    Dialog(dismiss, DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize(), color = p.page) {
            Column {
                TopBar(pluralStringResource(R.plurals.n_files_changed, files.size, files.size), back = dismiss, close = androidx.compose.ui.res.stringResource(R.string.done))
                // A row per line, so only what is on screen is drawn: a file written whole can be tens of thousands of lines.
                LazyColumn(Modifier.fillMaxSize().testTag("changes-list")) {
                    for (f in files) {
                        item(key = "file:" + f.path) {
                            Row(
                                Modifier.fillMaxWidth().clickable {
                                    dismiss()
                                    openFile(f.path)
                                }.padding(horizontal = 16.dp, vertical = 10.dp).testTag("changed-file-open"),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Column(Modifier.weight(1f)) {
                                    Text(f.name, style = ChatFont.text, fontWeight = FontWeight.SemiBold, color = p.text)
                                    Text(f.path, style = ChatFont.note, color = p.secondary, maxLines = 1, overflow = TextOverflow.StartEllipsis)
                                }
                                Icon(Icons.Filled.Search, null, Modifier.size(18.dp), tint = p.accent)
                            }
                        }
                        for (e in f.edits) edit(model, store, e, f.path, shown)
                    }
                }
            }
        }
    }
}

private const val CAP = 2_000

private fun androidx.compose.foundation.lazy.LazyListScope.edit(model: AppModel, store: SessionStore, edit: ChatItem, path: String, shown: MutableMap<ULong, Int>) {
    val text = edit.detail ?: edit.text
    val lines = text.split("\n")
    val diff = edit.detail != null && DiffLines.isDiff(text)
    val limit = shown[edit.idx] ?: CAP
    items(minOf(lines.size, limit), key = { "$path:${edit.idx}:$it" }) { i ->
        val p = LocalPalette.current
        // A clipped edit is fetched whole once it shows (by its first line only).
        if (i == 0 && edit.clipped) LaunchedEffect(edit.idx) { model.loadFull(edit.idx, store) }
        Text(
            lines[i],
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = if (i == 0) 8.dp else 0.dp),
            style = ChatFont.caption,
            color = lineColor(lines[i], diff, p, plain = p.secondary),
        )
    }
    if (lines.size > limit) item(key = "$path:${edit.idx}:more") {
        val p = LocalPalette.current
        Text(
            pluralStringResource(R.plurals.n_more_lines, lines.size - limit, lines.size - limit),
            Modifier.fillMaxWidth().clickable { shown[edit.idx] = limit + CAP }.heightIn(min = 44.dp).padding(horizontal = 16.dp, vertical = 12.dp).testTag("more-lines"),
            style = ChatFont.note,
            fontWeight = FontWeight.SemiBold,
            color = p.accent,
        )
    }
}
