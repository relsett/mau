package com.relsett.mau

import com.relsett.mau.core.Relay
import com.relsett.mau.core.defaultRelayUrl
import com.relsett.mau.core.normalizeRelayUrl
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.net.URI

/** What relays and tickets need of the core: in a test on the computer, something of its own. */
interface RelayCore {
    fun ours(): String
    fun normalize(url: String): String?
    fun ticketRelay(ticket: String): Relay?
    fun ticketWithRelay(ticket: String, relay: Relay?): String?

    object Live : RelayCore {
        override fun ours() = defaultRelayUrl()
        override fun normalize(url: String) = normalizeRelayUrl(url)
        override fun ticketRelay(ticket: String) = com.relsett.mau.core.ticketRelay(ticket)
        override fun ticketWithRelay(ticket: String, relay: Relay?) = com.relsett.mau.core.ticketWithRelay(ticket, relay)
    }
}

/**
 * The relays this phone knows (ios/App/Relays.swift): ours (unless taken out of the list) and the
 * person's own. A computer listens on one of them; the core looks for a computer on the others
 * when it is not on the one its ticket names (another phone moved it). Kept sealed in the
 * `SecretStore` (account `relays`): the tokens are secrets. Nil store: kept nowhere (the demo, tests).
 *
 * The computers' codes are kept whole, token and all, in the sealed hosts file (`HostsFile`); on
 * iOS they are kept in the defaults, their tokens apart in the keychain (`TicketTokens`).
 */
class RelayList(private val store: SecretStore?, private val core: RelayCore = RelayCore.Live) {
    /** The person's own relays, in the order added, and whether ours is out of the list. */
    data class State(val own: List<Relay> = emptyList(), val hidesOurs: Boolean = false)

    private val _state = MutableStateFlow(State())
    val state: StateFlow<State> = _state

    /** Our relay's address. */
    val ours: String by lazy { core.ours() }

    /** The store answered. Until it does (the Keystore failing for a moment) the list is not changed, so nothing is saved over what it holds. */
    private var loaded = false

    /** The list changed: running links look for their computers on it too. */
    var onChange: (List<Relay>) -> Unit = {}

    init {
        loaded = load()
    }

    private fun load(): Boolean {
        val store = store ?: return true
        val text = try {
            store.read(ACCOUNT)
        } catch (e: SecretStore.Unavailable) {
            return false
        }
        _state.value = decode(text)
        return true
    }

    /** Whether the list is read, reading it now if the store did not answer before. */
    fun ready(): Boolean {
        if (!loaded) {
            loaded = load()
            if (loaded) onChange(all)
        }
        return loaded
    }

    /** Every relay in the list, ours first. */
    val all: List<Relay> get() = all(_state.value)

    fun all(s: State): List<Relay> = (if (s.hidesOurs) emptyList() else listOf(Relay(ours, null))) + s.own

    fun isOurs(url: String) = url == ours

    /** Adds `relay` (the same address again replaces its token). False if it is not a relay address, or could not be kept. */
    fun add(relay: Relay): Boolean {
        if (!ready()) return false
        val url = core.normalize(relay.url) ?: return false
        val s = _state.value
        _state.value = if (isOurs(url)) {
            s.copy(hidesOurs = false)
        } else {
            val token = relay.token?.trim()?.ifEmpty { null }
            val r = Relay(url, token)
            val i = s.own.indexOfFirst { it.url == url }
            s.copy(own = if (i >= 0) s.own.toMutableList().also { it[i] = r } else s.own + r)
        }
        return changed()
    }

    fun remove(url: String) {
        if (!ready()) return
        val s = _state.value
        _state.value = if (isOurs(url)) s.copy(hidesOurs = true) else s.copy(own = s.own.filterNot { it.url == url })
        changed()
    }

    /** The relay at `url` as listed (with its token), if it is. */
    fun relay(url: String): Relay? = all.firstOrNull { it.url == url }

    /** What to call a relay that is not ours: its host (and port). */
    fun name(url: String): String = runCatching {
        val u = URI(url)
        val host = u.host ?: return url
        if (u.port >= 0) "$host:${u.port}" else host
    }.getOrDefault(url)

    /** The relay `ticket` names, nil for ours. */
    fun relayOf(ticket: String): Relay? = runCatching { core.ticketRelay(ticket) }.getOrNull()

    /**
     * `ticket` with its relay's token from the list when the code came without one (TicketTokens
     * on iOS): as it is when it has one, or none is known.
     */
    fun complete(ticket: String): String {
        val relay = relayOf(ticket) ?: return ticket
        if (!relay.token.isNullOrEmpty()) return ticket
        val token = relay(relay.url)?.token ?: return ticket
        return runCatching { core.ticketWithRelay(ticket, Relay(relay.url, token)) }.getOrNull() ?: ticket
    }

    /** Keeps the list; false if the store did not take it (the change stands until the app closes). */
    private fun changed(): Boolean {
        val kept = store?.write(encode(_state.value), ACCOUNT) ?: true
        onChange(all)
        return kept
    }

    companion object {
        const val ACCOUNT = "relays"

        /** "1", whether ours is out of the list ("0"/"1"), then an address and its token per line, a tab between. */
        fun encode(s: State): String = buildString {
            append("1\n").append(if (s.hidesOurs) "1" else "0").append('\n')
            for (r in s.own) append(r.url).append('\t').append(r.token ?: "").append('\n')
        }

        /** What `encode` wrote; nothing of one's own for anything else. */
        fun decode(text: String?): State {
            val lines = text?.split('\n') ?: return State()
            if (lines.size < 2 || lines[0] != "1") return State()
            val own = lines.drop(2).mapNotNull { line ->
                val tab = line.indexOf('\t')
                if (tab <= 0) null else Relay(line.substring(0, tab), line.substring(tab + 1).ifEmpty { null })
            }
            return State(own, lines[1] == "1")
        }
    }
}

/** A computer for the relay screen: the primary (`id` "") or another one (its 16 hex digits). */
data class HostRef(val id: String, val name: String, /** The relay its ticket names; null: ours. */ val relay: String?)
