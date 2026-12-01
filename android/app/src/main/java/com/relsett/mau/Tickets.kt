package com.relsett.mau

/**
 * Pairing codes. A ticket is "mau1:<64 hex endpoint id>[-<32 hex one-time secret>][?relay=…]";
 * a code shown by the host may add its name after it ("…#MacBook-Pro").
 */
object Tickets {
    /** A ticket, with its relay if the host is not on ours (`?relay=…`). As AppModel.ticketPattern on iOS. */
    private val pattern = Regex("""mau1:[0-9a-f]{64}(?:-[0-9a-f]{32})?(?:\?[^#\s]*)?""")

    /** What a scanned or pasted code holds. */
    data class Code(val ticket: String, val name: String?)

    /** The ticket in `text` and the name after it, or null if there is none. */
    fun parse(text: String): Code? {
        val match = pattern.find(text) ?: return null
        val after = text.substring(match.range.last + 1)
        val name = if (after.startsWith("#")) after.drop(1).takeWhile { !it.isWhitespace() }.take(40).ifEmpty { null } else null
        return Code(match.value, name)
    }

    /** The host's endpoint id (64 hex) in a ticket. */
    fun mac(ticket: String): String? {
        val t = ticket.trim()
        val colon = t.indexOf(':')
        if (colon < 0) return null
        val id = t.substring(colon + 1).take(64)
        return if (id.length == 64 && id.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }) id.lowercase() else null
    }

    /** The 16 hex digits the host's data and sessions go by (`HostID`). */
    fun host(ticket: String): String? = mac(ticket)?.let(HostID::short)
}
