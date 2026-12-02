package com.relsett.mau.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.relsett.mau.AppModel
import com.relsett.mau.Catalog
import com.relsett.mau.HostID
import com.relsett.mau.LongText
import com.relsett.mau.Outgoing
import com.relsett.mau.R
import com.relsett.mau.SessionStore
import com.relsett.mau.Uploads
import com.relsett.mau.core.Status

/** Your message before the transcript has it (OutgoingBubble in ios/App/ChatRows.swift): sending (faded), sent, or failed with Retry. */
@Composable
fun OutgoingBubble(model: AppModel, item: Outgoing, store: SessionStore, agent: String) {
    val p = LocalPalette.current
    var menu by remember { mutableStateOf(false) }
    var selecting by remember { mutableStateOf(false) }
    val clipboard = LocalClipboardManager.current
    val haptic = LocalHapticFeedback.current
    val state = if (item.failed) "outbox-failed" else if (item.deliveredAt == null) "outbox-pending" else "outbox-sent"
    Column(
        Modifier.fillMaxWidth().padding(start = 44.dp, top = 10.dp).testTag(state),
        horizontalAlignment = Alignment.End,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        // A long press anywhere on it: Copy and Select text for its words; Edit and Delete once it failed.
        Box(Modifier.pointerInput(item.id) {
            detectTapGestures(onLongPress = {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                menu = true
            })
        }) {
            Column(horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                item.images?.takeIf { it.isNotEmpty() }?.let { Thumbs(it) }
                if (item.text.isNotEmpty()) {
                    // Until the transcript has it: long ones show their beginning.
                    Box(
                        Modifier.clip(RoundedCornerShape(Radius.card))
                            .background(p.fill.copy(alpha = if (item.deliveredAt == null && !item.failed) 0.55f else 1f))
                            .padding(horizontal = 14.dp, vertical = 11.dp)
                            .testTag("outbox-text"),
                    ) {
                        Text(LongText.clip(item.text, USER_LIMIT) ?: item.text, style = ChatFont.text, color = Color.White)
                    }
                }
            }
            DropdownMenu(menu, { menu = false }) {
                if (item.text.isNotEmpty()) {
                    DropdownMenuItem(text = { Text(stringResource(R.string.copy)) }, onClick = {
                        clipboard.setText(AnnotatedString(item.text))
                        menu = false
                    }, modifier = Modifier.testTag("menu-copy"))
                    DropdownMenuItem(text = { Text(stringResource(R.string.select_text)) }, onClick = {
                        menu = false
                        selecting = true
                    }, modifier = Modifier.testTag("menu-select"))
                }
                if (item.failed) {
                    DropdownMenuItem(text = { Text(stringResource(R.string.edit)) }, onClick = {
                        menu = false
                        store.updateOutbox(store.outbox.filterNot { it.id == item.id })
                        store.injectedImages = item.images ?: emptyList()
                        store.injected = item.text
                    }, modifier = Modifier.testTag("menu-edit"))
                    DropdownMenuItem(text = { Text(stringResource(R.string.delete), color = p.danger) }, onClick = {
                        menu = false
                        store.updateOutbox(store.outbox.filterNot { it.id == item.id })
                    }, modifier = Modifier.testTag("menu-delete"))
                }
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            when {
                item.failed -> {
                    Image(painterResource(R.drawable.cat_error), null, Modifier.size(28.dp))
                    item.error?.let { Text(it, Modifier.weight(1f, fill = false), style = ChatFont.note, color = p.secondary, maxLines = 2, textAlign = TextAlign.End) }
                    Text(
                        stringResource(R.string.retry),
                        Modifier.heightIn(min = 44.dp).clickable { model.retry(item.id, store) }.padding(horizontal = 6.dp, vertical = 12.dp).testTag("retry"),
                        style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = p.danger,
                    )
                }
                item.deliveredAt == null -> Loader(12.dp)
                else -> {
                    // On the computer; a busy agent picks it up when its turn ends.
                    val working = store.status == Status.WORKING
                    Text(stringResource(if (working) R.string.queued else R.string.sent), style = ChatFont.note, color = p.secondary)
                    // Some agents take it right away (Claude Code).
                    if (working && Catalog.shared.agent(agent, HostID.host(store.id))?.sendNow == true) {
                        Box(Modifier.heightIn(min = 44.dp).clickable { model.sendNow(store) }.testTag("send-now"), contentAlignment = Alignment.Center) {
                            Text(
                                stringResource(R.string.send_now),
                                Modifier.background(p.accent.copy(alpha = 0.12f), RoundedCornerShape(16.dp)).padding(horizontal = 12.dp, vertical = 7.dp),
                                style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = p.accent,
                            )
                        }
                    }
                }
            }
        }
    }
    if (selecting) SelectTextDialog(item.text) { selecting = false }
}

/** Photos and files sent with a message; a tap shows a photo full screen. Rows fill from the right, like a bubble. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Thumbs(names: List<String>) {
    var open by remember { mutableStateOf<String?>(null) }
    val photo = stringResource(R.string.photo)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.End), verticalArrangement = Arrangement.spacedBy(6.dp), maxItemsInEachRow = 3) {
        for (name in names) {
            val side = if (names.size == 1) 180.dp else 96.dp
            if (Uploads.isImage(name)) {
                Box(Modifier.size(side).clip(RoundedCornerShape(Radius.inner)).clickable { open = name }.semantics { contentDescription = photo }.testTag("photo")) {
                    LocalPicture(name, 480, Modifier.fillMaxSize())
                }
            } else {
                Box(Modifier.size(150.dp, 64.dp).clip(RoundedCornerShape(Radius.inner)).testTag("photo")) { FileTile(name) }
            }
        }
    }
    open?.let { name ->
        Dialog({ open = null }, DialogProperties(usePlatformDefaultWidth = false)) {
            Box(Modifier.fillMaxSize().background(Color.Black).testTag("full-picture")) {
                LocalPicture(name, 2048, Modifier.fillMaxSize(), crop = false)
                IconButton({ open = null }, Modifier.align(Alignment.TopEnd).padding(12.dp).testTag("close-picture")) {
                    Icon(Icons.Filled.Close, stringResource(R.string.close), tint = Color.White)
                }
            }
        }
    }
}
