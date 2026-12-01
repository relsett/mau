package com.relsett.mau.ui

import android.text.format.Formatter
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.relsett.mau.AgentFiles
import com.relsett.mau.AppModel
import com.relsett.mau.FileCache
import com.relsett.mau.R
import com.relsett.mau.SessionFiles

/**
 * Every file of a session (SessionFilesView in ios/App/AgentFiles.swift): those its agent wrote,
 * and the documents it named once the computer has them, latest first. A tap opens one.
 */
@Composable
fun SessionFilesScreen(model: AppModel, session: String, back: () -> Unit, open: (String) -> Unit) {
    val context = LocalContext.current
    val cache = remember(context) { FileCache.of(context.cacheDir) }
    val sessions by model.sessions.collectAsState()
    val cwd = sessions.firstOrNull { it.id == session.substringBefore('#') }?.cwd
    val all = remember(session, cwd) { SessionFiles.of(model.chatOf(session), cwd) }
    // Whether the computer has each file the agent only named.
    val there = remember(session) { mutableStateMapOf<String, Boolean>() }
    LaunchedEffect(all.map { it.full }) {
        for (f in all) {
            if (f.wrote || there[f.full] != null) continue
            there[f.full] = cache.cached(f.path, session) != null || cache.info(f.path, session, model.backend) != null
        }
    }
    val files = all.filter { it.wrote || there[it.full] == true }
    val p = LocalPalette.current
    Page(stringResource(R.string.files), back, Modifier.testTag("session-files")) {
        if (files.isEmpty()) {
            Box(Modifier.fillMaxWidth().padding(top = 80.dp), contentAlignment = Alignment.Center) {
                Text(stringResource(R.string.no_files), Modifier.testTag("no-files"), color = p.secondary, style = MaterialTheme.typography.titleMedium)
            }
        } else {
            Section {
                files.forEachIndexed { i, f ->
                    if (i > 0) Divider()
                    Row(
                        Modifier.fillMaxWidth().clickable { open(f.path) }.heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp).testTag("session-file"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        ExtBadge(f.path)
                        Column(Modifier.weight(1f)) {
                            Text(AgentFiles.name(f.path), maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                            Text(
                                AgentFiles.folder(f.full, cwd),
                                color = p.secondary,
                                style = MaterialTheme.typography.bodySmall,
                                maxLines = 1,
                                overflow = TextOverflow.StartEllipsis,
                            )
                        }
                        if (f.wrote) Icon(Icons.Filled.Edit, stringResource(R.string.written_by_agent), Modifier.size(16.dp), tint = p.secondary)
                    }
                }
            }
        }
    }
}

/**
 * The documents a message names, as cards under it (FileCards in ios/App/AgentFiles.swift): one
 * shows once the computer has it (or the phone has a copy), and a tap opens it (`open(path)`:
 * `Routes.file(path, session)`). For the chat: `FileCards(model, id, AgentFiles.cards(text), open)`.
 */
@Composable
fun FileCards(model: AppModel, session: String, paths: List<String>, open: (String) -> Unit) {
    Column {
        for (path in paths.take(8)) FileCard(model, session, path) { open(path) }
    }
}

@Composable
private fun FileCard(model: AppModel, session: String, path: String, tap: () -> Unit) {
    val context = LocalContext.current
    val cache = remember(context) { FileCache.of(context.cacheDir) }
    var here by remember(path) { androidx.compose.runtime.mutableStateOf(false) }
    var file by remember(path) { androidx.compose.runtime.mutableStateOf<com.relsett.mau.core.RemoteFile?>(null) }
    LaunchedEffect(session, path) {
        here = cache.cached(path, session) != null
        file = cache.info(path, session, model.backend)
    }
    if (file == null && !here) return
    val p = LocalPalette.current
    Row(
        Modifier.padding(top = 6.dp).widthIn(max = 320.dp).fillMaxWidth()
            .background(p.surface, RoundedCornerShape(Radius.inner))
            .clickable(onClick = tap).heightIn(min = 48.dp).padding(horizontal = 12.dp).testTag("file-card"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        ExtBadge(path)
        Column(Modifier.weight(1f)) {
            Text(AgentFiles.name(path), style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            file?.let { Text(Formatter.formatShortFileSize(context, it.size.toLong()), color = p.secondary, style = MaterialTheme.typography.bodySmall) }
        }
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = p.secondary)
    }
}
