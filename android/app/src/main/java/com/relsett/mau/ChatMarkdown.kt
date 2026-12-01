package com.relsett.mau

/*
 * The agent's prose as the chat draws it (ios/App/ChatMarkdown.swift): a light block renderer
 * (paragraphs, headings, lists, code, tables) over inline Markdown (bold, italic, `code`, links).
 * Only the parsing is here; ui/ChatMarkdown.kt draws it.
 */

/** A piece of a line with one look: what inline Markdown leaves of its marks. */
data class Run(
    val text: String,
    val bold: Boolean = false,
    val italic: Boolean = false,
    val code: Boolean = false,
    val strike: Boolean = false,
    /** Where it points, as written ("https://…", "/Users/me/notes.md"). */
    val link: String? = null,
)

/** A line or paragraph of inline Markdown, parsed. */
data class Inline(val runs: List<Run>) {
    /** The words as shown, without the marks. */
    val text: String get() = runs.joinToString("") { it.text }
}

data class MDBlock(
    val id: Int,
    val kind: Kind,
    /** The commands in it the agent asks you to run in the session (see `RunCommand`). */
    val run: List<String> = emptyList(),
) {
    sealed interface Kind {
        data class Text(val text: Inline) : Kind
        data class Heading(val text: Inline) : Kind
        data class Code(val text: String) : Kind
        /** A table: its header cells, then each row's cells (as many as the header). */
        data class Table(val header: List<Inline>, val rows: List<List<Inline>>) : Kind
    }

    /** A code block that is nothing but a command to run. */
    val isCommand: Boolean get() = kind is Kind.Code && run.isNotEmpty()
}

/**
 * A command the agent asks you to run in the session yourself: "! command", which Claude runs in
 * its shell mode when it comes in as a message. A template ("! <command>") is not one: it needs
 * your words first.
 */
object RunCommand {
    /** The command to send, as written ("! bin/deploy prod"); null when `code` is not one. */
    fun parse(code: String): String? {
        val s = code.trim()
        if (!s.startsWith("! ") || s.drop(2).none { !it.isWhitespace() }) return null
        // One command: a further line only where the one before goes on ("\\", "&&", "|");
        // anything else under it (the output it gives, a second command) is not sent with it.
        val lines = s.split("\n").filter { it.isNotEmpty() }
        for ((line, next) in lines.zipWithNext()) {
            val end = line.trim()
            if (!(end.endsWith("\\") || end.endsWith("&&") || end.endsWith("|")) || next.trim().startsWith("!")) return null
        }
        if (isTemplate(s)) return null
        return s
    }

    private val angle = Regex("<[^<>\\s]+>")
    private val dots = Regex("(^|[\\s/=])\\.\\.\\.($|[\\s/])")
    private val yours = Regex("\\bYOUR_[A-Z0-9_]+\\b")

    /** "<command>", "…", a lone "...", "YOUR_TOKEN": words still to fill in. A git range ("v2.3...v2.4") is not one. */
    fun isTemplate(s: String): Boolean =
        s.contains("…") || angle.containsMatchIn(s) || dots.containsMatchIn(s) || yours.containsMatchIn(s)

    /** The commands among a paragraph's `code` spans, each once. */
    fun spans(text: Inline): List<String> {
        val out = mutableListOf<String>()
        for (r in text.runs) if (r.code) parse(r.text)?.let { if (it !in out) out += it }
        return out
    }
}

