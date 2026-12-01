package com.relsett.mau

import com.relsett.mau.core.AgentUsage
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.decodeSessions
import com.relsett.mau.core.encodeSessions
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * The computers' sessions (ios/App/SessionList.swift): the list as the screens show it, newest
 * first. What you have read, the per-session stores and the list held still while scrolled come
 * with the list and session screens.
 */
class SessionList {
    private val _sessions = MutableStateFlow<List<SessionInfo>>(emptyList())
    val sessions: StateFlow<List<SessionInfo>> = _sessions
    /** A list is there (from the computer, or the cache from last time). */
    private val _loaded = MutableStateFlow(false)
    val loaded: StateFlow<Boolean> = _loaded
    /** The list came from the computer since the last return to the app (not just the cache). */
    var fresh = false
    /** Subscription limits per agent account. */
    val usage = MutableStateFlow<List<AgentUsage>>(emptyList())

    /** Where the primary's data lives; null in the demo (nothing is kept). */
    var storage: MacStorage? = null
        private set

    /** Switches to another computer's data (null: none): the list starts over. */
    fun use(storage: MacStorage?) {
        _sessions.value = emptyList()
        usage.value = emptyList()
        _loaded.value = false
        fresh = false
        this.storage = storage
        storage?.sessions?.let { data -> runCatching { decodeSessions(data) }.getOrNull()?.let(::set) }
    }

    fun info(id: String): SessionInfo? = _sessions.value.firstOrNull { it.id == id }

    /**
     * The merged list of every computer. The primary's part is kept for the next launch (the
     * others keep their own, `ExtraHost.didList`).
     */
    fun didList(list: List<SessionInfo>) {
        fresh = true
        set(list)
        val primary = list.filter { HostID.host(it.id) == null }
        storage?.sessions = if (primary.isEmpty()) null else encodeSessions(primary)
    }

    fun remove(id: String) {
        _sessions.value = _sessions.value.filterNot { it.id == id }
    }

    /** Newest message first. */
    fun set(list: List<SessionInfo>) {
        _sessions.value = list.sortedByDescending { it.sortMs }
        _loaded.value = true
    }

    /** Sessions of one Herdr space, or of one folder outside Herdr, under its name. */
    data class Group(val key: String, val name: String, val space: String?, val order: UInt, val sessions: List<SessionInfo>)

    companion object {
        /**
         * Sessions by their Herdr space, in Herdr's sidebar order (the primary's spaces first);
         * tmux sessions by folder after them, in the order of their latest news.
         */
        fun groups(list: List<SessionInfo>): List<Group> {
            val out = LinkedHashMap<String, Group>()
            // The list comes newest first, so first seen is the order outside Herdr.
            for (s in list) {
                // Spaces and folders are each computer's own: "w1" on two of them are two groups.
                val host = HostID.host(s.id)?.let { "$it/" } ?: ""
                val cwd = if (s.cwd.length > 1 && s.cwd.endsWith("/")) s.cwd.dropLast(1) else s.cwd
                val key = host + (s.space?.let { "space:$it" } ?: "folder:$cwd")
                val g = out[key]
                out[key] = g?.copy(sessions = g.sessions + s)
                    ?: Group(key, s.group.ifEmpty { Format.folder(s.cwd) }, s.space, if (s.space == null) 0u else s.spaceOrder, listOf(s))
            }
            val all = out.values.toList()
            val onPrimary = { g: Group -> if (HostID.host(g.sessions[0].id) == null) 0 else 1 }
            val spaces = all.filter { it.space != null }.sortedWith(compareBy(onPrimary, Group::order))
            return spaces + all.filter { it.space == null }
        }
    }
}
