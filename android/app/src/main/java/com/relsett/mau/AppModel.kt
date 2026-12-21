package com.relsett.mau

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Handler
import android.os.Looper
import com.relsett.mau.core.ConnState
import com.relsett.mau.core.Mau
import com.relsett.mau.core.Dir
import com.relsett.mau.core.MauException
import com.relsett.mau.core.PastSession
import com.relsett.mau.core.QuestionForm
import com.relsett.mau.core.Relay
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.Places
import com.relsett.mau.core.Standing
import com.relsett.mau.core.Status
import com.relsett.mau.core.debugLog
import com.relsett.mau.core.RuStorePurchase
import com.relsett.mau.core.relayLicense
import com.relsett.mau.core.releaseRelayLicense
import com.relsett.mau.core.setDebugLogging
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

/**
 * What the app keeps on the phone: where, and the names a computer gets until it has its own.
 * None in the demo, which keeps nothing.
 */
class Platform(
    val secrets: SecretStore,
    val storageRoot: File,
    val primaryName: String,
    val extraName: String,
)

/**
 * What the screens use (ios/App/AppModel.swift): the link to each computer (`Connection`), their
 * sessions (`SessionList`) and what you do with them, through a `Backend` (the computers, or the
 * demo). One per app, on the main thread: one method per thing you do, state as StateFlows.
 */
