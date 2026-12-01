package com.relsett.mau.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.relsett.mau.AppModel
import com.relsett.mau.R

/** The command that installs the host (GuideView.installCommand on iOS). */
const val INSTALL_COMMAND = "curl --proto '=https' --tlsv1.2 -fsSL https://github.com/relsett/mau/releases/latest/download/install.sh | sh"

/**
 * The first launch, before pairing (ios/App/GuideView.swift): what Mau is, the host to install,
 * the code to scan. Three pages, one action each. From Settings (`inSettings`) it only shows, and
 * closes.
 */
@Composable
fun GuideScreen(model: AppModel, inSettings: Boolean, close: () -> Unit) {
    var page by remember { mutableIntStateOf(0) }
    var copied by remember { mutableStateOf(false) }
    val context = LocalContext.current
    val p = LocalPalette.current
    val next = { page = minOf(page + 1, 2) }
    val leave = { if (inSettings) close() else model.closeGuide() }
    BackHandler(enabled = page > 0) { page-- }

    Column(Modifier.fillMaxSize().background(p.page).safeDrawingPadding().padding(horizontal = 24.dp).padding(top = 8.dp, bottom = 16.dp).testTag("guide")) {
        Box(Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
            Row(Modifier.align(Alignment.Center), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (i in 0 until 3) {
                    Box(
                        Modifier.animateContentSize().height(6.dp).width(if (i == page) 22.dp else 6.dp).background(
                            if (i == page) p.accent else p.text.copy(alpha = if (i < page) 0.35f else 0.15f),
                            CircleShape,
                        ),
                    )
                }
            }
            if (inSettings) {
                TextButton(close, Modifier.align(Alignment.CenterEnd).testTag("guide-close")) { Text(stringResource(R.string.close)) }
            } else {
                TextButton({ model.closeGuide() }, Modifier.align(Alignment.CenterEnd).testTag("guide-skip")) { Text(stringResource(R.string.skip)) }
            }
        }
        when (page) {
            0 -> GuidePage(stringResource(R.string.guide_title_1), stringResource(R.string.guide_line_1), picture = {
                CatImage(Cat.Hello, 170.dp)
            }) {
                Primary(stringResource(R.string.continue_), "guide-next", next)
                Demo(model, inSettings)
            }
            1 -> GuidePage(stringResource(R.string.guide_title_2), stringResource(R.string.guide_line_2), pictureFirst = false, picture = {
                Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    SelectionContainer {
                        Text(
                            INSTALL_COMMAND,
                            Modifier.fillMaxWidth().background(p.surface, RoundedCornerShape(Radius.inner)).padding(14.dp).testTag("guide-command"),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 13.sp,
                        )
                    }
                    Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        OutlinedButton({
                            Outside.copy(context, INSTALL_COMMAND)
                            copied = true
                        }, Modifier.weight(1f).fillMaxHeight().heightIn(min = 44.dp).testTag("guide-copy"), contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp)) {
                            if (copied) Icon(Icons.Filled.Check, null, Modifier.size(18.dp).padding(end = 4.dp))
                            Text(stringResource(R.string.guide_copy), textAlign = TextAlign.Center)
                        }
                        // A message to the computer the command is for.
                        OutlinedButton(
                            { Outside.shareText(context, INSTALL_COMMAND) },
                            Modifier.weight(1.4f).fillMaxHeight().heightIn(min = 44.dp).testTag("guide-share"),
                            contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                        ) {
                            Text(stringResource(R.string.send_to_computer), textAlign = TextAlign.Center)
                        }
                    }
                }
            }) {
                Primary(stringResource(R.string.continue_), "guide-next", next)
                Quiet()
            }
            else -> GuidePage(stringResource(R.string.scan_title), stringResource(R.string.guide_line_3), picture = {
                Viewfinder()
            }) {
                if (inSettings) {
                    Primary(stringResource(R.string.done), "guide-done", close)
                    Quiet()
                } else {
                    Primary(stringResource(R.string.scan_qr), "guide-scan") { model.closeGuide(scan = true) }
                    Demo(model, inSettings)
                }
            }
        }
    }
    // Leaving by the system's back on the first page closes it, as Skip does.
    BackHandler(enabled = page == 0) { leave() }
}

/** The demo, a look without a computer: on the first page too. Not over the sessions. */
@Composable
private fun Demo(model: AppModel, inSettings: Boolean) {
    if (inSettings) {
        Quiet()
    } else {
        TextButton({
            model.closeGuide()
            model.startDemo()
        }, Modifier.heightIn(min = 44.dp).testTag("guide-demo")) { Text(stringResource(R.string.try_demo)) }
    }
}

/** A code's viewfinder: four corners in the accent (the symbol iOS draws there). */
@Composable
private fun Viewfinder() {
    val accent = LocalPalette.current.accent
    Canvas(Modifier.size(110.dp)) {
        val w = size.width
        val arm = w * 0.28f
        val stroke = Stroke(width = w * 0.05f, cap = StrokeCap.Round)
        for ((x, y) in listOf(0f to 0f, w to 0f, 0f to w, w to w)) {
            val dx = if (x == 0f) arm else -arm
            val dy = if (y == 0f) arm else -arm
            val path = Path().apply {
                moveTo(x + dx, y)
                lineTo(x, y)
                lineTo(x, y + dy)
            }
            drawPath(path, accent, style = stroke)
        }
        val dot = w * 0.12f
        for ((cx, cy) in listOf(0.38f to 0.38f, 0.62f to 0.38f, 0.38f to 0.62f)) {
            drawRoundRect(accent, topLeft = Offset(w * cx - dot / 2, w * cy - dot / 2), size = Size(dot, dot), cornerRadius = CornerRadius(dot / 4))
        }
    }
}

/** The room a quiet link takes, so the pages' buttons stay in one place. */
@Composable
private fun Quiet() = Spacer(Modifier.height(44.dp))

@Composable
private fun Primary(title: String, tag: String, action: () -> Unit) {
    Button(action, Modifier.fillMaxWidth().heightIn(min = 56.dp).testTag(tag)) { Text(title, style = MaterialTheme.typography.titleMedium) }
}

@Composable
private fun ColumnScope.GuidePage(
    title: String,
    line: String,
    pictureFirst: Boolean = true,
    picture: @Composable () -> Unit,
    actions: @Composable ColumnScope.() -> Unit,
) {
    // As tall as the room at least, so the spacers centre it; taller (big type), it scrolls.
    BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
    Column(Modifier.verticalScroll(rememberScrollState()).heightIn(min = maxHeight).fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        Spacer(Modifier.height(16.dp).weight(1f))
        if (pictureFirst) {
            // One height for every page's picture: the titles stay in one place.
            Box(Modifier.height(170.dp), contentAlignment = Alignment.Center) { picture() }
            Spacer(Modifier.height(32.dp))
        }
        Text(title, style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.Bold, textAlign = TextAlign.Center)
        Text(line, Modifier.padding(top = 8.dp), color = LocalPalette.current.secondary, textAlign = TextAlign.Center)
        if (!pictureFirst) Box(Modifier.padding(top = 24.dp)) { picture() }
        Spacer(Modifier.height(16.dp).weight(1f))
    }
    }
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp), content = actions)
}
