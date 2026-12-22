package com.relsett.mau

import android.content.SharedPreferences
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.relsett.mau.core.AgentSpec
import com.relsett.mau.core.Capabilities
import com.relsett.mau.core.capabilitiesFromJson
import com.relsett.mau.core.capabilitiesToJson

/**
 * What each computer says about its agents and the places its sessions run in
 * (`Request::Capabilities`), kept from the last time it said so (ios/App/Catalog.swift). The
 * agents' and holders' names, the tabs' order, the models and what Session settings offers all
 * come from here: the app knows no agent or holder by name, so a new one needs only a new host.
 */
class Catalog(
    private val store: Store? = null,
    /** The phone's languages, most preferred first ("ru"); English is tried after them. */
    private val languages: () -> List<String> = ::deviceLanguages,
) {
    /** Where the last ones are kept, as the core's JSON, by computer. */
    interface Store {
        fun load(): Map<String, Capabilities>
        fun save(all: Map<String, Capabilities>)
    }

    /** By computer: "" the primary, else its 16 hex digits (`HostID`). Snapshot state: the screens follow it. */
    private val byHost = mutableStateMapOf<String, Capabilities>().apply { store?.load()?.let(::putAll) }

    /** The demo's computer, while the demo runs: it stands in for every computer and is never kept, so it never replaces a real one's words. */
    var demo by mutableStateOf<Capabilities?>(null)

    /** What the reads see: the demo's alone while it runs, else every computer's. */
    private val hosts: Map<String, Capabilities>
        get() = demo?.let { mapOf("" to it) } ?: byHost

    fun set(c: Capabilities, host: String?) {
        val h = host ?: ""
        if (byHost[h] == c) return
        byHost[h] = c
        store?.save(byHost.toMap())
    }

    /** A computer that is gone: its words go too. */
    /** The computer keeps what the phones have seen (`SessionInfo.seenMs` is what is read). */
    fun keepsSeen(host: String?): Boolean = hosts[host ?: ""]?.keepsSeen ?: false

    fun forget(host: String) {
        if (byHost.remove(host) != null) store?.save(byHost.toMap())
    }

    /** Every computer's, the primary's first. */
    private val all: List<Capabilities>
        get() = hosts.entries.sortedBy { if (it.key.isEmpty()) "" else "1" + it.key }.map { it.value }

    /** The agent as `host` knows it (null: the primary), else as any computer does. */
    fun agent(id: String, host: String?): AgentSpec? =
        hosts[host ?: ""]?.agents?.firstOrNull { it.id == id } ?: all.firstNotNullOfOrNull { c -> c.agents.firstOrNull { it.id == id } }

    /** The agents New Session can start on `host`, in its order. */
    fun starting(host: String?): List<AgentSpec> = hosts[host ?: ""]?.agents.orEmpty().filter { it.starts }

    /** What `key` says in the first of the phone's languages the computers have words in, else in English, else the key itself. */
    fun word(key: String): String {
        val list = all
        for (lang in languages() + "en") {
            for (c in list) c.words[lang]?.get(key)?.let { return it }
        }
        return key
    }

    fun agentName(id: String): String = agent(id, null)?.let { word(it.name) } ?: id

    fun holderName(id: String): String = all.firstNotNullOfOrNull { c -> c.holders.firstOrNull { it.id == id } }?.let { word(it.name) } ?: id

    /** The holders in the order of the list's tabs: the primary's, then the others' new ones. */
    val holderOrder: List<String>
        get() = buildList { for (c in all) for (h in c.holders) if (h.id !in this) add(h.id) }

    /** Kept in the app's preferences, as the core writes them. */
    class Prefs(private val prefs: SharedPreferences) : Store {
        override fun load(): Map<String, Capabilities> =
            prefs.all.filterKeys { it.startsWith(PREFIX) }.mapNotNull { (k, v) ->
                (v as? String)?.let(::capabilitiesFromJson)?.let { k.removePrefix(PREFIX) to it }
            }.toMap()

        override fun save(all: Map<String, Capabilities>) {
            val e = prefs.edit()
            prefs.all.keys.filter { it.startsWith(PREFIX) }.forEach(e::remove)
            all.forEach { (h, c) -> e.putString(PREFIX + h, capabilitiesToJson(c)) }
            e.apply()
        }

        private companion object {
            const val PREFIX = "capabilities:"
        }
    }

    companion object {
        /** The app's, set up at launch with its preferences (none: only while the app runs). */
        var shared = Catalog()

        fun deviceLanguages(): List<String> = runCatching {
            val l = android.os.LocaleList.getDefault()
            (0 until l.size()).map { l[it].language }
        }.getOrNull() ?: listOf(java.util.Locale.getDefault().language)
    }
}
