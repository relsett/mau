package com.relsett.mau

/** What the composer and the question card decide (the logic of ios/App/SessionView.swift). */
object Composing {
    /** The agent's usual commands, when its computer can't list them (offline, the demo). */
    fun slashCommands(agent: String): List<String> = when (agent.lowercase()) {
        "codex" -> listOf("/new", "/compact", "/model", "/status", "/review", "/init", "/approvals")
        else -> listOf("/clear", "/compact", "/model", "/resume", "/cost", "/context", "/review", "/init")
    }

    /** The word being completed: the whole text while it is a "/command", or the last word while it starts with "@". */
    fun word(text: String): String? {
        if (text.startsWith("/") && text.none { it.isWhitespace() }) return text
        if (text.isEmpty() || text.last().isWhitespace()) return null
        val last = text.split(Regex("\\s+")).lastOrNull { it.isNotEmpty() } ?: return null
        return last.takeIf { it.startsWith("@") }
    }

    /** The text with the picked suggestion in place of the word, ready for more. */
    fun accept(text: String, insert: String): String {
        val w = word(text) ?: return text
        val at = text.lastIndexOf(w)
        return text.substring(0, at) + insert + " " + text.substring(at + w.length)
    }

    /** What Send sends: the text without the empty lines at its end. Null when there is nothing to send. */
    fun message(text: String, attached: Int): String? {
        val t = text.trimEnd('\n', '\r')
        return if (t.isBlank() && attached == 0) null else t
    }

    /** "No", "No, and tell Claude what to do differently": said in red, not a filled button. */
    fun refuses(label: String): Boolean = Regex("^no\\b").containsMatchIn(label.lowercase())

    /** "No, and tell Claude what to do differently": it waits for your words. */
    fun asksForWords(label: String): Boolean {
        val l = label.lowercase()
        return l.contains("tell ") && (l.contains("differently") || l.contains("what to do"))
    }

    private val keyHint = Regex("\\s*\\((esc|tab|shift\\+tab|ctrl\\+\\w+)\\)\\s*$", RegexOption.IGNORE_CASE)

    /** The terminal's key hints ("(esc)", "(shift+tab)") mean nothing on the phone. */
    fun plain(label: String): String = label.replace(keyHint, "")

    /** Diff and command lines without their indentation, so the gist fits. */
    fun compact(s: String): String = s.split("\n").joinToString("\n") { line ->
        var l = line
        var sign = ""
        if (l.length >= 2 && (l[0] == '+' || l[0] == '-') && l[1] == ' ') {
            sign = "${l[0]} "
            l = l.drop(2)
        }
        sign + l.trim(' ', '\t')
    }
}
