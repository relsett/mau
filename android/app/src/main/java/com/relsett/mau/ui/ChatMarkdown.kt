package com.relsett.mau.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.relsett.mau.DiffLines
import com.relsett.mau.Inline
import com.relsett.mau.MDBlock
import com.relsett.mau.Markdown
import kotlin.math.max
import kotlin.math.sqrt

/**
 * Chat type (ChatFont in ios/App/ChatView.swift): prose (the agent's answers, your messages) in the
 * system face; commands, paths and `code` monospaced.
 */
object ChatFont {
    val text = TextStyle(fontSize = 16.sp, lineHeight = 23.sp)
    val heading = TextStyle(fontSize = 17.sp, lineHeight = 23.sp, fontWeight = FontWeight.SemiBold)
    /** Small words around the messages: notes, "Working…", a subagent's name. */
    val note = TextStyle(fontSize = 13.sp, lineHeight = 18.sp)
    /** Commands and code. */
    val small = TextStyle(fontSize = 13.sp, lineHeight = 18.sp, fontFamily = FontFamily.Monospace)
    val code = TextStyle(fontSize = 14.sp, lineHeight = 20.sp, fontFamily = FontFamily.Monospace)
    val caption = TextStyle(fontSize = 12.sp, lineHeight = 16.sp, fontFamily = FontFamily.Monospace)
}

/** Where a tapped link goes: the chat's `SafeLinks` asks first. */
val LocalLinkHandler = staticCompositionLocalOf<(String) -> Unit> { {} }

/** A parsed line with its marks as styles; links go to `LocalLinkHandler`. */
fun Inline.annotated(p: Palette, onLink: (String) -> Unit): AnnotatedString = buildAnnotatedString {
    for (r in runs) {
        val style = SpanStyle(
            fontWeight = if (r.bold) FontWeight.SemiBold else null,
            fontStyle = if (r.italic) FontStyle.Italic else null,
            textDecoration = if (r.strike) TextDecoration.LineThrough else null,
            // `code` sits on a faint plate: the text is monospaced already, and blue is for what you can press.
            fontFamily = if (r.code) FontFamily.Monospace else null,
            background = if (r.code) p.secondary.copy(alpha = 0.14f) else Color.Unspecified,
            fontSize = if (r.code) 14.sp else androidx.compose.ui.unit.TextUnit.Unspecified,
        )
        val link = r.link
        if (link != null) {
            withLink(LinkAnnotation.Clickable(link, TextLinkStyles(SpanStyle(color = p.accent))) { onLink(link) }) {
                withStyle(style) { append(r.text) }
            }
        } else {
            withStyle(style) { append(r.text) }
        }
    }
}

/** The agent's prose: Markdown blocks, with ▶ buttons for the commands it asks you to run (`run`; null: none). */
@Composable
fun MarkdownView(text: String, run: RunCommands? = null, modifier: Modifier = Modifier) {
    val blocks = remember(text) { Markdown.blocks(text) }
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        for (block in blocks) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                // A block that is only a command to run is its ▶ button: the same command above it again said nothing more.
                if (run == null || !block.isCommand) MDBlockView(block)
                if (run != null) for (c in block.run) RunButton(c, run)
            }
        }
    }
}

@Composable
private fun MDBlockView(block: MDBlock) {
    val p = LocalPalette.current
    val onLink = LocalLinkHandler.current
    when (val k = block.kind) {
        is MDBlock.Kind.Text -> Text(k.text.annotated(p, onLink), style = ChatFont.text, color = p.text)
        is MDBlock.Kind.Heading -> Text(k.text.annotated(p, onLink), style = ChatFont.heading, color = p.text)
        is MDBlock.Kind.Code -> CodeBlock(k.text, ChatFont.small)
        is MDBlock.Kind.Table -> MarkdownTable(k.header, k.rows)
    }
}

