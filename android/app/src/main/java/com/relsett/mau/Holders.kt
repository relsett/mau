package com.relsett.mau

import com.relsett.mau.core.SessionInfo

/**
 * What holds the sessions on a computer (`SessionInfo.backend`): Herdr, the Codex app, tmux
 * (ios/App/Holders.swift). Each has its own tab in the list, grouped the way it groups them itself.
 * Their names and order are the computers' (`Catalog`).
 */
object Holders {
    /** Its name on a tab and in Settings. */
    fun name(holder: String): String = Catalog.shared.holderName(holder)

    /** The holders these sessions are in, in the tabs' order. */
    fun present(sessions: List<SessionInfo>): List<String> = present(sessions, Catalog.shared.holderOrder)

    /** The same in `order`; a holder not in it comes after them, by name. */
    fun present(sessions: List<SessionInfo>, order: List<String>): List<String> {
        val found = sessions.mapTo(HashSet()) { it.backend }
        return order.filter { it in found } + (found - order.toSet()).sorted()
    }

    /**
     * The holders the list leaves out of these: none when that would be all of them (one hidden
     * while another ran, and now the only one there), so the list is never empty for it.
     */
    fun hiding(hidden: Set<String>, of: List<SessionInfo>): Set<String> =
        if (of.all { it.backend in hidden }) emptySet() else hidden
}
