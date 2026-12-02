package com.relsett.mau

import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.decodeSessions
import com.relsett.mau.core.encodeSessions
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * A computer paired besides the primary one (ios/App/Hosts.swift): its link, its name, and its
 * sessions as it last listed them (kept, so they show while it is away). Its sessions reach the
 * screens with ids qualified by `HostID`; the primary's come as they are.
 */
class ExtraHost(
    ticket: String,
    name: String,
    val connection: Connection,
    /** Its cache: the list as last seen. Null in the demo and for a test's host. */
    val storage: MacStorage?,
) {
    /** 16 hex digits of its endpoint id: what `HostID` puts in front of its sessions' ids. */
    val host: String = Tickets.host(ticket) ?: ""

    var ticket: String = ticket
        private set

    private val _name = MutableStateFlow(name)
    val name: StateFlow<String> = _name

    /** What it listed last, its own ids. */
    var sessions: List<SessionInfo> = storage?.sessions?.let { runCatching { decodeSessions(it) }.getOrNull() } ?: emptyList()
        private set

    /** Its sessions as the screens know them: ids qualified, and grouped under its name. */
    val listed: List<SessionInfo>
        get() = sessions.map { s ->
            val group = s.group.ifEmpty { Format.folder(s.cwd) }
            s.copy(id = HostID.qualify(s.id, host), group = "${_name.value} · $group")
        }

    fun rename(name: String) {
        _name.value = name
    }

    /** A new list from it, kept for the next launch. */
    fun didList(list: List<SessionInfo>) {
        sessions = list
        storage?.sessions = if (list.isEmpty()) null else encodeSessions(list)
    }

    fun connect(ticket: String) {
        this.ticket = ticket
        connection.connect(ticket)
    }

    /** Takes a new ticket (moved to another relay) without connecting again. */
    fun moved(ticket: String) {
        this.ticket = ticket
    }

    /** Lets it go: the link, its keys, its cache. */
    fun forget() {
        connection.disconnect()
        connection.forgetIdentity()
        connection.forgetPushKey(host)
        storage?.wipe()
    }

    companion object {
        /** Where the phone's identity towards `host` is kept. */
        fun account(host: String) = "phone-key.$host"
    }
}
