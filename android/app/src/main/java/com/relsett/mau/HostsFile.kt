package com.relsett.mau

/**
 * The computers paired, kept across launches: the primary's ticket and name, and every other
 * computer's, in the order they were added. Tickets carry the relay's token of a host on a relay
 * of its own, so the whole list is kept sealed (`SecretStore`, account `hosts`), not in the
 * preferences as on iOS.
 *
 * The format is lines: "1", the primary's ticket ("" none), its name, then a ticket and a name
 * per other computer, a tab between them. Names lose tabs and line breaks.
 */
data class HostsFile(
    val primary: String? = null,
    val primaryName: String? = null,
    val extras: List<Extra> = emptyList(),
) {
    data class Extra(val ticket: String, val name: String)

    fun encode(): String = buildString {
        append("1\n")
        append(primary ?: "").append('\n')
        append(clean(primaryName ?: "")).append('\n')
        for (e in extras) append(e.ticket).append('\t').append(clean(e.name)).append('\n')
    }

    companion object {
        const val ACCOUNT = "hosts"

        /** What `encode` wrote; an empty list for anything else (a newer format, damage). */
        fun decode(text: String?): HostsFile {
            val lines = text?.split('\n') ?: return HostsFile()
            if (lines.size < 3 || lines[0] != "1") return HostsFile()
            val primary = lines[1].takeIf { Tickets.mac(it) != null }
            val extras = lines.drop(3).mapNotNull { line ->
                val tab = line.indexOf('\t')
                if (tab < 0) return@mapNotNull null
                val ticket = line.substring(0, tab)
                if (Tickets.mac(ticket) == null) null else Extra(ticket, line.substring(tab + 1))
            }
            return HostsFile(primary, lines[2].ifEmpty { null }, extras)
        }

        private fun clean(name: String) = name.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ')
    }
}