class AppModel(
    val connection: Connection,
    val list: SessionList,
    val backend: Backend,
    private val platform: Platform?,
    val scope: CoroutineScope,
    /** Pairing or forgetting touches only a test identity, and nothing is kept. */
    private val testMode: Boolean = platform == null,
    /** How long a newly paired computer has to let the phone in before the old pairing comes back. */
    private val admissionMs: Long = ADMISSION_MS,
    /** The relays the links look for their computers on (Settings → Relays). */
    val relays: RelayList = RelayList(null),
    /** What the app remembers that is no secret. */
    val prefs: Prefs = Prefs(null),
) {
    private val _extras = MutableStateFlow<List<ExtraHost>>(emptyList())
    /** The computers paired besides the primary one (`connection`'s). */
    val extras: StateFlow<List<ExtraHost>> = _extras
    /** The pairing screen is up to add a computer, not to replace the primary. */
    val addingHost = MutableStateFlow(false)
    private val _connectingHost = MutableStateFlow<String?>(null)
    /** A computer just scanned, until it lets the phone in: the pairing screen says it is connecting. */
    val connectingHost: StateFlow<String?> = _connectingHost
    /** A computer that has just let the phone in: the pairing screen says so until it closes. */
    val connectedHost = MutableStateFlow<String?>(null)
    private val _primaryName = MutableStateFlow(platform?.primaryName ?: "")
    /** The primary's name in the list of computers: the one its code says ("#MacBook-Pro"), or yours. */
    val primaryName: StateFlow<String> = _primaryName
    /** The computer turned this phone away and you chose to scan a new code. */
    val repairing = MutableStateFlow(false)
    private val _demo = MutableStateFlow<AppModel?>(null)
    /** The demo while it shows: a model of its own whose backend plays the computer. */
    val demo: StateFlow<AppModel?> = _demo
    /** Set on a demo started from the pairing screen: goes back to pairing. */
    var leaveDemo: (() -> Unit)? = null
        private set

    val ticket: StateFlow<String?> get() = connection.ticket
    val pairingError: MutableStateFlow<PairingError?> get() = connection.pairingError
    val sessions: StateFlow<List<SessionInfo>> get() = list.sessions
    val isDemo: Boolean get() = backend is DemoBackend
    /** Started by a test (`Launch.isTest`): the list keeps no tab or folds of its own (`ListPrefs`). */
    var isTest = false
        private set

    /** What the primary listed last since launch (null: nothing yet, its cache stands). */
    private var primaryList: List<SessionInfo>? = null
    /** The primary's ticket as kept for the next launch (it changes only once a computer has let the phone in). */
    private var keptPrimary: String? = null
    private var onClose: () -> Unit = {}

    init {
        connection.onSessions = { sessions ->
            primaryList = sessions
            publish()
        }
        connection.onUsage = { list.usage.value = it }
        // What you have read of other computers' sessions is kept with them.
        list.extraStorages = { _extras.value.mapNotNull { it.storage } }
        list.keepsSeen = { Catalog.shared.keepsSeen(HostID.host(it)) }
        list.tellSeen = { id, ms, instance ->
            scope.launch { if (runCatching { backend.seen(id, ms, instance) }.isFailure) list.untold(id, ms) }
        }
        connection.onState = { state ->
            admission(state)
            pairOutcome(state)
            confirmed(null, state)
            capabilitiesOnline(null, state)
        }
        // The host moved to another relay: the next launch looks for it there.
        connection.onTicket = { t ->
            // While another computer is not yet in, the kept ticket is the old one's.
            if (switching == null) keep(t)
        }
        // A relay added or removed: every link looks for its computer there too.
        relays.onChange = { r ->
            connection.setRelays(r)
            _extras.value.forEach { it.connection.setRelays(r) }
        }
        watchLinks()
    }

    // The demo (from the pairing screen: Mau without a computer)

    fun startDemo() {
        if (_demo.value != null) return
        Telemetry.shared.paused = true
        // The demo from the pairing screen remembers New Session's choices as the app does.
        val m = demoModel(ru = ru, prefs = prefs)
        m.leaveDemo = { endDemo() }
        _demo.value = m
    }

    fun endDemo() {
        _demo.value?.close()
        _demo.value = null
        Catalog.shared.demo = null
        Telemetry.shared.paused = false
    }

    /** The demo's texts in Russian when the app runs in Russian. */
    var ru = false

    // Pairing

    /**
     * Pairs with the computer whose code `text` holds. Another computer replaces the one paired
     * only once it has let this phone in (see `admission`): until then the old ticket and the old
     * computer's data stay, and a refusal goes back to them.
     */
    fun pair(text: String, via: Telemetry.PairVia = Telemetry.PairVia.PASTE) {
        Telemetry.shared.track(Telemetry.Event.PairStarted(via))
        val code = Tickets.parse(text)
        val mac = code?.let { Tickets.host(it.ticket) }
        if (code == null || mac == null) {
            Telemetry.shared.track(Telemetry.Event.PairFailed(Telemetry.PairFailure.INVALID_CODE))
            pairingError.value = PairingError.NotACode
            return
        }
        val ticket = code.ticket
        // Another computer's code goes to it; the primary's own code pairs the primary again, even
        // from "Add computer" (added as another, it would be listed twice and share its data).
        val isPrimary = mac == list.storage?.mac || mac == connection.ticket.value?.let(Tickets::host)
        if ((addingHost.value && !isPrimary) || _extras.value.any { it.host == mac }) {
            addHost(ticket, code.name, fromAdd = addingHost.value, since = System.currentTimeMillis())
            return
        }
        addingHost.value = false
        code.name?.let { _primaryName.value = it }
        val current = list.storage
        if (current?.mac == mac && switching == null) {
            // The same computer with a new code: its sessions and data are still right.
            if (!connection.connect(ticket)) {
                Telemetry.shared.track(Telemetry.Event.PairFailed(Telemetry.PairFailure.INVALID_CODE))
                return
            }
            pairingSince = System.currentTimeMillis()
            repairing.value = false
            keep(ticket)
            return
        }
        val back = switching ?: Switch(
            ticket = connection.ticket.value,
            storage = current,
            oldKey = if (connection.ticket.value == null) null else connection.storedKey(connection.baseAccount),
        )
        // Always a new identity, so that a computer paired before cannot let this phone back in
        // with the old one. With no computer to go back to (the first pairing, after Forget) the
        // old one goes now; with one, the new one is kept apart until the new computer lets the
        // phone in (`admission`). The code of the computer being switched to, scanned again, keeps
        // the identity it may have let in already (its secret is spent then).
        val rescan = switching != null && current?.mac == mac
        if (!rescan && back.ticket == null) connection.forgetIdentity() else if (!rescan) connection.useNextIdentity()
        list.use(storage(mac))
        primaryList = null
        // The other computers' sessions stay in the list.
        publish()
        // The computer to go back to stays linked, for `leave` once the new one lets the phone in.
        val handOver = switching == null && back.ticket != null
        val (connected, old) = if (handOver) connection.connectHandingOver(ticket) else connection.connect(ticket) to null
        if (!connected) {
            if (switching != null) {
                // The identity of the computer switched to until now went: back to the old one.
                if (current != null && current.mac != back.storage?.mac) letGo(current)
                rollBack(timeout = false, reason = Telemetry.PairFailure.INVALID_CODE)
                pairingError.value = PairingError.NotACode
                return
            }
            Telemetry.shared.track(Telemetry.Event.PairFailed(Telemetry.PairFailure.INVALID_CODE))
            connection.dropNextIdentity()
            list.use(current)
            primaryList = null
            publish()
            return
        }
        // A third code while switching: the computer switched to until now is given up.
        if (switching != null && current != null && current.mac != back.storage?.mac && current.mac != mac) letGo(current)
        switching = if (handOver) back.copy(link = old) else back
        pairingSince = System.currentTimeMillis()
        repairing.value = false
        switchTimeout?.cancel()
        switchTimeout = scope.launch {
            delay(admissionMs)
            rollBack(timeout = true)
        }
    }

    /**
     * Where to go back to while another computer has not yet let this phone in: its ticket, its
     * data, the identity it knows the phone by, and the link to it, still up for one last `leave`.
     */
    private data class Switch(val ticket: String?, val storage: MacStorage?, val oldKey: String?, val link: Mau? = null)

    private var switching: Switch? = null
    private var switchTimeout: Job? = null
    /** When the code being paired with was taken: the computer's answer says how pairing went. */
    private var pairingSince: Long? = null

    private fun pairOutcome(state: ConnState) {
        val since = pairingSince ?: return
        if (switching != null) return
        when (state) {
            is ConnState.Online -> {
                pairingSince = null
                val seconds = (System.currentTimeMillis() - since) / 1000.0
                Telemetry.shared.track(Telemetry.Event.PairSucceeded(Telemetry.PairTime.of(seconds)))
            }
            is ConnState.Unpaired -> {
                pairingSince = null
                Telemetry.shared.track(Telemetry.Event.PairFailed(Telemetry.PairFailure.REJECTED))
            }
            else -> {}
        }
    }

    /** The new computer's answer: in (the old computer's data goes, the ticket is kept) or not (back). */
    private fun admission(state: ConnState) {
        val back = switching ?: return
        when (state) {
            is ConnState.Online -> {
                switchTimeout?.cancel()
                switching = null
                // The new identity could not be kept: back to the old computer, which still knows the old one.
                if (!connection.adoptNextIdentity()) {
                    switching = back
                    rollBack(timeout = false)
                    return
                }
                if (back.storage?.mac != list.storage?.mac) back.storage?.let(::letGo)
                connection.ticket.value?.let(::keep)
                // The old computer is asked to forget the phone (best effort, as by Forget).
                back.link?.let { link -> scope.launch { leave(link) } }
                back.ticket?.let { releaseKey(back.oldKey, it) }
            }
            is ConnState.Unpaired -> rollBack(timeout = false)
            else -> {}
        }
    }

    private fun rollBack(timeout: Boolean, reason: Telemetry.PairFailure = if (timeout) Telemetry.PairFailure.TIMEOUT else Telemetry.PairFailure.REJECTED) {
        val back = switching ?: return
        switchTimeout?.cancel()
        switching = null
        pairingSince = null
        Telemetry.shared.track(Telemetry.Event.PairFailed(reason))
        val refused = list.storage
        list.use(back.storage)
        primaryList = null
        publish()
        if (refused?.mac != back.storage?.mac) refused?.let(::letGo)
        back.link?.let { it.stop(); it.close() }
        connection.dropNextIdentity()
        if (back.ticket != null) connection.connect(back.ticket) else connection.disconnect()
        // No answer is not a refusal: the computer may be asleep, without mau-host running, or out of reach.
        pairingError.value = if (timeout) PairingError.NoAnswer else PairingError.Refused
        // Back on the old computer, the pairing screen stays up (with Cancel) to say why.
        repairing.value = back.ticket != null
    }

    // Other computers

    /**
     * The merged list: the primary's sessions as they are, then each other computer's with its
     * ids qualified (`HostID`). A computer not heard from since launch counts with what it listed last.
     */
    private fun publish() {
        val primary = primaryList ?: list.sessions.value.filter { HostID.host(it.id) == null }
        list.didList(primary + _extras.value.flatMap { it.listed })
    }

    private fun newExtra(ticket: String, name: String): ExtraHost {
        val host = Tickets.host(ticket) ?: ""
        // A test's other computers too have identities of their own, apart from the owner's.
        val account = if (testMode) "phone-key.test.$host" else ExtraHost.account(host)
        val c = Connection(platform?.secrets, scope, account, LinkSetup(relays, pushKeys))
        pushToken?.let(c::registerPush)
        return ExtraHost(ticket, name, c, storage(host))
    }

    /** Links a computer besides the primary: its list joins the merged one, the backend sends its sessions' requests to it. */
    private fun attach(h: ExtraHost) {
        if (_extras.value.any { it.host == h.host }) return
        val c = h.connection
        val host = h.host
        c.onSessions = { sessions ->
            h.didList(sessions)
            publish()
        }
        c.onState = {
            hostState(host, it)
            confirmed(host, it)
            capabilitiesOnline(host, it)
        }
        watchLink(c, host)
        c.onTicket = { t ->
            h.moved(t)
            saveHosts()
        }
        _extras.value = _extras.value + h
        h.storage?.let { list.adoptSeen(it.seen) }
        (backend as? LiveBackend)?.extras?.set(host, c)
        c.connect(h.ticket)
        if (h.sessions.isNotEmpty()) publish()
    }

    /** The computer scanned last, waiting for it to let the phone in (new: dropped if it does not). */
    /** `fromAdd`: scanned on "Add computer" (not the pairing screen, by a code of one already added). */
    private data class Pending(val host: String, val new: Boolean, val fromAdd: Boolean, val since: Long)
    private var pending: Pending? = null
    private var pendingTimeout: Job? = null

    private fun hostState(host: String, state: ConnState) {
        when {
            state is ConnState.Online && pending?.host == host -> settle(host, null)
            // Its code was turned away (used, or too old): the pairing screen says so.
            state is ConnState.Unpaired && pending?.host == host -> settle(host, PairingError.Refused)
        }
    }

    /** How adding a computer ended: in, and the screen says so; or not, and the pairing screen says why (a new one is not kept then). */
    private fun settle(host: String, error: PairingError?) {
        val p = pending ?: return
        if (p.host != host) return
        pending = null
        pendingTimeout?.cancel()
        val h = _extras.value.firstOrNull { it.host == host }
        _connectingHost.value = null
        if (error != null) {
            Telemetry.shared.track(
                Telemetry.Event.PairFailed(if (error == PairingError.NoAnswer) Telemetry.PairFailure.TIMEOUT else Telemetry.PairFailure.REJECTED),
            )
            if (p.new && h != null) {
                drop(h)
                h.forget()
            }
            pairingError.value = error
            if (p.fromAdd) addingHost.value = true
        } else {
            val seconds = (System.currentTimeMillis() - p.since) / 1000.0
            Telemetry.shared.track(Telemetry.Event.PairSucceeded(Telemetry.PairTime.of(seconds)))
            pairingError.value = null
            // The pairing screen of "Add computer" says so until it closes.
            if (p.fromAdd) connectedHost.value = h?.name?.value
        }
    }

    /** Stops waiting for the computer scanned last, saying nothing: a new one is not kept. */
    private fun giveUp(p: Pending) {
        pending = null
        pendingTimeout?.cancel()
        if (p.new) _extras.value.firstOrNull { it.host == p.host }?.let { h ->
            drop(h)
            h.forget()
        }
    }

    /** Adds the computer whose code `ticket` is, besides the primary. One already added pairs again instead. */
    private fun addHost(ticket: String, name: String?, fromAdd: Boolean, since: Long) {
        val host = Tickets.host(ticket) ?: return
        pairingError.value = null
        _extras.value.firstOrNull { it.host == host }?.let { h ->
            name?.let(h::rename)
            waitFor(host, h.name.value, new = false, fromAdd, since)
            h.connect(ticket)
            saveHosts()
            return
        }
        val h = newExtra(ticket, name ?: platform?.extraName ?: "")
        waitFor(host, h.name.value, new = true, fromAdd, since)
        attach(h)
        saveHosts()
    }

    /** The pairing screen stays up, saying it is connecting, until the computer answers. */
    private fun waitFor(host: String, name: String, new: Boolean, fromAdd: Boolean, since: Long) {
        // Another code scanned meanwhile: the one before is given up (it never answered).
        pending?.let { if (it.host != host) giveUp(it) }
        pending = Pending(host, new, fromAdd, since)
        _connectingHost.value = name
        if (fromAdd) addingHost.value = true
        pendingTimeout?.cancel()
        pendingTimeout = scope.launch {
            delay(admissionMs)
            settle(host, PairingError.NoAnswer)
        }
    }

    /** "Add computer": the pairing screen over the sessions, fresh. */
    fun startAdding() {
        connectedHost.value = null
        pairingError.value = null
        addingHost.value = true
    }

    /** Stops waiting for a computer scanned (the pairing screen's Cancel): a new one is not kept. */
    fun cancelAdding() {
        pending?.let(::giveUp)
        _connectingHost.value = null
        connectedHost.value = null
        pairingError.value = null
        addingHost.value = false
    }

    /** Renames the primary in the list of computers. */
    fun renamePrimary(name: String) {
        val n = name.trim()
        if (n.isEmpty()) return
        _primaryName.value = n
        saveHosts()
    }

    fun renameHost(h: ExtraHost, name: String) {
        val n = name.trim()
        if (n.isEmpty()) return
        h.rename(n)
        saveHosts()
        publish()
    }

    /**
     * Forgets a computer besides the primary, and everything kept about its sessions. It is asked
     * to forget this phone first, so it pushes nothing the phone could no longer open.
     */
    fun forgetHost(h: ExtraHost) {
        Telemetry.shared.track(Telemetry.Event.MacForgotten)
        val link = h.connection.detach()
        releaseKey(h.connection.storedKey(), h.ticket)
        drop(h)
        // Its key and cache go now (the link let go still holds the key for its `leave`): added
        // again meanwhile, the computer's new pairing is not undone when the leave ends.
        h.forget()
        link?.let { scope.launch { leave(it) } }
    }

    /** Takes a computer out of the list and the routes (its key and cache go with `forget`). */
    private fun drop(h: ExtraHost) {
        _extras.value = _extras.value.filterNot { it.host == h.host }
        (backend as? LiveBackend)?.let {
            it.extras.remove(h.host)
            if (it.newSessionHost == h.host) it.newSessionHost = null
        }
        h.connection.onSessions = {}
        h.connection.onState = {}
        Catalog.shared.forget(h.host)
        saveHosts()
        publish()
    }

    /** The computer a session is on (null: the primary). */
    fun host(id: String): ExtraHost? = HostID.host(id)?.let { host -> _extras.value.firstOrNull { it.host == host } }

    /** The link a session goes through. */
    fun link(id: String): Connection = host(id)?.connection ?: connection

    /** The link the list speaks for: the primary's, or the first other computer's when there is no primary. */
    val listLink: Connection get() = if (connection.ticket.value == null) _extras.value.firstOrNull()?.connection ?: connection else connection

    /**
     * Forgets the primary and everything kept about its sessions. It is asked to forget this phone;
     * out of reach, it is forgotten all the same, and the phone's identity goes so that it cannot
     * let the phone back in.
     */
    fun forget() {
        Telemetry.shared.track(Telemetry.Event.MacForgotten)
        pairingSince = null
        switchTimeout?.cancel()
        val back = switching
        if (back != null && back.storage?.mac != list.storage?.mac) back.storage?.let(::letGo)
        switching = null
        // What it seals from now on (it may never hear that the phone left) opens nowhere here.
        (connection.ticket.value?.let(Tickets::host) ?: list.storage?.mac)?.let(connection::forgetPushKey)
        // The keys that go, with the computers they were for (the link let go forgets its ticket).
        connection.ticket.value?.let { releaseKey(connection.storedKey(), it) }
        if (back?.ticket != null) releaseKey(back.oldKey, back.ticket)
        // Both computers while switching: the one to go back to, and the one switched to.
        val links = listOfNotNull(connection.detach(), back?.link)
        scope.launch { links.map { async { leave(it) } }.awaitAll() }
        connection.forgetIdentity()
        list.storage?.wipe()
        // Photos and files sent: with no other computer, nothing is left to show them in.
        if (!testMode && _extras.value.isEmpty()) Uploads.removeAll()
        list.use(null)
        primaryList = null
        publish()
        repairing.value = false
        keptPrimary = null
        saveHosts()
    }

    /** One last request on a link let go, then it stops. `leave` waits a few seconds at most. */
    private suspend fun leave(link: Mau) {
        runCatching { link.leave() }
        link.stop()
        link.close()
    }

    // The sessions list: what you do to a session, and which computers answer

    /** Renames a session on its computer; an empty title gives back the agent's own. Throws what went wrong. */
    suspend fun rename(id: String, title: String) = backend.rename(id, title)

    /** Closes a session on its computer. Throws what went wrong. */
    suspend fun close(id: String) {
        backend.close(id)
        Telemetry.shared.track(Telemetry.Event.SessionClosed)
    }

    /** Its computer has not answered for a while: what shows of it may be old. */
    fun lost(id: String): Boolean = link(id).lost.value

    /** A session was opened from the list, or its screen closed: its newest reply is read. */
    fun markSeen(id: String) = list.markSeen(id)

    /**
     * The demo with a second computer (MAU_DEMO_HOSTS): its sessions under its name, as if it
     * had listed them. Nothing reaches the network.
     */
    fun addDemoHost(primary: String, name: String, sessions: List<SessionInfo>) {
        _primaryName.value = primary
        val c = Connection(null, scope)
        c.pretendOnline()
        val h = ExtraHost(DEMO_HOST_TICKET, name, c, null)
        h.didList(sessions)
        _extras.value = _extras.value + h
        publish()
    }

    // Relays (Settings → Relays)

    /** Every computer paired, for the relay screen: the primary first. None in the demo: its computer is not there to move. */
    val hostRefs: List<HostRef>
        get() {
            if (isDemo) return emptyList()
            val primary = connection.ticket.value?.let { HostRef("", _primaryName.value, relays.relayOf(it)?.url) }
            return listOfNotNull(primary) + _extras.value.map { HostRef(it.host, it.name.value, relays.relayOf(it.ticket)?.url) }
        }

    // Our relays' license (Settings → Relays → Mau relay)

    private val _license = MutableStateFlow<Standing?>(null)
    /** Where this phone stands with our relays, as the server last said (null: not asked yet). */
    val license: StateFlow<Standing?> = _license
    private var licenseAsked = 0L
    /** Where the license is bought: RuStore, a test's fake, or none (a test without MAU_DEMO_PRICE). */
    var licenseStore: LicenseStore? = null
    private val _licensePrice = MutableStateFlow<String?>(null)
    /** The license's price, once the store says this phone can buy it here; null: no purchase on offer. */
    val licensePrice: StateFlow<String?> = _licensePrice
    private val _purchaseBusy = MutableStateFlow(false)
    /** A purchase or restore under way. */
    val purchaseBusy: StateFlow<Boolean> = _purchaseBusy
    private val _purchaseUnsent = MutableStateFlow(prefs.rustorePurchaseUnsent && KeptPurchase.decode(prefs.rustorePurchase) != null)
    /** Bought, and the server has not had it yet: shown as bought meanwhile. */
    val purchaseUnsent: StateFlow<Boolean> = _purchaseUnsent

    /** The server would not take the purchase (not paid, refunded, the license full). */
    class PurchaseRefused : Exception("refused")
    /** MAU_DEMO_LICENSE: a standing for the UI tests, shown in the demo too; the server is not asked. */
    var pretendLicense: String? = null
        set(value) {
            field = value
            _license.value = value?.let { RelayStanding.pretend(it, System.currentTimeMillis() / 1000) }
        }

    /** Some computer is on our relay, and ours is in the list: the screens speak of its license. */
    val usesOurRelay: Boolean
        get() = pretendLicense != null || (!relays.state.value.hidesOurs && hostRefs.any { it.relay == null })

    /**
     * Asks our server where this phone stands, at most hourly unless `now`. Each of the phone's keys
     * towards a computer on our relay signs in turn (`relayLicense`), naming those computers and its
     * other keys, which join the license of the key that has one (a grant, or the license of the
     * computer that named it). Naming never licenses the phone: only a computer naming it does,
     * with its own key. Only public keys leave.
     */
    fun refreshLicense(now: Boolean = false) {
        if (pretendLicense != null || testMode || isDemo || !usesOurRelay) return
        val t = System.currentTimeMillis()
        if (!now && licenseAsked != 0L && t - licenseAsked < LICENSE_EVERY_MS) return
        if (licenseKeys() == null) return
        licenseAsked = t
        scope.launch {
            // The purchase goes along while the server has not said the phone is licensed.
            val kept = KeptPurchase.decode(prefs.rustorePurchase)?.takeIf { _purchaseUnsent.value || _license.value?.licensed != true }
            if (askLicense(kept) == null) licenseAsked = 0L
        }
    }

    /** The phone's keys towards the computers on our relay, and those computers; null: none, or a key not made yet. */
    private fun licenseKeys(): Pair<List<String>, List<String>>? {
        val links = listOfNotNull(connection.ticket.value?.let { it to connection }) + _extras.value.map { it.ticket to it.connection }
        val ours = links.filter { relays.relayOf(it.first) == null }
        // Only keys there are: a link without one never reached the relay.
        val keys = ours.mapNotNull { it.second.storedKey() }
        if (keys.isEmpty() || keys.size != ours.size) return null
        return keys to ours.mapNotNull { Tickets.mac(it.first) }
    }

    /** Asks the server, with the RuStore purchase if given; its answer, or null when there was none (or nothing to ask with). */
    private suspend fun askLicense(purchase: RuStorePurchase?): Standing? {
        val (keys, hosts) = licenseKeys() ?: return null
        val answer = try {
            offMain { relayLicense(keys, hosts, purchase) }
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            return null
        }
        _license.value = answer
        if (purchase != null && KeptPurchase.decode(prefs.rustorePurchase) == purchase) {
            when {
                // Refused for good (not paid, refunded): not sent again; Restore can bring it back.
                !answer.licensed && answer.reason == REFUSED -> prefs.rustorePurchase = ""
                // Not checked yet (RuStore out of the server's reach, the payment not through): it goes again.
                !answer.licensed && answer.reason == NOT_CHECKED -> return answer
                // A server from before reads no purchase: kept, sent again, but no longer shown as bought.
            }
            prefs.rustorePurchaseUnsent = false
            _purchaseUnsent.value = false
        }
        return answer
    }

    /** Asks the store whether the license can be bought on this phone, and for how much. */
    fun loadLicensePrice() {
        val store = licenseStore ?: return
        scope.launch {
            _licensePrice.value = try {
                store.price()
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                Trace.event("rustore price: ${e.javaClass.simpleName}")
                null
            }
        }
    }

    /**
     * Buys the license in the store and hands it to the server, in the model's scope: a screen
     * that goes meanwhile (turned, left) must not lose a paid purchase. `done` gets true when
     * bought, false when the payment was closed, or the failure.
     */
    fun buyLicense(dark: Boolean, done: (Result<Boolean>) -> Unit) {
        scope.launch { done(runCatchingOf { buyLicense(dark) }) }
    }

    /** `restoreLicense` in the model's scope; `done` gets false when there was nothing to restore. */
    fun restoreLicense(done: (Result<Boolean>) -> Unit) {
        scope.launch { done(runCatchingOf { restoreLicense() }) }
    }

    private suspend fun runCatchingOf(block: suspend () -> Boolean): Result<Boolean> = try {
        Result.success(block())
    } catch (e: kotlinx.coroutines.CancellationException) {
        throw e
    } catch (e: Exception) {
        Result.failure(e)
    }

    /**
     * Buys the license in the store and hands it to the server; false when the payment was closed.
     * Throws when the store fails, or `PurchaseRefused` when the server will not take it. Without
     * an answer from the server it is bought all the same, and goes with the next ask.
     */
    suspend fun buyLicense(dark: Boolean): Boolean = purchasing { store ->
        store.buy(dark)?.let { take(it); true } ?: false
    }

    /** The purchase made before, from the store to the server; false when there is none. */
    suspend fun restoreLicense(): Boolean = purchasing { store ->
        store.restore()?.let { take(it); true } ?: false
    }

    private suspend fun purchasing(block: suspend (LicenseStore) -> Boolean): Boolean {
        val store = licenseStore ?: return false
        if (_purchaseBusy.value) return false
        _purchaseBusy.value = true
        try {
            return block(store)
        } finally {
            _purchaseBusy.value = false
        }
    }

    private suspend fun take(p: RuStorePurchase) {
        prefs.rustorePurchase = KeptPurchase.encode(p)
        prefs.rustorePurchaseUnsent = true
        _purchaseUnsent.value = true
        if (pretendLicense != null) {
            // The tests' server: it takes any purchase.
            pretendLicense = "licensed"
            prefs.rustorePurchaseUnsent = false
            _purchaseUnsent.value = false
            return
        }
        val answer = askLicense(p) ?: return
        licenseAsked = System.currentTimeMillis()
        if (!answer.licensed && answer.reason != null && answer.reason != NOT_CHECKED) throw PurchaseRefused()
    }

    /**
     * A key the phone throws away (Forget, another computer paired) leaves the license it may be
     * under, signed by itself, so the next key has its place (ios/App/AppModel.swift's
     * `releaseNow`). Only for a link on our relay: nothing goes to our server about a key that
     * never was there. Best effort.
     */
    private fun releaseKey(key: String?, ticket: String) {
        if (key?.length != 64 || testMode || isDemo || relays.relayOf(ticket) != null) return
        scope.launch { runCatching { offMain { releaseRelayLicense(key) } } }
    }

    /** Moves computer `id` ("": the primary) to `relay` (null: ours); this phone follows it there. */
    suspend fun moveHost(id: String, relay: Relay?) {
        val link = if (id.isEmpty()) connection else _extras.value.firstOrNull { it.host == id }?.connection
        val mau = link?.mau ?: throw MauException.Unreachable()
        offMain { mau.moveHost(relay) }
    }

    /**
     * The core's requests are awaited off the main thread: under a Compose UI test the
     * continuation would otherwise run on the core's callback thread, which then cannot detach.
     */
    private suspend fun <T> offMain(block: suspend () -> T): T = withContext(Dispatchers.IO) { block() }

    /** What the computer answered, or nothing when it could not; a cancelled request stays cancelled. */
    private suspend fun <T> orNone(block: suspend () -> List<T>): List<T> = try {
        block()
    } catch (e: kotlinx.coroutines.CancellationException) {
        throw e
    } catch (e: Exception) {
        emptyList()
    }

    // The guide (GuideScreen)

    private val _showingGuide = MutableStateFlow(false)
    /** The guide in place of the pairing screen: on the first launch only. */
    val showingGuide: StateFlow<Boolean> = _showingGuide
    /** The guide's last page asked to scan: the pairing screen opens the scanner at once. */
    var scanOnPairing = false

    /** Whether this launch opens on the guide: once, and never on a phone that had a computer before the guide came, which counts as having seen it. */
    fun guideAtLaunch(paired: Boolean): Boolean {
        if (prefs.guideSeen) return false
        if (paired) {
            prefs.guideSeen = true
            return false
        }
        return true
    }

    /** The guide is done with, however it closed: it does not come back by itself. */
    fun closeGuide(scan: Boolean = false) {
        prefs.guideSeen = true
        // Only the pairing screen takes it: kept over the sessions, it would open the scanner the next time a computer is added.
        scanOnPairing = scan && connection.ticket.value == null && _extras.value.isEmpty()
        _showingGuide.value = false
    }

    // New session (NewSessionScreen)

    /** The computer New Session works on: null for the primary, or another's 16 hex digits. */
    var newSessionHost: String?
        get() = (backend as? LiveBackend)?.newSessionHost
        set(value) {
            (backend as? LiveBackend)?.newSessionHost = value
        }

    suspend fun folders(): List<String> = offMain { backend.folders() }
    /** The computers asked for their capabilities since their link came up ("" the primary). */
    private val capsAsked = mutableSetOf<String>()

    /** A computer's link is up: it is asked what its agents and holders are, once per link. */
    private fun capabilitiesOnline(host: String?, state: ConnState) {
        if (state !is ConnState.Online || !capsAsked.add(host ?: "")) return
        scope.launch { if (!refreshCapabilities(host)) capsAsked.remove(host ?: "") }
    }

    /**
     * Asks `host` (null: the primary) for its agents, models and holders; the screens draw them
     * from `Catalog`. New Session and Session settings ask again for fresh models.
     */
    suspend fun refreshCapabilities(host: String?): Boolean = try {
        val c = offMain { backend.capabilities(host) }
        // The demo's stand in for a while and are never kept.
        if (backend is DemoBackend) Catalog.shared.demo = c else Catalog.shared.set(c, host)
        true
    } catch (e: Exception) {
        if (e is kotlinx.coroutines.CancellationException) throw e
        false
    }
    /** Herdr's spaces, for opening a new session in one; empty without Herdr. */
    /** Herdr's spaces and the holders a new session can start in; none of either when the computer does not answer. */
    suspend fun places(): Places = try { offMain { backend.places() } } catch (e: kotlinx.coroutines.CancellationException) { throw e } catch (_: Exception) { Places(emptyList(), null, null) }
    /** The folders in `path` on the computer ("" = home). */
    suspend fun dir(path: String): Dir = offMain { backend.dir(path) }
    /** Conversations that can be picked up again. */
    suspend fun recent(): List<PastSession> = orNone { offMain { backend.recent() } }

    /**
     * Starts an agent; returns its session's id. `space`: the Herdr space to open it in (null:
     * where `cwd` already runs). `holder`: where (`Places.starts`; null: the computer picks).
     * `spaceName`: the name of the space made for it, when `space` is "new".
     * `host`: the computer (null: the primary). It shows in the list at once, until the computer
     * lists it.
     */
    suspend fun newSession(agent: String, cwd: String, prompt: String?, resume: String? = null, space: String? = null, model: String? = null, holder: String? = null, spaceName: String? = null, host: String? = null): String {
        val id = offMain { backend.newSession(agent, cwd, prompt, resume, space, model, holder, spaceName, host) }
        Telemetry.shared.track(
            Telemetry.Event.SessionCreated(
                agent = Telemetry.Agent.of(agent),
                resumed = resume != null,
                withPrompt = !prompt.isNullOrEmpty(),
            ),
        )
        // A new session: what is kept under its id belongs to an earlier one (Herdr gives pane ids out again).
        val store = store(id)
        store.startedAnew()
        // The first message shows at once, as one already on the computer; the transcript's copy takes its place.
        if (!prompt.isNullOrEmpty() && resume == null) store.updateOutbox(store.outbox + Outgoing.new(prompt, deliveredAt = System.currentTimeMillis()))
        if (list.info(id) == null) {
            val now = System.currentTimeMillis()
            val onHost = host(id)
            val neighbour = sessions.value.firstOrNull { it.space != null && it.space == space && HostID.host(it.id) == onHost?.host }
            val folder = onHost?.let { "${it.name.value} · ${Format.folder(cwd)}" } ?: Format.folder(cwd)
            list.set(
                listOf(
                    SessionInfo(
                        id = id, backend = "", agent = agent, title = Format.folder(cwd), cwd = cwd, status = Status.WORKING,
                        activityMs = now, hasChat = false, lastMessageMs = now, lastReplyMs = 0, seenMs = 0,
                        group = neighbour?.group ?: folder, space = space, spaceOrder = neighbour?.spaceOrder ?: 0u,
                    ),
                ) + sessions.value,
            )
        }
        return id
    }

    /** A screen to open over the sessions at launch (MAU_OPEN_ROUTE, debug builds); taken once. */
    var openAtLaunch: String? = null

    // Files the agents made (FileScreen, SessionFilesScreen)

    /** A session's chat as it is on screen, for its files; the session screen fills it in. The demo's are its seeds. */
    var chatOf: (String) -> List<com.relsett.mau.core.ChatItem> = { id -> (backend as? DemoBackend)?.seeds?.get(id)?.items ?: emptyList() }

    // The log (Settings → Help)

    private val _verboseLog = MutableStateFlow(prefs.verboseLog)
    /** Verbose connection logging into the core's log. */
    val verboseLog: StateFlow<Boolean> = _verboseLog

    fun setVerboseLog(on: Boolean) {
        prefs.verboseLog = on
        _verboseLog.value = on
        setDebugLogging(on)
    }

    /** The core's log as a file to share. */
    suspend fun logFile(dir: File): File = withContext(Dispatchers.IO) {
        File(dir, "log").also { it.mkdirs() }.let { d ->
            File(d, "mau-log.txt").also { it.writeText(debugLog()) }
        }
    }
    // The session screens (ios/App/AppModel.swift: Watching, Messages)

    private val _path = MutableStateFlow<List<String>>(emptyList())
    /** The session screens open, in order ("<id>#<agent>" for a subagent's): every one of them is watched. */
    val path: StateFlow<List<String>> = _path
    /** The session on screen. */
    val visible: String? get() = _path.value.lastOrNull()
    /** The session whose screen is the one on top, with nothing over it (Files, Settings…); null otherwise. Read by the messaging service too. */
    @Volatile var onTop: String? = null
    /** Sessions to open, asked for from outside the screens (a test's MAU_DEMO_OPEN): the screens open them and set it back to null. */
    val toOpen = MutableStateFlow<List<String>?>(null)
    /** A session to open by itself over the list (a notification tapped), as `toOpen`. */
    val toOpenAlone = MutableStateFlow<String?>(null)
    init {
        // The files list (SessionFilesScreen) reads the live chat; the demo's seeds before its chat plays.
        val seeds = chatOf
        chatOf = { id -> store(id).items.ifEmpty { seeds(id) } }
    }

    /** The sessions watched now. */
    private var watched = emptySet<String>()
    /** Where the next session opened came from (`openFromNotification`); the list, unless said. */
    private var openingFrom: Telemetry.OpenSource? = null
    /** Back from the background, the link not yet checked: the sessions watched then, per computer (null: the primary). */
    private val awake = HashMap<String?, Set<String>>()

    fun store(id: String): SessionStore = list.stores.store(id)
    fun info(id: String): SessionInfo? = list.info(id)

    /** The computer of the session has not answered for a while: what shows may be old (as it changes). */
    fun lostFlow(id: String): StateFlow<Boolean> = link(id).lost

    /** The session's computer is there now (the demo's always is). */
    fun reaches(id: String): Boolean = isDemo || link(id).state.value is ConnState.Online

    /** The session screens now on the back stack, in order. */
    fun showing(ids: List<String>) {
        if (ids == _path.value) return
        _path.value = ids
        syncWatches()
    }

    /** Every screen in `path` watches its session; one that closes stops. */
    private fun syncWatches() {
        val now = _path.value.toSet()
        for (id in watched - now) {
            val s = store(id)
            stopWatch(s)
            // Memory goes back to the newest items once the screen has slid away.
            scope.launch {
                delay(800)
                if (id !in watched) s.releaseEarlier()
            }
        }
        for (id in now - watched) {
            if ('#' !in id) {
                Telemetry.shared.track(
                    Telemetry.Event.SessionOpened(
                        from = openingFrom ?: Telemetry.OpenSource.LIST,
                        status = Telemetry.SessionState.of(info(id)?.let { list.steadyStatus(it) }),
                    ),
                )
            }
            startWatch(store(id))
        }
        openingFrom = null
        watched = now
        list.stores.evict(keeping = now)
    }

    private fun stopWatch(s: SessionStore) {
        s.saveChat()
        s.watcher?.stop()
        s.watcher = null
        s.generation += 1
    }

    private fun startWatch(s: SessionStore) {
        s.watcher?.stop()
        s.generation += 1
        s.watcher = null
        val watcher = backend.watch(s.id, s.chatFrom, s.chatKey, SessionBridge(s)) ?: return
        s.gone = false
        s.fresh = false
        s.watchStarted = System.currentTimeMillis()
        s.watcher = watcher
    }

    /** "Earlier" past what is kept: the watch starts over further back, and what it brings stays while the session is open. */
    fun loadEarlier(s: SessionStore) {
        val first = s.items.firstOrNull()?.idx ?: return
        if (first == 0uL || s.watcher == null) return
        val from = if (first > SessionStore.CACHED.toULong()) first - SessionStore.CACHED.toULong() else 0uL
        s.floor = from
        s.resume = from
        startWatch(s)
    }

    /** The links' news for the watches: a new core object starts them over; a link down makes what shows stale. */
    private fun watchLinks() {
        watchLink(connection, null)
        (backend as? LiveBackend)?.contextHost = { visible?.let(HostID::host) }
    }

    private fun watchLink(c: Connection, host: String?) {
        c.onConnect = {
            for (id in watched) if (HostID.host(id) == host) startWatch(store(id))
            pushesOnConnect()
        }
        c.onDown = {
            capsAsked.remove(host ?: "")
            awake.remove(host)
            for (s in list.stores.loaded) if (s.fresh && HostID.host(s.id) == host) s.fresh = false
        }
    }

    /** Back from the background: until the computer answers, what its sessions show may be behind. */
    private fun awoke(host: String?) {
        awake[host] = watched.filter { HostID.host(it) == host }.toSet()
        for (s in list.stores.loaded) if (HostID.host(s.id) == host) s.fresh = false
    }

    /**
     * The computer answered after a wake and the link never dropped: the watches ran all along
     * and what they sent meanwhile is here, so what shows is current.
     */
    private fun confirmed(host: String?, state: ConnState) {
        if (state !is ConnState.Online) return
        val open = awake.remove(host) ?: return
        for (id in open.intersect(watched)) store(id).fresh = true
    }

    /** How a message's delivery ended. */
    sealed interface Delivery {
        data object Delivered : Delivery
        /** It stays in the outbox with a Retry; why it did not go. */
        data class Failed(val why: String) : Delivery
    }

    /** MAU_TEST_PHOTO: the composer starts with a picture attached (UI tests). */
    var testPhoto = false

    /** Words for what went wrong (set at launch: they come from the app's resources). */
    var describe: (Throwable) -> String = { it.message ?: it.javaClass.simpleName }

    /**
     * Puts a message (and its attachments, names in `Uploads`) at the end of the session's
     * outbox and delivers it. A command the agent asked you to run, a setting's slash command and
     * what you type all go this way: nothing is lost.
     */
    fun send(text: String, s: SessionStore, images: List<String> = emptyList(), input: Telemetry.Input = Telemetry.Input.TYPED): Deferred<Delivery>? {
        Telemetry.shared.track(
            Telemetry.Event.MessageSent(
                input = input,
                images = Telemetry.Count.of(images.size),
                agent = Telemetry.Agent.of(info(s.id)?.agent ?: ""),
            ),
        )
        val o = Outgoing.new(text, images.ifEmpty { null }, s.instance)
        s.updateOutbox(s.outbox + o)
        return deliver(o.id, s)
    }

    /**
     * A dictation finished after its session's screen closed (`Dictation.elsewhere`): sent there
     * with the draft before it, as Send would have, or left in the draft when dictations wait for edits.
     */
    fun dictated(spoken: String, id: String, sendAtOnce: Boolean) {
        val s = store(id)
        val text = Dictation.append(spoken, s.draft)
        if (!sendAtOnce) {
            s.draft = text
            return
        }
        s.draft = ""
        send(text.trimEnd('\n'), s, input = Telemetry.Input.VOICE)
    }

    /** Sends a failed message again, as of now. */
    fun retry(id: java.util.UUID, s: SessionStore): Deferred<Delivery>? {
        if (!s.retrying(id)) return null
        Telemetry.shared.track(Telemetry.Event.MessageRetried)
        return deliver(id, s)
    }

    /**
     * The outcome goes to the session's store as it is when the delivery ends (`stores.current`):
     * the one it started from may have been let go and made again from disk meanwhile.
     */
    private fun deliver(id: java.util.UUID, s: SessionStore): Deferred<Delivery>? {
        val o = s.outbox.firstOrNull { it.id == id } ?: return null
        SessionStore.inFlight += id
        return scope.async {
            try {
                val remote = (o.remote ?: emptyList()).toMutableList()
                val images = o.images ?: emptyList()
                // Each one kept as it goes up: a retry uploads only the ones still missing.
                for (name in images.drop(remote.size)) {
                    val path = offMain { backend.upload(name, Uploads.file(name)?.path ?: name, s.id) }
                    if (path.isNotEmpty()) s.storage?.let { st -> st.uploads = st.uploads + (path.substringAfterLast('/') to name) }
                    remote += path
                    val box = list.stores.current(s)
                    box.updateOutbox(box.outbox.map { if (it.id == id) it.copy(remote = remote.toList()) else it })
                }
                val text = (listOf(o.text) + remote).filter { it.isNotEmpty() }.joinToString("\n\n")
                offMain { backend.send(text, s.id, o.sentMs ?: System.currentTimeMillis()) }
                // An agent whose chat the computer reads writes one, even if it is not there yet (a new session is listed as theirs from the start).
                val known = info(s.id)
                val chats = known?.let { Catalog.shared.agent(it.agent, HostID.host(s.id))?.chat } ?: false
                list.stores.current(s).delivered(id, chatless = known?.let { !it.hasChat && !chats } ?: true)
                Uploads.delivered(images)
                Delivery.Delivered
            } catch (e: Exception) {
                if (e is kotlinx.coroutines.CancellationException) throw e
                Telemetry.shared.track(Telemetry.Event.MessageFailed(Telemetry.Reason.of(e)))
                val why = describe(e)
                list.stores.current(s).failed(id, why)
                Delivery.Failed(why)
            } finally {
                SessionStore.inFlight -= id
            }
        }
    }

    /** Picks a choice of the question the session asks. */
    fun answer(choice: com.relsett.mau.core.Choice, s: SessionStore) {
        val question = s.question
        scope.launch { runCatching { answer(choice.key, question, s) } }
    }

    /**
     * Picks choice `key` of the question the session asks (`question`: its text, which the
     * computer checks it still asks). Throws when that did not reach the computer.
     */
    suspend fun answer(key: String, question: String?, s: SessionStore) {
        Telemetry.shared.track(Telemetry.Event.QuestionAnswered(Telemetry.AnswerKind.CHOICE))
        s.pendingChoice = key
        try {
            // As an answer, not a key: the computer walks the cursor to an option of a list
            // without numbers (Claude's folder-trust question).
            offMain { backend.answer(key, question, s.id) }
        } catch (e: Exception) {
            if (s.pendingChoice == key) s.pendingChoice = null
            throw e
        }
    }

    /** False when the computer took the answers but the question stayed open. */
    suspend fun answerForm(form: QuestionForm, answers: List<com.relsett.mau.core.FormAnswer>, s: SessionStore): Boolean {
        Telemetry.shared.track(Telemetry.Event.QuestionAnswered(Telemetry.AnswerKind.FORM))
        return s.submitForm(form) { offMain { backend.answerForm(answers, form.requestId, s.id) } }
    }

    /** Claude takes your queued messages now instead of when its turn ends: what it runs moves to the background. */
    fun sendNow(s: SessionStore) {
        scope.launch { runCatching { offMain { backend.key("SendNow", s.id) } } }
    }

    /** Suggestions for the word being typed: the computer's list, or (offline, in the demo) the agent's usual commands. */
    suspend fun complete(word: String, s: SessionStore, agent: String): List<com.relsett.mau.core.Completion> {
        try {
            return offMain { backend.complete(word, s.id) }
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
        }
        if (!word.startsWith("/")) return emptyList()
        val usual = Catalog.shared.agent(agent, HostID.host(s.id))?.commands.orEmpty()
        return usual.filter { it.startsWith(word.lowercase()) && it != word }
            .map { com.relsett.mau.core.Completion(it, it, "") }
    }

    /** Interrupts the agent's turn (Escape in its terminal). */
    fun stop(s: SessionStore) {
        Telemetry.shared.track(Telemetry.Event.AgentStopped)
        s.stopping = true
        scope.launch {
            runCatching {
                offMain { backend.key("Escape", s.id) }
                // If the agent ignores it, offer Stop again.
                delay(5_000)
            }
            s.stopping = false
        }
    }

    /** Switches Claude's permission mode. Throws what went wrong, for the settings to say. */
    suspend fun setMode(mode: String, s: SessionStore) {
        Telemetry.shared.track(Telemetry.Event.ModeChanged(Telemetry.Mode.of(mode)))
        offMain { backend.setMode(mode, s.id) }
    }

    /** The end of a background task's output on the computer. */
    suspend fun taskOutput(path: String): String = offMain { backend.taskOutput(path) }

    /** A picture on the computer of `session` an agent's message points at, as a file here. */
    suspend fun remoteImage(path: String, session: String): java.io.File? = try {
        offMain { backend.image(path, HostID.host(session)) }
    } catch (e: Exception) {
        if (e is kotlinx.coroutines.CancellationException) throw e
        null
    }

    /** Fetches the rest of a clipped tool call when it is opened. */
    fun loadFull(idx: ULong, s: SessionStore) {
        scope.launch { runCatching { offMain { backend.item(idx, s.id) } }.getOrNull()?.let(s::replace) }
    }

    // Kept across launches

    private fun storage(mac: String): MacStorage? = platform?.let { MacStorage(mac, it.storageRoot) }

    /** A primary computer given up (another took its place, or it never let the phone in): its data and its push key go. */
    private fun letGo(storage: MacStorage) {
        storage.wipe()
        connection.forgetPushKey(storage.mac)
    }

    /** Keeps the primary's ticket for the next launch. */
    private fun keep(ticket: String) {
        keptPrimary = ticket
        saveHosts()
    }

    /** The kept list could not be read at launch: nothing is written over it until it can. */
    private var hostsUnread = false

    private fun saveHosts() {
        val secrets = platform?.secrets ?: return
        if (testMode || hostsUnread) return
        val file = HostsFile(keptPrimary, _primaryName.value, _extras.value.map { HostsFile.Extra(it.ticket, it.name.value) })
        secrets.write(file.encode(), HostsFile.ACCOUNT)
    }

    /**
     * The computers kept from before. Unreadable (the Keystore failing for a moment), it is tried
     * again on wake; what was paired meanwhile stays, and the kept ones join it.
     */
    private fun loadHosts() {
        val secrets = platform?.secrets ?: return
        val kept = try {
            HostsFile.decode(secrets.read(HostsFile.ACCOUNT))
        } catch (e: SecretStore.Unavailable) {
            hostsUnread = true
            return
        }
        hostsUnread = false
        if (connection.ticket.value == null && switching == null) {
            kept.primaryName?.let { _primaryName.value = it }
            keptPrimary = kept.primary
            kept.primary?.let(::start)
        }
        for (e in kept.extras) if (_extras.value.none { it.host == Tickets.host(e.ticket) }) attach(newExtra(e.ticket, e.name))
        if (connection.ticket.value != keptPrimary || kept.extras.size != _extras.value.size) saveHosts()
    }

    /** Connects to the primary in `ticket` with its data as kept. */
    private fun start(ticket: String) {
        list.use(Tickets.host(ticket)?.let(::storage))
        primaryList = null
        connection.connect(ticket)
    }

    // Notifications (ios/App/Connection.swift: requestPush, didRegister)

    /** The keys computers seal pushes with; null where there is no push (the demo, tests, a build without Firebase). */
    private var pushKeys: PushKeys? = null
    /** Whether notifications may show now (the permission, and Mau's switch in Settings). */
    private var notificationsAllowed: () -> Boolean = { false }
    private var pushToken: String? = null
    /** The screen asks whether Mau may notify (Android 13+). Once, as iOS does: when a computer first connects (on iOS, the primary; here any, so a phone left with only other computers is asked too). */
    val askNotifications = MutableStateFlow(false)

    private fun pushesOnConnect() {
        if (pushKeys == null) return
        if (!prefs.notificationsAsked && android.os.Build.VERSION.SDK_INT >= 33 && !notificationsAllowed()) askNotifications.value = true
        else refreshPush()
    }

    /** The screen is asking: not again. */
    fun askingNotifications() {
        prefs.notificationsAsked = true
        askNotifications.value = false
    }

    /** Every computer gets this phone's token, when notifications may show (iOS registers only once they are allowed). */
    fun refreshPush() {
        if (pushKeys == null || !notificationsAllowed()) return
        Push.token(::pushTokenChanged)
    }

    fun pushTokenChanged(token: String) {
        if (pushKeys == null || !notificationsAllowed()) return
        pushToken = token
        connection.registerPush(token)
        _extras.value.forEach { it.connection.registerPush(token) }
    }

    /** A notification was tapped: its session opens over the list. `host`: the computer whose key opened it. */
    fun openFromNotification(host: String, session: String, checkQuestion: Boolean = false) {
        val id = notificationTarget(host, session) ?: return
        if (checkQuestion) {
            val s = store(id)
            s.checkQuestion = true
            if (id in watched) startWatch(s)
        }
        if (onTop != id) {
            openingFrom = Telemetry.OpenSource.NOTIFICATION
            toOpenAlone.value = id
        }
    }

    /** The id here of session `session` of computer `host` (16 hex); null for a computer no longer paired. */
    fun notificationTarget(host: String, session: String): String? =
        notificationTarget(host, session, connection.ticket.value?.let(Tickets::host) ?: list.storage?.mac, _extras.value.map { it.host })

    // App life

    private var didAppear = false

    /** The app came on screen for the first time since it was launched. */
    fun appeared(engine: VoiceEngine) {
        if (didAppear) return
        didAppear = true
        Telemetry.shared.track(
            Telemetry.Event.AppStarted(
                paired = connection.ticket.value != null || _extras.value.isNotEmpty(),
                engine = engine,
                notifications = notificationsAllowed(),
            ),
        )
        Telemetry.shared.trackActiveDay()
    }

    fun wake() {
        Telemetry.shared.trackActiveDay()
        if (hostsUnread) loadHosts()
        // The Keystore may have failed at launch.
        relays.ready()
        _extras.value.forEach { if (it.connection.wake()) awoke(it.host) }
        if (connection.wake()) awoke(null)
        // Notifications may have been turned on in Settings meanwhile.
        refreshPush()
        refreshLicense()
    }

    fun didEnterBackground() {
        list.stores.saveAll()
        connection.didEnterBackground()
        _extras.value.forEach { it.connection.didEnterBackground() }
        Telemetry.shared.flushInBackground()
    }

    /** The network changed: every link looks for its computer again at once. */
    fun networkChanged() {
        connection.networkChanged()
        _extras.value.forEach { it.connection.networkChanged() }
    }

    /** Lets everything go (a test's launch replaces the model). */
    fun close() {
        onClose()
        _demo.value?.close()
        connection.disconnect()
        _extras.value.forEach { it.connection.disconnect() }
        scope.cancel()
    }

    companion object {
        const val ADMISSION_MS = 30_000L

        /** The primary's sessions keep their ids, another computer's are qualified with it (`HostID`); a computer not paired has none. */
        fun notificationTarget(host: String, session: String, primary: String?, others: List<String>): String? = when {
            session.isEmpty() -> null
            host == primary -> session
            host in others -> HostID.qualify(session, host)
            else -> null
        }

        /** How often the phone asks where it stands with our relays. */
        const val LICENSE_EVERY_MS = 3_600_000L
        /** The server's reasons for a purchase (push/license.go, push/rustore.go): refused, or not checked yet. */
        private const val REFUSED = "BadTransaction"
        private const val NOT_CHECKED = "StoreUnreachable"

        /** The demo's second computer (MAU_DEMO_HOSTS): a code nobody has. */
        const val DEMO_HOST_TICKET = "mau1:5e7e5e7e5e7e5e7e" + "000000000000000000000000000000000000000000000000"

        /** The demo: nothing in it reaches the network, nothing is kept. */
        fun demoModel(
            ru: Boolean, empty: Boolean = false, lost: Boolean = false, hosts: Boolean = false,
            prefs: Prefs = Prefs(null), slowRecent: Boolean = false, flags: Set<String> = emptySet(),
        ): AppModel {
            val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
            val list = SessionList()
            val m = AppModel(Connection(null, scope), list, DemoBackend(list, ru, slowRecent, flags, scope), null, scope, prefs = prefs)
            m.ru = ru
            DemoBackend.stage(m, ru, empty, lost, flags)
            if (hosts) DemoBackend.stageHost(m, ru)
            return m
        }

        /** The app as launched: the demo (tests), or the computers paired. */
        fun launch(context: Context, launch: Launch): AppModel {
            val ru = context.resources.configuration.locales[0].language == "ru"
            val kept = Prefs(context.getSharedPreferences("mau", Context.MODE_PRIVATE))
            setDebugLogging(kept.verboseLog)
            // A test's launch (in the owner's app, on the owner's phone) remembers nothing of its own.
            val prefs = if (launch.isTest) Prefs(null) else kept
            // MAU_TRACE=1 alone still runs telemetry against the user's real preferences (respecting opt-out).
            val telemetryPrefs = if (launch.copy(trace = false) != Launch()) Prefs(null) else kept
            Telemetry.shared.start(telemetryPrefs, launch)
            // A test's launch keeps no computer's capabilities of its own either.
            Catalog.shared = Catalog(if (launch.isTest) null else Catalog.Prefs(context.getSharedPreferences("mau", Context.MODE_PRIVATE)))
            Trace.start(context, launch.trace)
            RemoteImages.dir = java.io.File(context.cacheDir, "remote-images")
            Uploads.root = java.io.File(context.noBackupFilesDir, "uploads")
            SessionStore.notInChat = context.getString(R.string.not_in_chat)
            if (launch.demo) {
                return demoModel(ru, launch.demoEmpty, launch.demoLost, launch.demoHosts, prefs, launch.demoSlowRecent, launch.demoFlags).also { m ->
                    m.openAtLaunch = launch.openRoute
                    m.pretendLicense = launch.demoLicense
                    m.licenseStore = launch.demoPrice?.let(::DemoStore)
                    m.describe = { it.sayFor(context) }
                    m.testPhoto = launch.testPhoto
                    if (launch.open.isNotEmpty()) m.toOpen.value = launch.open
                }
            }
            val noBackup = context.noBackupFilesDir
            val platform = Platform(
                SecretStore.keystore(noBackup),
                // A test's computers keep their data apart from the owner's.
                if (launch.testMode) java.io.File(noBackup, "test-macs") else MacStorage.root(noBackup),
                context.getString(R.string.host_default),
                context.getString(R.string.server_default),
            )
            val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
            // Tests pair with hosts of their own under an identity of their own: on the owner's
            // phone they run in the owner's app, and forgetting a test host must leave the
            // identity the owner's computer knows.
            // A test's launch keeps its relays in memory so it cannot alter the owner's list.
            val relays = RelayList(if (launch.testMode) null else platform.secrets)
            // A test's launch gets no pushes: they are the owner's app's.
            val pushKeys = if (Push.configured && !launch.isTest) PushKeys(platform.secrets) else null
            val connection = Connection(platform.secrets, scope, if (launch.testMode) "phone-key.test" else "phone-key", LinkSetup(relays, pushKeys))
            val m = AppModel(
                connection, SessionList(), LiveBackend(connection), platform, scope, launch.testMode, launch.admissionMs ?: ADMISSION_MS,
                relays, prefs,
            )
            m.describe = { it.sayFor(context) }
            m.testPhoto = launch.testPhoto
            m.pushKeys = pushKeys
            m.notificationsAllowed = { Push.allowed(context) }
            // Attachments of messages that never went and are gone from every outbox.
            val unsent = listOf(MacStorage.root(noBackup), java.io.File(noBackup, "test-macs")).map(MacStorage::unsentUploads)
            if (unsent.none { it == null }) Uploads.prune(unsent.flatMap { it!! }.toSet())
            m.ru = ru
            if (launch.testMode) {
                launch.ticket?.let { t ->
                    val code = Tickets.parse(t)!!
                    code.name?.let { m._primaryName.value = it }
                    m.start(code.ticket)
                }
                launch.ticket2?.let { t -> m.attach(m.newExtra(Tickets.parse(t)!!.ticket, launch.ticket2Name ?: platform.extraName)) }
            } else {
                m.loadHosts()
            }
            m.isTest = launch.isTest
            m.pretendLicense = launch.demoLicense
            // RuStore takes payments only from an APK signed like the one in its console (the
            // release key): a debug build offers none, and a test's launch never asks it.
            m.licenseStore = launch.demoPrice?.let(::DemoStore) ?: RuStore(context).takeIf { launch.rustore || (!BuildConfig.DEBUG && !launch.isTest) }
            // A test's launch shows it only when asked (MAU_SHOW_GUIDE=1).
            m.openAtLaunch = launch.openRoute
            m._showingGuide.value = launch.showGuide ?: (!launch.testMode && m.guideAtLaunch(paired = m.ticket.value != null || m.extras.value.isNotEmpty() || m.hostsUnread))
            m.watchNetwork(context)
            return m
        }
    }

    /** Hears of network changes, so the core looks for the computers again at once. */
    private fun watchNetwork(context: Context) {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return
        val main = Handler(Looper.getMainLooper())
        val callback = object : ConnectivityManager.NetworkCallback() {
            // The network there already is reported at once: that is not a change. One that
            // comes after none (the app started offline) is, and so is another one under a VPN.
            private val current = cm.activeNetwork.let { DefaultNetwork(it, DefaultNetwork.transports(it?.let(cm::getNetworkCapabilities))) }

            override fun onAvailable(network: Network) {
                if (current.now(network, null)) main.post { networkChanged() }
            }

            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                if (current.now(network, DefaultNetwork.transports(caps))) main.post { networkChanged() }
            }

            override fun onLost(network: Network) {
                if (current.lost(network)) main.post { networkChanged() }
            }
        }
        runCatching { cm.registerDefaultNetworkCallback(callback) }
        onClose = { runCatching { cm.unregisterNetworkCallback(callback) } }
    }
}
