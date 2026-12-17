package com.relsett.mau

import android.os.Handler
import android.os.Looper
import android.util.Log
import com.relsett.mau.core.AgentUsage
import com.relsett.mau.core.ConnState
import com.relsett.mau.core.Listener
import com.relsett.mau.core.Mau
import com.relsett.mau.core.Relay
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.ticketWithRelay
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/**
 * What every link takes from the phone besides its key: the relays, and the keys the computers
 * seal pushes with (null: no push, as in the demo and tests). Never an address to bind to behind
 * a VPN, as on iOS: Android sends every socket of the app into the VPN, whatever address it is
 * bound to (unless the VPN lets apps bypass it), so the core's way around the tunnel only lost
 * the relay for a while.
 */
class LinkSetup(val relays: RelayList?, val pushKeys: PushKeys? = null) {
    companion object {
        val NONE = LinkSetup(null)
    }
}

/** Why the pairing screen is up again, in one line. */
enum class PairingError { NotACode, Refused, NoAnswer }

/**
 * The link to one paired computer (ios/App/Connection.swift): the core's `Mau` object and its
 * state. Knows nothing of sessions: `AppModel` hands what arrives to `SessionList`. Used on the
 * main thread only; the core's callbacks are moved there.
 */
class Connection(
    private val secrets: SecretStore?,
    private val scope: CoroutineScope,
    /**
     * Where this phone's identity towards this computer is kept: "phone-key" for the primary,
     * one of its own for each other computer (`ExtraHost.account`). Two endpoints with one key
     * would push each other off the relay.
     */
    val baseAccount: String = "phone-key",
    /** The relays to look for the computer on. */
    private val setup: LinkSetup = LinkSetup.NONE,
) {
    private val _ticket = MutableStateFlow<String?>(null)
    val ticket: StateFlow<String?> = _ticket
    private val _state = MutableStateFlow<ConnState>(ConnState.Connecting)
    val state: StateFlow<ConnState> = _state
    /** The computer has not answered for a while: what the screens show may be old. */
    private val _lost = MutableStateFlow(false)
    val lost: StateFlow<Boolean> = _lost
    /** The computer does not know this phone any more. Nothing is deleted until you pair again or forget it. */
    private val _unpaired = MutableStateFlow(false)
    val unpaired: StateFlow<Boolean> = _unpaired
    val pairingError = MutableStateFlow<PairingError?>(null)

    var mau: Mau? = null
        private set

    /** What the core reports, on the main thread. */
    var onSessions: (List<SessionInfo>) -> Unit = {}
    var onUsage: (List<AgentUsage>) -> Unit = {}
    /** A new core object is up: watches start over. */
    var onConnect: () -> Unit = {}
    /** Every state the core reports, after it is applied. */
    var onState: (ConnState) -> Unit = {}
    /** The link is not up: what the open screens show may be behind. */
    var onDown: () -> Unit = {}
    /** The ticket changed without a new pairing (the host moved to another relay): keep it. */
    var onTicket: (String) -> Unit = {}

    private var listener: Bridge? = null
    private var lostTimer: Job? = null
    /** Paired, but the phone's key could not be read: tried again on wake. */
    private var waitingForKey = false
    private var backgroundAt: Long? = null
    /** The demo's computer: never really there, never lost. */
    private var pretending = false

    /** While another computer is paired as the primary, `nextAccount` until it lets the phone in. */
    var keyAccount: String = baseAccount
        private set

    /** The demo: a computer that is always there. */
    fun pretendOnline() {
        pretending = true
        _ticket.value = "demo"
        setState(ConnState.Online(direct = true, rttMs = 12.0))
    }

    /** The demo's computer stops answering (MAU_DEMO_LOST). */
    fun pretendLost() = setState(ConnState.Connecting)

    // Pairing

    /** Connects to the computer in `ticket`; false if it is not a ticket. */
    fun connect(ticket: String): Boolean = connect(ticket, handOver = false).first

    /**
     * Connects like `connect`, but hands back the core object of the link it replaces still
     * running, for one last request (`leave`), instead of stopping it. Whoever takes it stops it.
     */
    fun connectHandingOver(ticket: String): Pair<Boolean, Mau?> = connect(ticket, handOver = true)

    private fun connect(ticket: String, handOver: Boolean): Pair<Boolean, Mau?> {
        val key = try {
            phoneKey(keyAccount)
        } catch (e: SecretStore.Unavailable) {
            // Not "no key": a new identity now would make the computer forget this phone.
            // The link it replaces stops (or, handing over, goes along untouched): its news no
            // longer comes here.
            val old = if (handOver) mau else null
            if (handOver) mau = null
            disconnect()
            _ticket.value = ticket
            waitingForKey = true
            setState(ConnState.Offline("key"))
            return true to old
        }
        val bridge = Bridge(this)
        val pushKey = setup.pushKeys?.let { keys -> Tickets.host(ticket)?.let(keys::key) }
        val mau = try {
            // A code that names a relay of the list without its token takes the list's.
            Mau(setup.relays?.complete(ticket) ?: ticket, key, pushKey, null, setup.relays?.all ?: emptyList(), bridge)
        } catch (e: Exception) {
            pairingError.value = PairingError.NotACode
            return false to null
        }
        val old = if (handOver) this.mau else null
        if (handOver) this.mau = null
        disconnect()
        this.mau = mau
        listener = bridge
        _ticket.value = ticket
        waitingForKey = false
        _unpaired.value = false
        pairingError.value = null
        // Whether the computer before was lost says nothing about this one.
        resetLost()
        setState(ConnState.Connecting)
        pushToken?.let { mau.registerPush(it, Push.ENV) }
        onConnect()
        return true to old
    }

    /** Ends the link (forgetting the computer, or before pairing anew). */
    fun disconnect() {
        mau?.let { it.stop(); it.close() }
        mau = null
        listener?.owner = null
        listener = null
        _ticket.value = null
        _unpaired.value = false
        resetLost()
    }

    private fun resetLost() {
        lostTimer?.cancel()
        lostTimer = null
        _lost.value = false
    }

    /** Ends the link like `disconnect`, but hands over the core object still running, for one last `leave`. */
    fun detach(): Mau? {
        val link = mau
        mau = null
        disconnect()
        return link
    }

    /**
     * The next pairing goes under a new identity: a computer that knew this one can no longer let
     * the phone back in with it, whether or not it heard the phone leave. One being paired goes too.
     */
    fun forgetIdentity() {
        keyAccount = baseAccount
        for (account in listOf(baseAccount, nextAccount)) {
            if (secrets?.write("", account) == false) Log.w(TAG, "identity not forgotten")
        }
    }

    /** Where the identity for another computer being paired as the primary is kept until it lets the phone in. */
    val nextAccount: String get() = "$baseAccount.next"

    /** The next `connect` goes under a new identity, kept apart until `adoptNextIdentity`. */
    fun useNextIdentity() {
        secrets?.write("", nextAccount)
        keyAccount = nextAccount
    }

    /** The computer paired under the next identity let the phone in: that identity is the one from now on. False if it could not be kept. */
    fun adoptNextIdentity(): Boolean {
        if (keyAccount != nextAccount) return true
        val secrets = secrets ?: return false
        val key = runCatching { secrets.read(nextAccount) }.getOrNull()
        if (key?.length != 64 || !secrets.write(key, baseAccount)) return false
        keyAccount = baseAccount
        secrets.write("", nextAccount)
        return true
    }

    /** The computer paired under the next identity did not let the phone in: back to the old one. */
    fun dropNextIdentity() {
        if (keyAccount != nextAccount) return
        keyAccount = baseAccount
        secrets?.write("", nextAccount)
    }

    /** This phone's identity towards the computer, made only when the store says there is none. */
    @Throws(SecretStore.Unavailable::class)
    private fun phoneKey(account: String): String {
        val secrets = secrets ?: return SecretStore.newKey()
        secrets.read(account)?.takeIf { it.length == 64 }?.let { return it }
        val key = SecretStore.newKey()
        if (!secrets.write(key, account)) throw SecretStore.Unavailable(IllegalStateException("not written"))
        return key
    }

    // Push (ios/App/Connection.swift)

    /** This phone's FCM token, given to the computer with every connection (the core gives it again after each reconnect). */
    var pushToken: String? = null
        private set

    /** Gives the computer this phone's push token (now, if linked, and with every connection from now on). */
    fun registerPush(token: String) {
        if (token == pushToken) return
        pushToken = token
        mau?.registerPush(token, Push.ENV)
    }

    /** Lets computer `host`'s push key go (it is forgotten, or no longer the one paired). */
    fun forgetPushKey(host: String) {
        setup.pushKeys?.forget(host)
    }

    /** The key under `account`, if there is one (for leaving). */
    fun storedKey(account: String = keyAccount): String? = runCatching { secrets?.read(account) }.getOrNull()

    // State

    private fun didChange(state: ConnState) {
        traceLink(state)
        if (state is ConnState.Unpaired) _unpaired.value = true
        if (state !is ConnState.Online) onDown()
        setState(state)
        onState(state)
    }

    private fun setState(state: ConnState) {
        _state.value = state
        if (state is ConnState.Online) {
            lostTimer?.cancel()
            lostTimer = null
            _lost.value = false
            return
        }
        if (lostTimer != null || _lost.value) return
        lostTimer = scope.launch {
            // A connection often takes a few seconds (a phone on LTE, behind a VPN): say it is
            // lost only once that is clearly not the case.
            delay(LOST_AFTER_MS)
            lostTimer = null
            if (_state.value !is ConnState.Online) _lost.value = true
        }
    }

    /** The link's changes in MAU_TRACE's trace, not every ping's. */
    private fun traceLink(state: ConnState) {
        if (!Trace.on) return
        val line = when (state) {
            is ConnState.Online -> if (state.direct) "online direct" else "online relay"
            is ConnState.Offline -> "offline ${state.reason}"
            ConnState.Connecting -> "connecting"
            ConnState.Unpaired -> "unpaired"
        }
        if (line == lastTraced) return
        lastTraced = line
        Trace.event("link $baseAccount: $line")
    }

    private var lastTraced: String? = null

    /** The host is on `relay` now (null: ours): the ticket says so from here on. */
    private fun relayMoved(relay: Relay?) {
        val old = _ticket.value ?: return
        val new = ticketWithRelay(old, relay) ?: return
        if (new == old) return
        _ticket.value = new
        onTicket(new)
    }

    /** The list of relays changed: the core looks for the computer on these too. */
    fun setRelays(relays: List<Relay>) {
        mau?.setRelays(relays)
    }

    /** The network changed: the core looks for the computer again at once. */
    fun networkChanged() {
        Trace.event("link $baseAccount: network changed")
        mau?.setNetwork(null)
    }

    /** Back in the foreground. Returns whether the app was away long enough that what is on screen may be old. */
    fun wake(now: Long = System.currentTimeMillis()): Boolean {
        if (pretending) return false
        val at = backgroundAt
        backgroundAt = null
        val away = at?.let { now - it > 3000 } ?: false
        if (waitingForKey) {
            _ticket.value?.let { connect(it) }
            return away
        }
        if (at == null) return false
        // Until the computer answers, what is on screen is the cache.
        if (away && _state.value is ConnState.Online) setState(ConnState.Connecting)
        // After suspension a pre-sleep connect may sit on a dead socket: dial afresh.
        if (away) mau?.setNetwork(null) else mau?.wake()
        return away
    }

    /**
     * Try again, pressed: a new connect at once, not only a nudge. A wake is heard only between
     * connects, so one hanging on a dead path would keep the button doing nothing for its whole
     * timeout; a network change ends it and dials afresh. The line says "Connecting…" again until
     * the computer answers, fails, or stays silent long enough to be lost once more.
     */
    fun retry() {
        if (waitingForKey) {
            _ticket.value?.let { connect(it) }
            return
        }
        Trace.event("link $baseAccount: try again")
        lostTimer?.cancel()
        lostTimer = null
        _lost.value = false
        setState(ConnState.Connecting)
        if (!pretending) mau?.setNetwork(null)
    }

    fun didEnterBackground(now: Long = System.currentTimeMillis()) {
        backgroundAt = now
    }

    /** Bridges the core's callbacks (any thread) to the main thread. */
    private class Bridge(@Volatile var owner: Connection?) : Listener {
        private val main = Handler(Looper.getMainLooper())

        override fun connection(state: ConnState) {
            main.post { owner?.didChange(state) }
        }

        override fun sessions(list: List<SessionInfo>) {
            main.post { owner?.onSessions?.invoke(list) }
        }

        override fun usage(usage: List<AgentUsage>) {
            main.post { owner?.onUsage?.invoke(usage) }
        }

        override fun relayMoved(relay: Relay?) {
            main.post { owner?.relayMoved(relay) }
        }
    }

    companion object {
        private const val TAG = "mau"
        const val LOST_AFTER_MS = 12_000L
    }
}
