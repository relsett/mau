package com.relsett.mau.ui

import android.icu.text.CompactDecimalFormat
import android.icu.text.DateFormat
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.relsett.mau.Catalog
import com.relsett.mau.Format
import com.relsett.mau.R
import com.relsett.mau.core.AgentUsage
import com.relsett.mau.core.Limit
import java.util.Calendar
import java.util.Date
import java.util.Locale

// The accounts' limits (ios/App/UsageViews.swift). Whatever the computer sends is drawn, in its order.

/** What the computer calls it, else the agent's own name. */
val AgentUsage.title: String get() = name?.let(Catalog.shared::word) ?: Format.agent(agent)

/** The limit that runs out first. */
val AgentUsage.tightest: Limit? get() = limits.maxByOrNull { it.usedPct }

/** "Gemini · Week", "5 hours". */
val Limit.title: String get() = listOfNotNull(scope, name?.let(Catalog.shared::word) ?: label).joinToString(" · ")

val Limit.leftPct: Double get() = 100 - usedPct.coerceIn(0.0, 100.0)

/** "39%", or as the computer says it: "$6". */
val Limit.leftText: String get() = left ?: "${Math.round(leftPct)}%"

private fun usageColor(used: Double, p: Palette): Color = when {
    used >= 90 -> p.danger
    used >= 75 -> p.attention
    else -> p.accent
}

/**
 * What is left of each account at the top of the sessions list, by the limit that runs out
 * first: "Claude 39%  Codex 12%". More than fits scrolls sideways. A tap opens them all.
 */
@Composable
fun LimitsLine(usage: List<AgentUsage>, open: () -> Unit) {
    val p = LocalPalette.current
    val said = stringResource(R.string.list_limits) + ": " + usage.mapNotNull { u -> u.tightest?.let { "${u.title} ${it.leftText}" } }.joinToString(", ")
    Row(
        Modifier.fillMaxWidth().clickable(onClick = open).testTag("usage").semantics(mergeDescendants = true) { contentDescription = said }
            .horizontalScroll(rememberScrollState()).heightIn(min = 48.dp).padding(horizontal = 20.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        for (u in usage) {
            val l = u.tightest ?: continue
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                LeftRing(l.leftPct, usageColor(l.usedPct, p))
                Text(u.title, style = MaterialTheme.typography.bodySmall, color = p.secondary, maxLines = 1)
                Text(l.leftText, style = MaterialTheme.typography.bodySmall, fontWeight = FontWeight.SemiBold, color = p.text, maxLines = 1)
            }
        }
    }
}

/** Every limit of every account, when it resets, and what the computer counts beside them. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LimitsSheet(usage: List<AgentUsage>, dismiss: () -> Unit) {
    val p = LocalPalette.current
    val locale = LocalConfiguration.current.locales[0]
    ModalBottomSheet(dismiss, sheetState = rememberModalBottomSheetState(), containerColor = p.page, modifier = Modifier.testTag("limits")) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 16.dp).navigationBarsPadding(),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(stringResource(R.string.list_limits), Modifier.align(Alignment.CenterHorizontally), style = ChatFont.heading, color = p.text)
            for (u in usage) Surface(Modifier.fillMaxWidth(), shape = RoundedCornerShape(Radius.card), color = p.surface) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    Text(u.title, style = ChatFont.text, fontWeight = FontWeight.SemiBold, color = p.text)
                    for (l in u.limits) LimitRow(l, locale)
                    for (c in u.counts) Row {
                        Text(Catalog.shared.word(c.name), Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, color = p.secondary)
                        Text(compact(c.value.toLong(), locale), style = MaterialTheme.typography.bodyMedium, color = p.secondary)
                    }
                }
            }
        }
    }
}

@Composable
private fun LimitRow(l: Limit, locale: Locale) {
    val p = LocalPalette.current
    Column(Modifier.semantics(mergeDescendants = true) {}.testTag("limit"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(l.title, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, color = p.text)
            if (l.resetsMs > 0) {
                Text(stringResource(R.string.list_resets, resetsAt(l.resetsMs, locale)), style = MaterialTheme.typography.bodySmall, color = p.secondary)
            }
            Text(l.leftText, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold, color = p.text)
        }
        LinearProgressIndicator(
            { (l.leftPct / 100).toFloat() }, Modifier.fillMaxWidth(), color = usageColor(l.usedPct, p), trackColor = p.sunken, drawStopIndicator = {},
        )
    }
}

/** "5.2M", "1,1 млрд". */
private fun compact(n: Long, locale: Locale): String =
    CompactDecimalFormat.getInstance(locale, CompactDecimalFormat.CompactStyle.SHORT).apply { maximumSignificantDigits = 2 }.format(n)

/** "14:00" today, "Fri 01:00" later. */
private fun resetsAt(ms: Long, locale: Locale): String {
    val then = Calendar.getInstance().apply { timeInMillis = ms }
    val today = Calendar.getInstance()
    val sameDay = then.get(Calendar.YEAR) == today.get(Calendar.YEAR) && then.get(Calendar.DAY_OF_YEAR) == today.get(Calendar.DAY_OF_YEAR)
    return DateFormat.getInstanceForSkeleton(if (sameDay) "jmm" else "EEEjmm", locale).format(Date(ms))
}

/** How much is left, as a small ring: whole at 100%, starting at the top. */
@Composable
private fun LeftRing(left: Double, color: Color) {
    val track = LocalPalette.current.text.copy(alpha = 0.15f)
    Canvas(Modifier.size(14.dp)) {
        val width = 2.dp.toPx()
        val inset = Offset(width / 2, width / 2)
        val ring = Size(size.width - width, size.height - width)
        drawArc(track, 0f, 360f, useCenter = false, topLeft = inset, size = ring, style = Stroke(width))
        drawArc(color, -90f, 360f * (left.coerceIn(2.0, 100.0) / 100).toFloat(), useCenter = false, topLeft = inset, size = ring, style = Stroke(width, cap = StrokeCap.Round))
    }
}
