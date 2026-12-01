package com.relsett.mau

/**
 * Which computer a session is on (ios/Crypt/HostID.swift). The first computer paired (the
 * primary) keeps its sessions' ids as they come ("tmux:%12"). A session on another computer
 * carries that computer's id in front of its own, "~<16 hex>~tmux:%12", so everything keyed by
 * a session id tells the two apart without knowing about computers.
 */
object HostID {
    /** `id` on the computer `host` (16 hex of its endpoint id); null: the primary. */
    fun qualify(id: String, host: String?): String = if (host == null) id else "~$host~$id"

    /** The computer a qualified id names (null: the primary) and the id as that computer knows it. */
    fun split(id: String): Pair<String?, String> {
        if (!id.startsWith("~")) return null to id
        val cut = id.indexOf('~', 1)
        if (cut < 0) return null to id
        val host = id.substring(1, cut)
        if (host.length != 16 || !host.all(::isHex)) return null to id
        return host to id.substring(cut + 1)
    }

    /** The computer `id` is on (null: the primary). */
    fun host(id: String): String? = split(id).first

    /** The 16 hex digits a computer goes by here, from its endpoint id (64 hex) or a ticket. */
    fun short(mac: String): String = mac.take(16).lowercase()

    private fun isHex(c: Char) = c in '0'..'9' || c in 'a'..'f' || c in 'A'..'F'
}
