package com.relsett.mau

import com.relsett.mau.core.AgentModel

/**
 * Switching a session's model, mode and effort mid-session (the logic of ios/App/SessionSettings.swift):
 * Claude's four by `/model`, Codex's list by `/model <slug>`, Oh My Pi's catalog by `/switch`.
 */
object SessionModels {
    /** Claude's models, as `/model` takes them. */
    val claude = listOf("fable", "opus", "sonnet", "haiku")

    /** Claude Code's permission modes, in its Shift+Tab order. */
    val modes = listOf("default", "acceptEdits", "plan", "auto")

    val efforts = listOf("low", "medium", "high", "max")

    /** "opus" for "Opus 5.5", "fable" for "Fable 5.2". */
    fun claudeModel(shown: String?): String? {
        val m = shown?.lowercase() ?: ""
        return claude.firstOrNull { m.startsWith(it) }
    }

    /** Codex sets it through `/model` (the model stays as it is), Claude and Oh My Pi have `/effort`. */
    fun effortCommand(agent: String, level: String): String =
        if (agent == "codex") "/model --reasoning=$level" else "/effort $level"

    /** Codex's `/model` takes a model by name (without one it opens a menu); Oh My Pi's `/switch` (its `/model` always opens the menu). */
    fun switchCommand(agent: String, id: String): String = if (agent == "omp") "/switch $id" else "/model $id"

    /**
     * The offered model the agent runs, by the name the header shows. Codex names its slug; of Oh
     * My Pi's selector the host keeps the last part ("deepseek-v4.1-flash" for
     * "openrouter/deepseek/deepseek-v4.1-flash"), a Claude model's in Claude's words ("Opus 5.5").
     */
    fun running(shown: String?, models: List<AgentModel>): String? {
        if (shown.isNullOrEmpty()) return null
        val last = { id: String -> id.split('/').last() }
        return (models.firstOrNull { it.id == shown } ?: models.firstOrNull { last(it.id) == shown || pretty(last(it.id)) == shown })?.id
    }

    /** The host's `pretty_model`: "claude-opus-5-5" is "Opus 5.5", other names stay. */
    fun pretty(id: String): String {
        if (!id.startsWith("claude-")) return id
        val parts = id.removePrefix("claude-").split('-').filterNot { it.length == 8 && it.all(Char::isDigit) }.toMutableList()
        if (parts.isEmpty()) return id
        val family = parts.removeAt(0)
        val version = parts.takeWhile { it.isNotEmpty() && it.all { c -> c in '0'..'9' } }
        val name = family.replaceFirstChar { it.uppercase() }
        return if (version.isEmpty()) name else name + " " + version.joinToString(".")
    }

    /** A name that is only a name, as the host checks one to start with: it is typed into the agent's composer. */
    fun plain(id: String): Boolean =
        id.isNotEmpty() && !id.startsWith("-") && id.all { (it.code < 128 && it.isLetterOrDigit()) || it in "-._/~:" }
}