object Markdown {
    private val cache = object : LinkedHashMap<String, List<MDBlock>>(64, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, List<MDBlock>>?) = size > 400
    }

    /** Parsed messages; the least used go first when it is full. */
    fun blocks(text: String): List<MDBlock> = synchronized(cache) {
        cache[text] ?: parse(text).also { cache[text] = it }
    }

    private val rule = Regex(":?-+:?")

    /** "| a | b |" lines: a table when the second is the "|---|---|" rule, else as they are. */
    private fun table(lines: List<String>): MDBlock.Kind {
        val cells = lines.map(::cells)
        if (cells.size < 2 || cells[0].isEmpty() || !cells[1].all { rule.matches(it) }) {
            return MDBlock.Kind.Code(lines.joinToString("\n"))
        }
        val width = cells[0].size
        val fit = { row: List<String> -> (row + List(maxOf(0, width - row.size)) { "" }).take(width).map(::inline) }
        return MDBlock.Kind.Table(fit(cells[0]), cells.drop(2).map(fit))
    }

    /** "| a | b \\| c |" → ["a", "b | c"]. */
    private fun cells(line: String): List<String> {
        val pipe = "\u001F"
        val out = line.replace("\\|", pipe).split("|").map { it.replace(pipe, "|").trim() }.toMutableList()
        // The pipes at either end leave an empty cell outside the table.
        if (out.firstOrNull()?.isEmpty() == true) out.removeAt(0)
        if (out.lastOrNull()?.isEmpty() == true) out.removeAt(out.size - 1)
        return out
    }

    fun parse(text: String): List<MDBlock> {
        val kinds = mutableListOf<MDBlock.Kind>()
        val para = mutableListOf<String>()
        val table = mutableListOf<String>()
        var code: MutableList<String>? = null

        fun flushPara() {
            if (para.isNotEmpty()) kinds += MDBlock.Kind.Text(inline(para.joinToString("\n")))
            para.clear()
        }
        fun flushTable() {
            if (table.isNotEmpty()) kinds += table(table.toList())
            table.clear()
        }

        for (line in text.split("\n")) {
            val trimmed = line.trim(' ', '\t')
            val c = code
            if (c != null) {
                if (trimmed.startsWith("```")) {
                    kinds += MDBlock.Kind.Code(c.joinToString("\n"))
                    code = null
                } else {
                    c += line
                }
                continue
            }
            if (trimmed.startsWith("```")) { flushPara(); flushTable(); code = mutableListOf(); continue }
            if (trimmed.startsWith("|")) { flushPara(); table += trimmed; continue }
            flushTable()
            if (trimmed.isEmpty()) { flushPara(); continue }
            // "# " to "###### ": a heading. "#123", "#!/bin/sh" or "#hashtag" stay text.
            val hashes = trimmed.takeWhile { it == '#' }.length
            if (hashes in 1..6 && trimmed.getOrNull(hashes) == ' ') {
                flushPara()
                kinds += MDBlock.Kind.Heading(inline(trimmed.drop(hashes + 1).trim()))
                continue
            }
            if (trimmed.startsWith("- ") || trimmed.startsWith("* ")) {
                val indent = line.takeWhile { it == ' ' }
                para += indent + "• " + trimmed.drop(2)
                continue
            }
            para += line
        }
        // A fence still open: the message is cut short (or still coming), and so may its command be.
        val open = code != null
        code?.let { kinds += MDBlock.Kind.Code(it.joinToString("\n")) }
        flushTable()
        flushPara()
        return kinds.mapIndexed { i, kind ->
            when {
                kind is MDBlock.Kind.Text -> MDBlock(i, kind, RunCommand.spans(kind.text))
                kind is MDBlock.Kind.Code && !(open && i == kinds.size - 1) -> MDBlock(i, kind, listOfNotNull(RunCommand.parse(kind.text)))
                else -> MDBlock(i, kind)
            }
        }
    }

    /** The text as the chat shows it, without the marks: for copying a message. */
    fun plain(text: String): String = blocks(text).joinToString("\n\n") { block ->
        when (val k = block.kind) {
            is MDBlock.Kind.Text -> k.text.text
            is MDBlock.Kind.Heading -> k.text.text
            is MDBlock.Kind.Code -> k.text
            is MDBlock.Kind.Table -> (listOf(k.header) + k.rows).joinToString("\n") { row -> row.joinToString("\t") { it.text } }
        }
    }

    /** Inline Markdown: `code`, **bold**, *italic*, ~~struck~~, [links](…) and <autolinks>; the rest as written. */
    fun inline(s: String): Inline = Inline(merge(InlineParser(s).parse(0, s.length, Run(""))))

    /** Neighbours with the same look become one run. */
    private fun merge(runs: List<Run>): List<Run> {
        val out = mutableListOf<Run>()
        for (r in runs) {
            if (r.text.isEmpty()) continue
            val last = out.lastOrNull()
            if (last != null && last.copy(text = "") == r.copy(text = "")) out[out.size - 1] = last.copy(text = last.text + r.text) else out += r
        }
        return out
    }

    /** CommonMark's inline rules, as far as an agent's messages use them. */
    private class InlineParser(val s: String) {
        fun parse(from: Int, to: Int, look: Run): List<Run> {
            val out = mutableListOf<Run>()
            val plain = StringBuilder()
            fun flush() {
                if (plain.isNotEmpty()) out += look.copy(text = plain.toString())
                plain.clear()
            }
            var i = from
            while (i < to) {
                val c = s[i]
                when {
                    c == '\\' && i + 1 < to && s[i + 1] in PUNCTUATION -> {
                        plain.append(s[i + 1])
                        i += 2
                    }
                    c == '`' -> {
                        val n = count(i, to, '`')
                        val close = closingTicks(i + n, to, n)
                        if (close < 0) {
                            plain.append(s, i, i + n)
                            i += n
                        } else {
                            flush()
                            var inner = s.substring(i + n, close).replace('\n', ' ')
                            if (inner.length > 2 && inner.startsWith(" ") && inner.endsWith(" ") && inner.isNotBlank()) inner = inner.substring(1, inner.length - 1)
                            out += look.copy(text = inner, code = true, bold = false, italic = false)
                            i = close + n
                        }
                    }
                    c == '[' && look.link == null -> {
                        val link = link(i, to)
                        if (link == null) {
                            plain.append(c)
                            i++
                        } else {
                            flush()
                            out += parse(link.textFrom, link.textTo, look.copy(link = link.url))
                            i = link.end
                        }
                    }
                    c == '<' && look.link == null -> {
                        val end = s.indexOf('>', i + 1).takeIf { it in 0 until to } ?: -1
                        val inside = if (end > 0) s.substring(i + 1, end) else ""
                        if (end > 0 && AUTOLINK.matches(inside)) {
                            flush()
                            out += look.copy(text = inside, link = if (inside.contains("://")) inside else "mailto:$inside")
                            i = end + 1
                        } else {
                            plain.append(c)
                            i++
                        }
                    }
                    c == '*' || c == '_' || (c == '~' && i + 1 < to && s[i + 1] == '~') -> {
                        val n = if (c == '~') 2 else minOf(count(i, to, c), 3)
                        val close = closing(i, to, c, n)
                        if (close < 0) {
                            val all = if (c == '~') 2 else count(i, to, c)
                            plain.append(s, i, i + all)
                            i += all
                        } else {
                            flush()
                            val inner = when {
                                c == '~' -> look.copy(strike = true)
                                n == 1 -> look.copy(italic = true)
                                n == 2 -> look.copy(bold = true)
                                else -> look.copy(bold = true, italic = true)
                            }
                            out += parse(i + n, close, inner)
                            i = close + n
                        }
                    }
                    else -> {
                        plain.append(c)
                        i++
                    }
                }
            }
            flush()
            return out
        }

        private fun count(i: Int, to: Int, c: Char): Int {
            var j = i
            while (j < to && s[j] == c) j++
            return j - i
        }

        /** The run of exactly `n` backticks that closes a code span, or -1. */
        private fun closingTicks(from: Int, to: Int, n: Int): Int {
            var j = from
            while (j < to) {
                if (s[j] == '`') {
                    val m = count(j, to, '`')
                    if (m == n) return j
                    j += m
                } else {
                    j++
                }
            }
            return -1
        }

        /**
         * Where the emphasis opened at `i` (`n` of `c`) closes, or -1. It opens before a word and
         * closes after one; "_" only between words, so snake_case stays as it is.
         */
        private fun closing(i: Int, to: Int, c: Char, n: Int): Int {
            val after = s.getOrNull(i + n)
            if (after == null || after.isWhitespace() || i + n >= to) return -1
            if (c == '_' && i > 0 && s[i - 1].isLetterOrDigit()) return -1
            var j = i + n
            while (j < to) {
                when (s[j]) {
                    '\\' -> j += 2
                    // Code spans go before emphasis: a "*" inside one closes nothing.
                    '`' -> {
                        val m = count(j, to, '`')
                        val close = closingTicks(j + m, to, m)
                        j = if (close < 0) j + m else close + m
                    }
                    c -> {
                        val m = count(j, to, c)
                        val before = s[j - 1]
                        val next = s.getOrNull(j + m)
                        val word = c == '_' && next != null && next.isLetterOrDigit()
                        if (m >= n && !before.isWhitespace() && j > i + n && !word) return j
                        j += m
                    }
                    else -> j++
                }
            }
            return -1
        }

        class Link(val textFrom: Int, val textTo: Int, val url: String, val end: Int)

        /** "[text](url)" or "[text](url "title")" at `i`. */
        private fun link(i: Int, to: Int): Link? {
            var depth = 0
            var j = i
            while (j < to) {
                when (s[j]) {
                    '\\' -> j++
                    '[' -> depth++
                    ']' -> { depth--; if (depth == 0) break }
                    '`' -> {
                        val m = count(j, to, '`')
                        val close = closingTicks(j + m, to, m)
                        if (close >= 0) j = close + m - 1 else j += m - 1
                    }
                }
                j++
            }
            if (j >= to || s.getOrNull(j + 1) != '(') return null
            val textTo = j
            var k = j + 2
            var parens = 0
            val url = StringBuilder()
            while (k < to) {
                val ch = s[k]
                if (ch == '(') parens++
                if (ch == ')') { if (parens == 0) break; parens-- }
                url.append(ch)
                k++
            }
            if (k >= to) return null
            var target = url.toString().trim()
            // A title after the address is not part of it.
            Regex("^(\\S+)\\s+[\"'(].*$", RegexOption.DOT_MATCHES_ALL).matchEntire(target)?.let { target = it.groupValues[1] }
            if (target.startsWith("<") && target.endsWith(">")) target = target.substring(1, target.length - 1)
            if (target.isEmpty()) return null
            return Link(i + 1, textTo, target, k + 1)
        }

        companion object {
            const val PUNCTUATION = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~"
            val AUTOLINK = Regex("[A-Za-z][A-Za-z0-9+.-]{1,31}://[^\\s<>]*|[^\\s@<>]+@[^\\s@<>]+\\.[^\\s@<>]+")
        }
    }
}

/**
 * A very long message shows its beginning and "Show all": laying out a whole log pasted into a
 * chat holds the main thread for seconds.
 */
object LongText {
    /** The beginning of `text` up to `limit` characters, cut at a line's end when one is near; null when it is short enough. */
    fun clip(text: String, limit: Int): String? {
        if (text.length <= limit) return null
        val head = text.substring(0, limit)
        val cut = head.lastIndexOf('\n')
        if (cut > limit / 2) return head.substring(0, cut)
        return "$head…"
    }
}

/** A diff's lines: added, removed, the rest. */
object DiffLines {
    fun isDiff(text: String): Boolean =
        text.split("\n").any { it.startsWith("+ ") || it.startsWith("- ") || (it.startsWith("+") && it.length > 1) }
}
