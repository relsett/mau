package com.relsett.mau.ui

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.relsett.mau.R
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Mau's own license and the third-party notices (ios/App/LicensesView.swift): the Android
 * libraries' (assets/ANDROID_NOTICES), then the repository's THIRD_PARTY_NOTICES (the core's Rust
 * crates, bundled at build time). Some hundreds of KB, so shown in lazily built pieces.
 */
@Composable
fun LicensesScreen(back: () -> Unit) {
    val context = LocalContext.current
    var blocks by remember { mutableStateOf<List<Notices.Block>?>(null) }
    LaunchedEffect(Unit) { blocks = withContext(Dispatchers.IO) { Notices.load(context) } }
    Column(Modifier.fillMaxSize().testTag("licenses")) {
        TopBar(stringResource(R.string.licenses), back)
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp)) {
            item {
                Column(Modifier.padding(vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(stringResource(R.string.license_note), style = MaterialTheme.typography.bodyMedium)
                    TextButton({ Outside.open(context, Notices.AGPL) }, contentPadding = PaddingValues(0.dp)) { Text("GNU AGPL v3") }
                    TextButton({ Outside.open(context, Notices.SOURCE) }, Modifier.testTag("licenses-source"), contentPadding = PaddingValues(0.dp)) {
                        Text(stringResource(R.string.source_code))
                    }
                    Text(stringResource(R.string.third_party), Modifier.padding(top = 14.dp), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                }
            }
            val list = blocks
            if (list == null) {
                item { Box(Modifier.fillMaxWidth().padding(top = 24.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() } }
            } else {
                items(list) { b ->
                    if (b.text == null) {
                        HorizontalDivider(Modifier.padding(vertical = 6.dp))
                    } else {
                        SelectionContainer { Text(b.text, fontFamily = FontFamily.Monospace, fontSize = 10.sp, lineHeight = 13.sp) }
                    }
                }
            }
        }
    }
}

/** The bundled notices, in pieces. */
object Notices {
    const val SOURCE = "https://github.com/relsett/mau"
    const val AGPL = "https://www.gnu.org/licenses/agpl-3.0.html"

    /** `text` null: a rule line of the file (==== or ----), drawn as a divider. */
    data class Block(val text: String?)

    fun load(context: Context): List<Block> {
        val text = listOf("ANDROID_NOTICES", "THIRD_PARTY_NOTICES").mapNotNull { name ->
            runCatching { context.assets.open(name).use { it.readBytes().toString(Charsets.UTF_8) } }.getOrNull()
        }
        if (text.isEmpty()) return listOf(Block("THIRD_PARTY_NOTICES is missing from this build."))
        return blocks(text.joinToString("\n\n" + "=".repeat(78) + "\n\n"))
    }

    /** Runs of about 40 lines, cut at a blank line where one comes soon enough, and a divider for each rule line. */
    fun blocks(text: String, linesPerBlock: Int = 40): List<Block> {
        val blocks = mutableListOf<Block>()
        val lines = mutableListOf<String>()
        // `trim`: next to a divider, whose padding is gap enough. Between two pieces a trailing blank line stays.
        fun flush(trim: Boolean) {
            if (trim) {
                while (lines.firstOrNull()?.isBlank() == true) lines.removeAt(0)
                while (lines.lastOrNull()?.isBlank() == true) lines.removeAt(lines.lastIndex)
            }
            if (lines.isNotEmpty()) blocks += Block(lines.joinToString("\n"))
            lines.clear()
        }
        for (line in text.split('\n')) {
            val first = line.firstOrNull()
            if (line.length >= 20 && (first == '=' || first == '-') && line.all { it == first }) {
                flush(trim = true)
                blocks += Block(null)
            } else {
                lines += line
                if (lines.size >= linesPerBlock && (line.isBlank() || lines.size >= linesPerBlock * 3)) flush(trim = false)
            }
        }
        flush(trim = true)
        return blocks
    }
}
