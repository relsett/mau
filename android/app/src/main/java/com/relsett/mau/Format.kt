package com.relsett.mau

import com.relsett.mau.core.SessionInfo

/** Small presentation helpers shared by the screens (ios/App/Format.swift). */
object Format {
    /**
     * Agent titles carry a status glyph in front ("✳ Fix login", "⠂ Fix login"); the row already
     * shows status, so anything before the first letter or digit goes.
     */
    fun title(raw: String): String {
        val s = raw.dropWhile { !it.isLetterOrDigit() }.trim()
        return s.ifEmpty { raw.trim() }
    }

    fun folder(path: String): String {
        val name = path.trimEnd('/').substringAfterLast('/')
        return name.ifEmpty { path }
    }

    fun agent(raw: String): String = when (raw.lowercase()) {
        "claude" -> "Claude"
        "codex" -> "Codex"
        "omp" -> "Oh My Pi"
        else -> raw.replaceFirstChar { it.uppercase() }
    }
}

/** What the list sorts by: the last message, else the last output. */
val SessionInfo.sortMs: Long get() = if (lastMessageMs > 0) lastMessageMs else activityMs
