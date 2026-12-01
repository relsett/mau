package com.relsett.mau

import java.net.URI

/**
 * Links in what agents write open only once you have seen where they go (ios/App/SafeLinks.swift):
 * a web or mail link asks first, naming its host; any other scheme (another app's) is never
 * opened from here, only offered to copy. A link to a file on the computer opens the file.
 */
object SafeLinks {
    fun scheme(url: String): String = url.substringBefore(':', "").lowercase()

    fun opens(url: String): Boolean = scheme(url) in setOf("http", "https", "mailto")

    /** The host of a web link, the address of a mail link. */
    fun destination(url: String): String {
        if (scheme(url) == "mailto") return url.substring("mailto:".length).substringBefore('?')
        return runCatching { URI(url).host }.getOrNull() ?: url
    }

    /** The file a link in an agent's message points at (`AgentFiles.target`); null for web links, mail and anchors. */
    fun fileTarget(raw: String): String? = AgentFiles.target(raw)
}