/** Code on its plate. Long lines wrap: the chat moves only up and down. */
@Composable
fun CodeBlock(text: String, style: TextStyle = ChatFont.code, tint: Color? = null, modifier: Modifier = Modifier) {
    val p = LocalPalette.current
    Text(
        text,
        modifier.fillMaxWidth().background(p.sunken, RoundedCornerShape(Radius.inner)).padding(10.dp),
        style = style,
        color = tint ?: p.text,
    )
}

/** A command or a small diff: "+ " lines green, "- " lines red. */
@Composable
fun DiffAware(text: String) {
    if (DiffLines.isDiff(text)) {
        val p = LocalPalette.current
        DiffLinesView(text, Modifier.background(p.sunken, RoundedCornerShape(Radius.inner)).padding(10.dp))
    } else {
        CodeBlock(text, ChatFont.caption)
    }
}

/** A diff's lines in their colours: added green, removed red, the rest quiet. */
@Composable
fun DiffLinesView(text: String, modifier: Modifier = Modifier, style: TextStyle = ChatFont.caption) {
    val p = LocalPalette.current
    val diff = DiffLines.isDiff(text)
    val annotated = remember(text, p) {
        buildAnnotatedString {
            text.split("\n").forEachIndexed { i, line ->
                if (i > 0) append("\n")
                withStyle(SpanStyle(color = lineColor(line, diff, p))) { append(line) }
            }
        }
    }
    Text(annotated, modifier.fillMaxWidth(), style = style)
}

/** A line's colour: in a diff added green, removed red, the rest quiet; else `plain`. */
fun lineColor(line: String, diff: Boolean, p: Palette, plain: Color = p.text): Color = when {
    !diff -> plain
    line.startsWith("+") -> p.added
    line.startsWith("-") -> p.danger
    else -> p.secondary
}

/**
 * A Markdown table that fits the phone: up to three columns side by side, each as wide as its
 * words need; wider tables become one small card per row, the first cell its title.
 */
@Composable
fun MarkdownTable(header: List<Inline>, rows: List<List<Inline>>) {
    val p = LocalPalette.current
    val onLink = LocalLinkHandler.current
    if (header.size <= 3) {
        val shares = remember(header, rows) { shares(header, rows) }
        Column(Modifier.fillMaxWidth()) {
            Row(Modifier.padding(bottom = 6.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                header.forEachIndexed { i, h ->
                    Text(h.annotated(p, onLink), Modifier.weight(shares[i]), style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = p.secondary)
                }
            }
            for (row in rows) {
                HorizontalDivider(color = p.sunken)
                Row(Modifier.padding(vertical = 7.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    row.forEachIndexed { i, cell ->
                        Text(
                            cell.annotated(p, onLink),
                            Modifier.weight(shares[i]),
                            style = TextStyle(fontSize = 15.sp, lineHeight = 20.sp),
                            fontWeight = if (i == 0 && header.size > 1) FontWeight.Medium else null,
                            color = p.text,
                        )
                    }
                }
            }
        }
    } else {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (row in rows) {
                Column(
                    Modifier.fillMaxWidth().background(p.sunken, RoundedCornerShape(Radius.inner)).padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(row[0].annotated(p, onLink), style = TextStyle(fontSize = 15.sp), fontWeight = FontWeight.SemiBold, color = p.text)
                    for (i in 1 until header.size) {
                        if (row[i].text.isEmpty()) continue
                        Text(
                            buildAnnotatedString {
                                withStyle(SpanStyle(color = p.secondary)) { append(header[i].text) }
                                append("  ")
                                append(row[i].annotated(p, onLink))
                            },
                            style = TextStyle(fontSize = 15.sp, lineHeight = 20.sp),
                            color = p.text,
                        )
                    }
                }
            }
        }
    }
}

/** Each column's part of the width: by its longest cell, softened so a short column still gets room and a long one does not take it all. */
fun shares(header: List<Inline>, rows: List<List<Inline>>): List<Float> {
    val longest = header.indices.map { i -> (listOf(header[i]) + rows.map { it[i] }).maxOf { it.text.length }.toFloat() }
    val soft = longest.map { sqrt(max(4f, it)) }
    val total = soft.sum()
    return soft.map { it / total }
}
