package com.relsett.mau

import com.relsett.mau.core.AgentModel

/**
 * Finding the model a session runs among those its computer offers (the logic of
 * ios/App/SessionSettings.swift); what is typed to switch comes from the computer (`AgentSpec`).
 */
object SessionModels {
    /** What is typed for the computer's `template` (`AgentSpec.switchModel`, `effortCommand`) with `value` in its "{}". */
    fun fill(template: String, value: String): String = template.replace("{}", value)

    /** A few short names fit a segmented control; a longer list, or longer names, get a list of their own. */
    fun segmented(models: List<AgentModel>): Boolean = models.isNotEmpty() && models.size <= 4 && models.all { it.name.length <= 8 }

    /**
     * The offered model the agent runs, by the name the header shows. Codex names its slug; of Oh
     * My Pi's selector the host keeps the last part ("deepseek-v4.1-flash" for
     * "openrouter/deepseek/deepseek-v4.1-flash"), a Claude model's in Claude's words ("Opus 5.5" for
     * "anthropic/claude-opus-5-5", and for Claude Code's own "opus").
     */
    fun running(shown: String?, models: List<AgentModel>): String? {
        if (shown.isNullOrEmpty()) return null
        val last = { id: String -> id.split('/').last() }
        val lower = shown.lowercase()
        return (models.firstOrNull { it.id == shown }
            ?: models.firstOrNull { last(it.id) == shown || pretty(last(it.id)) == shown }
            ?: models.firstOrNull { lower.startsWith(it.id.lowercase() + " ") || lower == it.id.lowercase() })?.id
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
