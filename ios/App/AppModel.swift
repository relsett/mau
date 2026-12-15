import os
import Foundation
import Observation
import SwiftUI
import UIKit
import UserNotifications

/// What the screens use: the link to the Mac (`Connection`), its sessions (`SessionList`) and
/// what you do with them, through a `Backend` (the Mac, or the demo).
@Observable @MainActor
final class AppModel {
    let connection: Connection
    let list: SessionList
    @ObservationIgnored let backend: any Backend
    /// The computers paired besides the primary one (`connection`'s), see `ExtraHost`.
    private(set) var extras: [ExtraHost] = []
    /// The pairing screen is up to add a host, not to replace the primary.
    var addingHost = false
    /// A host just scanned, until it lets the phone in: the pairing screen says it is connecting.
    private(set) var connectingHost: String?
    /// A host that has just let the phone in: the pairing sheet says so until it closes.
    var connectedHost: String?
    /// The first host's name in the list of hosts: the one its code says ("#MacBook-Pro"), or yours.
    var primaryName: String = UserDefaults.standard.string(forKey: "primaryName") ?? String(localized: "Host") {
        didSet { if !testMode { UserDefaults.standard.set(primaryName, forKey: "primaryName") } }
    }
    /// What the primary listed last since launch (nil: nothing yet, its cache stands).
    @ObservationIgnored private var primaryList: [SessionInfo]?
    /// The screens open: session ids ("id#agent" for a subagent). Every one of them is watched.
    var path: [String] = [] { didSet { if path != oldValue { syncWatches() } } }
    /// The speech engine sheet (from the menu, or when dictation is not set up yet).
    var showVoiceSettings = false {
        didSet { if showVoiceSettings && !oldValue { Telemetry.shared.track(.voiceSettingsOpened) } }
    }
    /// The app's one model, for the watch's requests (they can wake the app in the background).
    @ObservationIgnored static weak var current: AppModel?
    /// The Mac turned this phone away and you chose to scan a new code.
    var repairing = false
    /// The guide (GuideView) in place of the pairing screen: on the first launch only.
    var showingGuide = false
    /// The guide's last page asked to scan: the pairing screen opens the scanner at once.
    var scanOnPairing = false
    /// Verbose connection logging into the shared log.
    var verboseLog = UserDefaults.standard.bool(forKey: "debugLog") {
        didSet {
            UserDefaults.standard.set(verboseLog, forKey: "debugLog")
            setDebugLogging(on: verboseLog)
        }
    }

    @ObservationIgnored private var watched: Set<String> = []
    /// Sessions the watch reads, until when: watched as if on screen meanwhile.
    @ObservationIgnored private var peeking: [String: Date] = [:]
    /// Ticket came from the launch environment (UI tests): don't persist it.
    @ObservationIgnored private var testMode = false

    nonisolated static let log = Logger(subsystem: "app.mau", category: "session")
    /// A ticket, with its relay if the host is not on ours (`?relay=…`).
    static let ticketPattern = /mau1:[0-9a-f]{64}(?:-[0-9a-f]{32})?(?:\?[^#\s]*)?/

    /// The app as launched: the demo (MAU_DEMO=1, debug builds), or the paired Mac.
    convenience init() {
        #if DEBUG
        if let l = ProcessInfo.processInfo.environment["MAU_DEMO_LICENSE"] {
            // MAU_DEMO_FRESH=1: as if the last day's line was never closed.
            if ProcessInfo.processInfo.environment["MAU_DEMO_FRESH"] == "1" { UserDefaults.standard.removeObject(forKey: "trialBannerClosed") }
            RelayLicense.shared.pretend(l)
        }
        if ProcessInfo.processInfo.environment["MAU_DEMO"] == "1" {
            let list = SessionList()
            self.init(connection: Connection(askForPush: false), list: list, backend: DemoBackend(list: list))
            DemoBackend.stage(self)
            return
        }
        #endif
        // Our relays: the list fetched last, then a fresh one every few hours (the core keeps it).
        let relayList = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("relays")
        startRelayList(dir: relayList.path)
        #if DEBUG
        // Tests pair with hosts of their own under an identity of their own: UI tests on the real
        // phone run in the owner's app, and forgetting a test host must leave the identity the
        // owner's Mac knows.
        let account = ProcessInfo.processInfo.environment["MAU_TICKET"]?.firstMatch(of: Self.ticketPattern) != nil ? "phone-key.test" : "phone-key"
        #else
        let account = "phone-key"
        #endif
        let connection = Connection(askForPush: true, keyAccount: account)
        self.init(connection: connection, list: SessionList(), backend: LiveBackend(connection: connection))
        setDebugLogging(on: verboseLog)
        connection.startMonitoring()
        RelayLicense.shared.identity = { [weak self] in self?.licenseIdentity() }
        RelayLicense.shared.startListening()
        LocalWhisper.shared.app = self
        KeptDictations.app = self
        TapTrace.install()
        NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.becameActive() }
        }
        #if DEBUG
        let env = ProcessInfo.processInfo.environment
        if let t = env["MAU_TICKET"], let match = t.firstMatch(of: Self.ticketPattern) {
            testMode = true
            connection.askForPush = false
            // The host's name after "#", as a scan would take it (not kept: test mode).
            if let name = t.split(separator: "#").dropFirst().first, !name.isEmpty { primaryName = String(name) }
            start(String(match.output))
            // MAU_TICKET2: a second computer (UI tests of several computers).
            if let t2 = env["MAU_TICKET2"], let m2 = t2.firstMatch(of: Self.ticketPattern) {
                attach(ExtraHost(ticket: String(m2.output), name: env["MAU_TICKET2_NAME"] ?? ExtraHost.defaultName))
            }
            // MAU_OPEN=<session id>: open it at once (checks against a real Mac).
            if let open = env["MAU_OPEN"] { path = [open] }
            // MAU_TEST_REPAIR=1: the pairing screen over the paired Mac, as if you chose to scan
            // another code (the Mac still knows the phone: switching from it).
            if env["MAU_TEST_REPAIR"] == "1" { repairing = true }
            // MAU_SHOW_GUIDE=1: the guide over the paired Mac, as on a first launch.
            if env["MAU_SHOW_GUIDE"] == "1" { showingGuide = true }
            return
        }
        #endif
        if let t = UserDefaults.standard.string(forKey: "ticket") {
            // Kept with its relay's token by versions before: the token goes to the keychain.
            if ticketRelay(ticket: t)?.token != nil { Self.keep(ticket: t) }
            start(t)
        } else {
            MacStorage.migrateUnscoped(into: nil)
        }
        ExtraHost.all = ExtraHost.load()
        if ExtraHost.all.contains(where: { ticketRelay(ticket: $0.ticket)?.token != nil }) { ExtraHost.save() }
        for h in ExtraHost.all { attach(h) }
        #if DEBUG
        // MAU_TICKET2 next to the paired Mac (tests on the phone): not kept.
        if let t2 = env["MAU_TICKET2"], let m2 = t2.firstMatch(of: Self.ticketPattern) {
            attach(ExtraHost(ticket: String(m2.output), name: env["MAU_TICKET2_NAME"] ?? ExtraHost.defaultName))
        }
        #endif
        showingGuide = Self.guideAtLaunch(paired: ticket != nil || !extras.isEmpty)
        #if DEBUG
        // MAU_SHOW_GUIDE=1 or 0: the guide whether or not it was seen.
        if let guide = env["MAU_SHOW_GUIDE"] { showingGuide = guide == "1" }
        #endif
        if let held = MacStorage.unsentUploads() { Uploads.prune(keeping: held) }
        KeptDictations.flush()
        Telemetry.shared.start()
    }

    static let guideSeenKey = "guideSeen"

    /// Whether this launch opens on the guide: once, and never on a phone that had a host
    /// before the guide came (an update), which counts as having seen it.
    static func guideAtLaunch(paired: Bool, defaults: UserDefaults = .standard) -> Bool {
        if defaults.bool(forKey: guideSeenKey) { return false }
        if paired {
            defaults.set(true, forKey: guideSeenKey)
            return false
        }
        return true
    }

    /// The guide is done with, however it closed: it does not come back by itself.
    func closeGuide(scan: Bool = false, defaults: UserDefaults = .standard) {
        defaults.set(true, forKey: Self.guideSeenKey)
        // Only the pairing screen takes it: kept over the sessions, it would open the scanner
        // the next time a host is added.
        scanOnPairing = scan && ticket == nil && extras.isEmpty
        showingGuide = false
    }

    /// This launch has come on screen.
    @ObservationIgnored private var launched = false

    /// The app is on screen. A launch in the background (a notification's reply, a message from
    /// the watch, a Live Activity's token) may never get here: that is not someone using the app.
    private func becameActive() {
        warmSpeechModel()
        // The keychain may have been locked at launch.
        RelayList.shared.ready()
        if usesOurRelay { Task { await RelayLicense.shared.refresh() } }
        guard !launched else { return }
        launched = true
        trackLaunch()
    }

    /// The speech model has been compiled for this build, or is being.
    @ObservationIgnored private var warmed = false

    /// A new build compiles the speech model once, which takes over a minute: a moment after the
    /// app is first on screen, rather than at the first dictation. Never in the background, where
    /// iOS would stop the app long before it is done.
    private func warmSpeechModel() {
        guard !warmed else { return }
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(3))
            guard let self, !self.warmed, UIApplication.shared.applicationState == .active else { return }
            self.warmed = true
            LocalWhisper.shared.warmAfterUpdate()
        }
    }

    /// `app_started`: what this phone is set up with, as coarse flags.
    private func trackLaunch() {
        let paired = ticket != nil
        Task { @MainActor in
            let notifications = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
            // The watch link activates at launch too: give it a moment to know about a watch.
            for _ in 0..<10 where !WatchLink.shared.isActivated { try? await Task.sleep(for: .milliseconds(200)) }
            Telemetry.shared.track(.appStarted(paired: paired, engine: VoiceSettings.shared.engine, watch: WatchLink.shared.isPaired,
                                               notifications: notifications == .authorized || notifications == .provisional))
            Telemetry.shared.trackActiveDay()
        }
    }

    init(connection: Connection, list: SessionList, backend: any Backend) {
        self.connection = connection
        self.list = list
        self.backend = backend
        Self.current = self
        connection.onSessions = { [weak self] sessions in
            self?.primaryList = sessions
            self?.publish()
        }
        connection.onUsage = { [weak self] usage in withAnimation(.smooth) { self?.list.usage = usage } }
        connection.onState = { [weak self] state in
            self?.pairOutcome(state)
            self?.admission(state)
            self?.confirmed(state)
            self?.capabilitiesOnline(nil, state)
        }
        connection.onDown = { [weak self] in
            self?.capsAsked.remove("")
            // What the stores show may be behind until their watch starts over. Only the
            // Mac's: the other computers' links speak for theirs.
            self?.awoke = nil
            for s in self?.list.loadedStores ?? [] where s.fresh && HostID.split(s.id).host == nil { s.fresh = false }
        }
        list.extraStorages = { [weak self] in self?.extras.map(\.storage) ?? [] }
        // The host moved to another relay: the next launch looks for it there.
        connection.onTicket = { [weak self] t in
            // While another host is not yet in, the kept ticket is the old one's (`admission`
            // keeps the new one once it lets the phone in).
            guard let self, !testMode, switching == nil else { return }
            Self.keep(ticket: t)
        }
        // A relay added or removed: every link looks for its host there too.
        RelayList.shared.onChange = { [weak self] relays in
            guard let self else { return }
            connection.mau?.setRelays(relays: relays)
            for h in extras { h.connection.mau?.setRelays(relays: relays) }
        }
        connection.onConnect = { [weak self] in
            guard let self else { return }
            for id in watched where HostID.split(id).host == nil { startWatch(list.store(id)) }
            LiveTokens.start(self)
        }
    }

    // MARK: What the screens read

    var ticket: String? { connection.ticket }

    /// Every host paired, for the relay screen: the primary first.
    var hostRefs: [HostRef] {
        // The demo's host is not there to move.
        guard leaveDemo == nil else { return [] }
        let primary = connection.ticket.map { HostRef(id: "", name: primaryName, relay: ticketRelay(ticket: $0)?.url) }
        return (primary.map { [$0] } ?? []) + extras.map { HostRef(id: $0.host, name: $0.name, relay: ticketRelay(ticket: $0.ticket)?.url) }
    }

    /// Some host of this phone listens on our relay (the license matters).
    var usesOurRelay: Bool {
        #if DEBUG
        if ProcessInfo.processInfo.environment["MAU_DEMO_LICENSE"] != nil { return true }
        #endif
        return !RelayList.shared.hidesOurs && hostRefs.contains { $0.relay == nil }
    }

    /// For the license, every link on our relay: the phone meets each host there with a key of
    /// its own. The first link's key signs; the others' keys and every host go along, so all of
    /// them come under the phone's license.
    private func licenseIdentity() -> (key: String, devices: [String])? {
        guard leaveDemo == nil else { return nil }
        let links = (connection.ticket.map { [($0, connection.keyAccount)] } ?? []) + extras.map { ($0.ticket, $0.connection.keyAccount) }
        let ours = links.filter { ticketRelay(ticket: $0.0) == nil }
        // Only keys there are: a link without one never reached the relay.
        let keys = ours.compactMap { try? Connection.phoneKey($0.1) }
        guard let key = keys.first, keys.count == ours.count else { return nil }
        let devices = keys.dropFirst().compactMap(RelayLicense.publicID(key:)) + ours.compactMap { RelayLicense.hostID(ticket: $0.0) }
        return (key, devices)
    }

    /// Moves host `id` ("": the primary) to `relay` (nil: ours); this phone follows it there.
    func moveHost(_ id: String, to relay: Relay?) async throws {
        let link = id.isEmpty ? connection : extras.first { $0.host == id }?.connection
        guard let mau = link?.mau else { throw MauError.Unreachable }
        try await mau.moveHost(relay: relay)
    }
    var conn: ConnState { connection.state }
    var macLost: Bool { connection.macLost }
    var unpaired: Bool { connection.unpaired }
    var pairingError: String? { connection.pairingError }
    var sessions: [SessionInfo] { list.sessions }
    var sessionsLoaded: Bool { list.loaded }
    var sessionsFresh: Bool { list.fresh }
    var usage: [AgentUsage] { list.usage }
    var settleTick: Int { list.settleTick }
    /// The session on screen (no foreground banner for it).
    var visible: String? { path.last }

    func info(_ id: String) -> SessionInfo? { list.info(id) }
    func isUnread(_ s: SessionInfo) -> Bool { list.isUnread(s) }
    func steadyStatus(_ s: SessionInfo) -> Status { list.steadyStatus(s) }
    func freezeList(_ frozen: Bool) { list.freeze(frozen, visible: visible) }
    func store(_ id: String) -> SessionStore { list.store(id) }

    // MARK: The demo (from the pairing screen: Mau without a Mac)

    /// The demo while it shows: a model of its own whose backend plays the Mac. Nothing in it
    /// reaches the network, and the statistics are off until it closes.
    var demo: AppModel?
    /// Set on a demo started from the pairing screen: goes back to pairing.
    @ObservationIgnored var leaveDemo: (() -> Void)?
    /// The demo, from the pairing screen or launched as one (tests, screenshots).
    var isDemo: Bool { backend is DemoBackend }

    func startDemo() {
        guard demo == nil else { return }
        Telemetry.shared.paused = true
        let list = SessionList()
        let m = AppModel(connection: Connection(askForPush: false), list: list, backend: DemoBackend(list: list))
        DemoBackend.stage(m)
        m.leaveDemo = { [weak self] in self?.endDemo() }
        demo = m
    }

    func endDemo() {
        guard demo != nil else { return }
        demo = nil
        // The demo's model took over as `current` (the watch): back to this one.
        Self.current = self
        // The demo's agents stood in for the Mac's.
        Catalog.shared.demo = nil
        Telemetry.shared.paused = false
    }

    // MARK: Pairing

    /// Pairs with the Mac whose code `text` holds. Another Mac replaces the one paired only
    /// once it has let this phone in (see `admission`): until then the old ticket and the old
    /// Mac's data stay, and a refusal goes back to them.
    func pair(_ text: String, via: Telemetry.PairVia = .paste) {
        Telemetry.shared.track(.pairStarted(via: via))
        guard let match = text.firstMatch(of: Self.ticketPattern) else {
            connection.pairingError = String(localized: "Not a Mau code")
            Telemetry.shared.track(.pairFailed(.invalidCode))
            return
        }
        let ticket = String(match.output)
        // The computer's name comes after the code ("mau1:…#my-server"), from hosts that say it.
        let after = text[match.range.upperBound...]
        let name = after.hasPrefix("#") ? String(after.dropFirst().prefix { !$0.isWhitespace }.prefix(40)) : nil
        let mac = MacStorage.mac(of: ticket)
        // Another computer's code goes to it; the Mac's own code pairs the Mac again, even
        // from "Add a computer" (added as another, it would be listed twice and share its data).
        let isPrimary = mac != nil && (mac == list.storage?.mac || mac == connection.ticket.flatMap(MacStorage.mac(of:)))
        if (addingHost && !isPrimary) || extras.contains(where: { $0.host == mac }) {
            addHost(ticket, name: name?.isEmpty == false ? name : nil)
            return
        }
        addingHost = false
        if let name, !name.isEmpty { primaryName = name }
        let current = list.storage
        guard current?.mac != mac || switching != nil else {
            // The same Mac with a new code: its sessions and data are still right.
            guard connection.connect(ticket) else {
                Telemetry.shared.track(.pairFailed(.invalidCode))
                return
            }
            pairingSince = Date()
            repairing = false
            if !testMode { Self.keep(ticket: ticket) }
            return
        }
        let back = switching ?? Switch(ticket: connection.ticket, storage: current,
                                       oldKey: connection.ticket == nil ? nil : (try? Keychain.read(connection.baseAccount)) ?? nil)
        // Always a new identity, so that a Mac paired before cannot let this phone back in with
        // the old one. With no Mac to go back to (the first pairing, after Forget, or since the
        // app was installed again: the keychain outlives the app) the old one goes now; with one,
        // the new one is kept apart until the new Mac lets the phone in (`admission`). The code
        // of the Mac being switched to, scanned again, keeps the identity it may have let in
        // already (its secret is spent then). A key left from before is not released on the
        // license: where it was used is not known (unseen for a month, it makes way anyway).
        let rescan = switching != nil && current?.mac == mac
        if !rescan, back.ticket == nil {
            connection.forgetIdentity()
        } else if !rescan {
            connection.useNextIdentity()
        }
        path = []
        list.use(mac.map { MacStorage(mac: $0) })
        primaryList = nil
        // The Mac to go back to stays linked, for `Leave` once the new one lets the phone in.
        let handOver = switching == nil && back.ticket != nil
        let linked: (connected: Bool, old: Mau?) = handOver ? connection.connectHandingOver(ticket) : (connection.connect(ticket), nil)
        guard linked.connected else {
            if switching != nil {
                // The identity of the Mac switched to until now went: back to the old one.
                if let abandoned = current, abandoned.mac != back.storage?.mac { abandoned.wipe() }
                rollBack(reason: .invalidCode)
                connection.pairingError = String(localized: "Not a Mau code")
                return
            }
            connection.dropNextIdentity()
            list.use(current)
            primaryList = nil
            Telemetry.shared.track(.pairFailed(.invalidCode))
            return
        }
        // A third code while switching: the Mac switched to until now is given up, and what was
        // kept of it goes (the Mac to go back to keeps its own).
        if switching != nil, let abandoned = current, abandoned.mac != back.storage?.mac, abandoned.mac != mac {
            abandoned.wipe()
        }
        pairingSince = Date()
        switching = handOver ? Switch(ticket: back.ticket, storage: back.storage, oldKey: back.oldKey, link: linked.old) : back
        repairing = false
        switchTimeout?.cancel()
        switchTimeout = Task { [weak self] in
            try? await Task.sleep(for: Self.admissionTimeout)
            guard !Task.isCancelled else { return }
            self?.rollBack(reason: .timeout)
        }
    }

    /// Where to go back to while another Mac has not yet let this phone in: its ticket, its data,
    /// the identity it knows the phone by, and the link to it, still up for one last `Leave`.
    private struct Switch {
        let ticket: String?
        let storage: MacStorage?
        var oldKey: String?
        var link: Mau?
    }

    @ObservationIgnored private var switching: Switch?
    /// When the code being paired with was taken: the Mac's answer says how pairing went.
    @ObservationIgnored private var pairingSince: Date?

    private func pairOutcome(_ state: ConnState) {
        guard let since = pairingSince else { return }
        switch state {
        case .online:
            pairingSince = nil
            let seconds = Date().timeIntervalSince(since)
            Telemetry.shared.track(.pairSucceeded(Telemetry.PairTime(seconds: seconds)))
        case .unpaired where switching == nil:
            // The same Mac turned the new code away (another Mac's goes through `rollBack`).
            pairingSince = nil
            Telemetry.shared.track(.pairFailed(.rejected))
        default:
            break
        }
    }
    @ObservationIgnored private var switchTimeout: Task<Void, Never>?
    /// How long a newly paired Mac has to let the phone in before the old pairing comes back.
    static let admissionTimeout: Duration = .seconds(30)

    /// Back from the background, the link not yet checked: what shows may be behind. The
    /// sessions watched then (one opened since has not been watched all along).
    @ObservationIgnored private var awoke: Set<String>?

    /// The Mac answered after a wake and the link never dropped: the watches ran all along
    /// and what they sent meanwhile is here, so what shows is current. (They send only what
    /// changes: waiting for news, a quiet session said "Updating…" until its agent spoke.)
    private func confirmed(_ state: ConnState) {
        guard let open = awoke, case .online = state else { return }
        awoke = nil
        list.fresh = true
        for id in open.intersection(watched) { list.store(id).fresh = true }
    }

    /// The new Mac's answer: in (the old Mac's data goes, the ticket is kept) or not (back).
    private func admission(_ state: ConnState) {
        guard let back = switching else { return }
        switch state {
        case .online:
            switchTimeout?.cancel()
            switching = nil
            // The keychain refused to keep the new identity: back to the old Mac, which still
            // knows the old one.
            guard connection.adoptNextIdentity() else {
                switching = back
                rollBack(reason: .rejected)
                return
            }
            if back.storage?.mac != list.storage?.mac { back.storage?.wipe() }
            if !testMode, let ticket = connection.ticket { Self.keep(ticket: ticket) }
            // The old Mac is asked to forget the phone (best effort, as by Forget), and the old
            // identity's place on the relay license goes to the new one.
            if let oldTicket = back.ticket {
                let (link, oldKey) = (back.link, back.oldKey)
                Task { [weak self] in
                    if let link {
                        try? await link.leave()
                        link.stop()
                    }
                    guard let self else { return }
                    if let oldKey { await releaseNow(oldKey, from: oldTicket) }
                    if usesOurRelay, !testMode { await RelayLicense.shared.refresh(now: true) }
                }
            }
        case .unpaired:
            rollBack(reason: .rejected)
        default:
            break
        }
    }

    private func rollBack(reason: Telemetry.PairFailure) {
        guard let back = switching else { return }
        pairingSince = nil
        Telemetry.shared.track(.pairFailed(reason))
        switchTimeout?.cancel()
        switching = nil
        let refused = list.storage
        path = []
        list.use(back.storage)
        primaryList = nil
        if refused?.mac != back.storage?.mac { refused?.wipe() }
        back.link?.stop()
        connection.dropNextIdentity()
        if let ticket = back.ticket { connection.connect(ticket) } else { connection.disconnect() }
        connection.pairingError = switch reason {
        // Not a refusal: the Mac may be asleep, without Mau running, or out of reach.
        case .timeout: String(localized: "Your computer didn't answer. Start mau-host and scan again.")
        default: String(localized: "Your computer refused this iPhone. Scan a new code.")
        }
        // Back on the old Mac, the pairing screen stays up (with Cancel) to say why.
        repairing = back.ticket != nil
    }

    // MARK: Other computers

    /// The merged list: the primary's sessions as they are, then each other computer's with
    /// its ids qualified (`HostID`). A computer not heard from since launch counts with what it
    /// listed last.
    private func publish() {
        let primary = primaryList ?? list.sessions.filter { HostID.split($0.id).host == nil }
        list.didList(primary + extras.flatMap(\.listed), visible: visible)
    }

    /// Links a computer besides the primary: its list joins the merged one, its watches restart
    /// when it connects, and the backend sends its sessions' requests to it.
    private func attach(_ h: ExtraHost) {
        guard !extras.contains(where: { $0.host == h.host }) else { return }
        let c = h.connection
        let host = h.host
        c.onSessions = { [weak self, weak h] sessions in
            h?.didList(sessions)
            self?.publish()
        }
        c.onConnect = { [weak self] in
            guard let self else { return }
            for id in watched where HostID.split(id).host == host { startWatch(list.store(id)) }
        }
        c.onDown = { [weak self] in
            self?.capsAsked.remove(host)
            for s in self?.list.loadedStores ?? [] where s.fresh && HostID.split(s.id).host == host { s.fresh = false }
        }
        c.onState = { [weak self] state in
            self?.hostState(host, state)
            self?.capabilitiesOnline(host, state)
        }
        c.startMonitoring()
        extras.append(h)
        list.adoptSeen(h.storage.seen)
        if let live = backend as? LiveBackend {
            live.extras[host] = c
            live.contextHost = { [weak self] in HostID.split(self?.visible ?? "").host }
        }
        if let pushToken { c.didRegister(deviceToken: pushToken) }
        c.connect(h.ticket)
        if !h.sessions.isEmpty { publish() }
    }

    /// Back from the background, per other computer: its sessions watched then, until it answers.
    @ObservationIgnored private var extraAwoke: [String: Set<String>] = [:]
    /// Hosts added in this launch that have not let the phone in yet.
    @ObservationIgnored private var justAdded: Set<String> = []
    /// The host scanned last, waiting for it to let the phone in (new: dropped if it does not).
    @ObservationIgnored private var pending: (host: String, new: Bool)?
    @ObservationIgnored private var pendingTimeout: Task<Void, Never>?

    private func hostState(_ host: String, _ state: ConnState) {
        Self.trace("hosts hostState \(host) \(String(describing: state)) pending=\(self.pending?.host ?? "-")")
        switch state {
        case .online:
            justAdded.remove(host)
            if pending?.host == host { settle(host, error: nil) }
            // It answered after a wake: its watches ran all along, what they show is current.
            if let open = extraAwoke.removeValue(forKey: host) {
                for id in open.intersection(watched) { list.store(id).fresh = true }
            }
        case .unpaired where pending?.host == host:
            // Its code was turned away (used, or too old): the pairing screen says so.
            settle(host, error: String(localized: "Your computer refused this iPhone. Scan a new code."))
        default:
            break
        }
    }

    /// How adding (or pairing again) a host ended: in, and the screen says so; or not, and the
    /// pairing screen says why (a new host is not kept then).
    private func settle(_ host: String, error: String?) {
        Self.trace("hosts settle \(host) error=\(error ?? "-")")
        guard let p = pending, p.host == host else { return }
        pending = nil
        pendingTimeout?.cancel()
        let h = extras.first { $0.host == host }
        connectingHost = nil
        if let error {
            if p.new, let h {
                justAdded.remove(host)
                drop(h)
                h.forget()
            }
            connection.pairingError = error
            addingHost = true
        } else {
            // The pairing sheet stays up to say so, and where its sessions are.
            connection.pairingError = nil
            connectedHost = h?.name
        }
    }

    private func saveExtras() {
        guard !testMode else { return }
        ExtraHost.all = extras
        ExtraHost.save()
        pruneTokens()
    }

    /// The relay tokens of hosts no longer paired go (`TicketTokens`).
    private func pruneTokens() {
        let kept = [connection.ticket, switching?.ticket, UserDefaults.standard.string(forKey: "ticket")].compactMap { $0 }
        TicketTokens.prune(keeping: kept + extras.map(\.ticket))
    }

    /// Adds the computer whose code `ticket` is, besides the primary. The primary's own code
    /// (or one already added) pairs that computer again instead.
    private func addHost(_ ticket: String, name: String?) {
        Self.trace("hosts addHost \(name ?? "-")")
        guard let mac = PushKey.mac(of: ticket) else { return }
        let host = HostID.short(mac)
        connection.pairingError = nil
        if let h = extras.first(where: { $0.host == host }) {
            if let name { h.name = name }
            waitFor(host, name: h.name, new: false)
            h.connect(ticket)
            saveExtras()
            return
        }
        // An identity left towards it by an earlier install of the app goes (the keychain
        // outlives the app): the host may still know it.
        ExtraHost.dropStale(ticket: ticket)
        let h = ExtraHost(ticket: ticket, name: name ?? ExtraHost.defaultName)
        justAdded.insert(h.host)
        waitFor(host, name: h.name, new: true)
        attach(h)
        saveExtras()
    }

    /// The pairing screen stays up, saying it is connecting, until the host answers.
    private func waitFor(_ host: String, name: String, new: Bool) {
        if let old = pending, old.host != host { settle(old.host, error: nil) }
        pending = (host, new)
        connectingHost = name
        addingHost = true
        pendingTimeout?.cancel()
        pendingTimeout = Task { [weak self] in
            try? await Task.sleep(for: Self.admissionTimeout)
            guard !Task.isCancelled else { return }
            // Not a refusal: it may be asleep, without mau-host running, or out of reach.
            self?.settle(host, error: String(localized: "Your computer didn't answer. Start mau-host and scan again."))
        }
    }

    /// Stops waiting for a host scanned (the pairing screen's Cancel): a new one is not kept.
    func cancelAdding() {
        Self.trace("hosts cancelAdding")
        if let p = pending {
            pending = nil
            pendingTimeout?.cancel()
            if p.new, let h = extras.first(where: { $0.host == p.host }) {
                justAdded.remove(p.host)
                drop(h)
                h.forget()
            }
        }
        connectingHost = nil
        connectedHost = nil
        connection.pairingError = nil
        addingHost = false
    }

    /// Renames the Mac in the list of hosts.
    func renamePrimary(to name: String) {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if !name.isEmpty { primaryName = name }
    }

    /// Forgets a computer besides the primary, and everything kept about its sessions. It is
    /// asked to forget this phone first, so it pushes nothing the phone could no longer open.
    func forgetHost(_ h: ExtraHost) {
        let mau = h.connection.mau
        let key = (try? Keychain.read(h.connection.keyAccount)) ?? nil
        drop(h)
        Task {
            if let mau { try? await mau.leave() }
            h.forget()
            if let key { await releaseNow(key, from: h.ticket) }
        }
    }

    /// A phone key thrown away leaves the relay license (`RelayLicense.release`), when the link it
    /// was for is on our relay: nothing goes to our server about a key that never was there.
    private func releaseNow(_ key: String, from ticket: String) async {
        guard !testMode, leaveDemo == nil, key.count == 64, ticketRelay(ticket: ticket) == nil else { return }
        await RelayLicense.release(key: key)
    }

    /// Takes a computer out of the list and the routes (its keys and cache go with `forget`).
    private func drop(_ h: ExtraHost) {
        path.removeAll { HostID.split($0).host == h.host }
        extras.removeAll { $0.host == h.host }
        extraAwoke[h.host] = nil
        if let live = backend as? LiveBackend {
            live.extras[h.host] = nil
            if live.newSessionHost == h.host { live.newSessionHost = nil }
        }
        h.connection.onSessions = { _ in }
        h.connection.onState = { _ in }
        Catalog.shared.forget(host: h.host)
        saveExtras()
        publish()
    }

    func renameHost(_ h: ExtraHost, to name: String) {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        h.name = name
        saveExtras()
        publish()
    }

    /// The computer a session is on, by name (nil: the primary).
    func host(of id: String) -> ExtraHost? {
        guard let host = HostID.split(id).host else { return nil }
        return extras.first { $0.host == host }
    }

    /// The link a session goes through.
    func link(of id: String) -> Connection {
        host(of: id)?.connection ?? connection
    }

    /// Its computer has not answered for a while: what shows of it may be old.
    func lost(_ id: String) -> Bool { link(of: id).macLost }

    /// Its host answers now.
    func reaches(_ id: String) -> Bool {
        let c = link(of: id)
        if case .online = c.state { return !c.macLost }
        return false
    }

    /// The host (16 hex digits) besides the Mac answers now.
    func reaches(host: String) -> Bool {
        guard let c = extras.first(where: { $0.host == host })?.connection else { return false }
        if case .online = c.state { return !c.macLost }
        return false
    }

    /// The computer New Session works on: nil for the primary, or another's 16 hex digits.
    var newSessionHost: String? {
        get { (backend as? LiveBackend)?.newSessionHost }
        set { (backend as? LiveBackend)?.newSessionHost = newValue }
    }

    @ObservationIgnored private var pushToken: Data?

    /// Keeps the primary's ticket for the next launch, without its relay's token (`TicketTokens`).
    private static func keep(ticket: String) {
        UserDefaults.standard.set(TicketTokens.stripped(ticket) ?? ticket, forKey: "ticket")
    }

    private func start(_ ticket: String) {
        let storage = MacStorage.mac(of: ticket).map { MacStorage(mac: $0) }
        MacStorage.migrateUnscoped(into: storage)
        list.use(storage)
        primaryList = nil
        connection.connect(ticket)
    }

    /// Forgets the Mac and everything kept about its sessions. The Mac is asked to forget this
    /// phone (its pushes stop); out of reach, it is forgotten all the same, and the phone's
    /// identity and push key go so that it can neither let the phone back in nor send it
    /// anything that opens.
    func forget() {
        Telemetry.shared.track(.macForgotten)
        pairingSince = nil
        switchTimeout?.cancel()
        let back = switching
        if let back, back.storage?.mac != list.storage?.mac { back.storage?.wipe() }
        switching = nil
        // Both Macs while switching: the one to go back to, and the one switched to.
        var keys: [(String, String)] = []
        if let t = connection.ticket, let k = (try? Keychain.read(connection.keyAccount)) ?? nil { keys.append((k, t)) }
        if let back, let t = back.ticket, let k = back.oldKey { keys.append((k, t)) }
        // `leave` waits a few seconds at most; the link stops after it. Paired again meanwhile
        // (that Mac too), the old link may have registered the push token for the old identity,
        // which `Leave` then took along: the new link registers it again.
        let links = [connection.detach(), back?.link].compactMap { $0 }
        Task { [weak self] in
            await withTaskGroup(of: Void.self) { group in
                for link in links {
                    group.addTask {
                        try? await link.leave()
                        link.stop()
                    }
                }
            }
            guard let self else { return }
            if !links.isEmpty { connection.registerPushAgain() }
            for (key, ticket) in keys { await releaseNow(key, from: ticket) }
        }
        connection.forgetIdentity()
        PushKey.forgetPrimary()
        list.storage?.wipe()
        list.use(nil)
        primaryList = nil
        // Photos waiting to go to another computer stay (and the owner's, under a test's host).
        if extras.isEmpty && !testMode { Uploads.removeAll() }
        path.removeAll { HostID.split($0).host == nil }
        watched = Set(path)
        publish()
        repairing = false
        // A test's host was never kept: the owner's Mac stays paired for the next launch.
        if !testMode {
            UserDefaults.standard.removeObject(forKey: "ticket")
            pruneTokens()
        }
    }

    // MARK: Watching

    /// Every screen in `path` watches its session; one that closes stops.
    private func syncWatches() {
        let now = Set(path)
        for id in watched.subtracting(now) {
            let s = list.store(id)
            stopWatch(s)
            // Memory goes back to the newest items once the screen has slid away: done while it
            // still shows, the chat would jump under your finger on the way out.
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: .milliseconds(800))
                if self?.watched.contains(id) == false { s.releaseEarlier() }
            }
            list.markSeen(id)
        }
        for id in now.subtracting(watched) {
            if !id.contains("#") { trackOpened(id) }
            startWatch(list.store(id))
            list.markSeen(id)
        }
        openingFrom = nil
        watched = now
        list.evict(keeping: now.union(peeking.keys))
    }

    /// Where the next session opened came from (`open`); the list, unless said.
    @ObservationIgnored private var openingFrom: Telemetry.OpenSource?

    private func trackOpened(_ id: String) {
        let status = info(id).map { steadyStatus($0) }
        Telemetry.shared.track(.sessionOpened(from: openingFrom ?? .list, status: Telemetry.SessionState(status)))
    }

    /// A session the watch reads: its chat streams from the Mac for half a minute after each
    /// look (the watch looks again every few seconds while it shows).
    func peek(_ id: String) -> SessionStore {
        let s = list.store(id)
        peeking[id] = Date().addingTimeInterval(30)
        if !watched.contains(id), s.watcher == nil { startWatch(s) }
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(31))
            guard let self, let until = self.peeking[id], until <= Date() else { return }
            self.peeking[id] = nil
            guard !self.watched.contains(id) else { return }
            self.stopWatch(s)
        }
        return s
    }

    private func stopWatch(_ s: SessionStore) {
        s.saveChat()
        s.watcher?.stop()
        s.watcher = nil
        s.generation += 1
    }

    private func startWatch(_ s: SessionStore) {
        s.watcher?.stop()
        s.generation += 1
        s.beginHistory()
        guard let watcher = backend.watch(s) else { return }
        s.gone = false
        s.fresh = false
        s.watchStarted = Date()
        Self.log.notice("watch \(s.id) from \(s.chatFrom)")
        Self.trace("watch from \(s.chatFrom)")
        s.watcher = watcher
    }

    func retryHistory(_ s: SessionStore) {
        guard watched.contains(s.id), s.desktopHistory == .failed else { return }
        startWatch(s)
    }

    /// "Earlier" past what is kept: the watch starts over further back, and what it brings
    /// stays while the session is open.
    func loadEarlier(_ s: SessionStore) {
        guard let first = s.items.first?.idx, first > 0, s.watcher != nil else { return }
        let from = first > UInt64(SessionStore.cached) ? first - UInt64(SessionStore.cached) : 0
        s.floor = from
        s.resume = from
        startWatch(s)
    }

    // MARK: App life

    func wake() {
        Self.trace("wake")
        Telemetry.shared.trackActiveDay()
        for h in extras where h.connection.wake() {
            extraAwoke[h.host] = watched.filter { HostID.split($0).host == h.host }
            for s in list.loadedStores where HostID.split(s.id).host == h.host { s.fresh = false }
        }
        if connection.wake() {
            awoke = watched.filter { HostID.split($0).host == nil }
            list.fresh = false
            for s in list.loadedStores where HostID.split(s.id).host == nil { s.fresh = false }
        }
        KeptDictations.flush()
        UNUserNotificationCenter.current().setBadgeCount(0)
    }

    func didEnterBackground() {
        Self.trace("background")
        connection.didEnterBackground()
        for h in extras { h.connection.didEnterBackground() }
        list.saveAll()
        LocalWhisper.shared.unload()
        Telemetry.shared.flushInBackground()
    }

    func memoryWarning() {
        LocalWhisper.shared.unload()
        list.evict(keeping: Set(path), spare: 0)
    }

    // MARK: Messages

    /// How a message's delivery ended.
    enum Delivery: Equatable, Sendable {
        case delivered
        /// It stays in the outbox with a Retry; why it did not go.
        case failed(String)
    }

    /// `input`: typed, voice (dictated into the composer), or run (the run button of a command
    /// the agent asked you to run).
    @discardableResult
    func send(_ text: String, images: [String] = [], to s: SessionStore, input: Telemetry.Input = .typed, from: Telemetry.Origin = .app) -> Task<Delivery, Never>? {
        Telemetry.shared.track(.messageSent(input: input, from: from, images: Telemetry.Count(images.count),
                                            agent: Telemetry.Agent(info(s.id)?.agent ?? "")))
        return post(text, images: images, to: s)
    }

    /// A dictation finished after its session's screen closed: sent there with the draft before
    /// it, as Send would have, or left in the draft when dictations wait for edits.
    func dictated(_ spoken: String, into id: String) {
        let s = store(id)
        let text = Dictation.append(spoken, to: s.draft)
        guard VoiceSettings.shared.sendAtOnce else {
            s.draft = text
            return
        }
        var t = text
        while t.last?.isNewline == true { t.removeLast() }
        s.draft = ""
        send(t, to: s, input: .voice)
    }

    /// Puts a message at the end of the session's outbox and delivers it.
    private func post(_ text: String, images: [String] = [], to s: SessionStore) -> Task<Delivery, Never>? {
        let o = Outgoing(text: text, images: images.isEmpty ? nil : images, instance: s.instance)
        s.outbox.append(o)
        return deliver(o.id, in: s)
    }

    /// Sends a failed message again, as of now.
    @discardableResult
    func retry(_ id: UUID, in s: SessionStore) -> Task<Delivery, Never>? {
        guard s.retrying(id) else { return nil }
        Telemetry.shared.track(.messageRetried)
        return deliver(id, in: s)
    }

    /// The outcome goes to the session's store as it is when the delivery ends (`list.current`):
    /// the one it started from may have been let go and made again from disk meanwhile.
    private func deliver(_ id: UUID, in s: SessionStore) -> Task<Delivery, Never>? {
        guard let o = s.outbox.first(where: { $0.id == id }) else { return nil }
        let backend = backend
        SessionStore.inFlight.insert(id)
        return Task {
            defer { SessionStore.inFlight.remove(id) }
            do {
                var remote = o.remote ?? []
                if let images = o.images, remote.count < images.count {
                    remote = []
                    for name in images {
                        let path = try await backend.upload(name, for: s.id)
                        remote.append(path)
                        if !path.isEmpty { s.storage?.uploads[(path as NSString).lastPathComponent] = name }
                    }
                    let box = list.current(s)
                    if let i = box.outbox.firstIndex(where: { $0.id == id }) { box.outbox[i].remote = remote }
                }
                let text = ([o.text] + remote).filter { !$0.isEmpty }.joined(separator: "\n\n")
                Self.trace("deliver \(id.uuidString.prefix(6)) sending")
                try await backend.send(text, to: s.id, sentMs: o.sentMs ?? Self.nowMs)
                Self.trace("deliver \(id.uuidString.prefix(6)) sent")
                // An agent whose chat the computer reads writes one, even if it is not there yet
                // (a new session is listed as theirs from the start).
                let known = self.info(s.id)
                let chats = known.flatMap { Catalog.shared.agent($0.agent, on: HostID.split(s.id).host)?.chat } ?? false
                list.current(s).delivered(id, chatless: known.map { !$0.hasChat && !chats } ?? true)
                Uploads.delivered(o.images ?? [])
                return .delivered
            } catch {
                Self.trace("deliver \(id.uuidString.prefix(6)) failed: \(Telemetry.Reason(error).rawValue)")
                list.current(s).failed(id, error)
                Telemetry.shared.track(.messageFailed(Telemetry.Reason(error)))
                return .failed(error.userMessage)
            }
        }
    }

    static var nowMs: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    func answer(_ choice: Choice, in s: SessionStore, from: Telemetry.AnswerSource = .app) {
        s.pendingChoice = choice.key
        let question = s.question
        Task { try? await answer(key: choice.key, question: question, in: s, from: from) }
    }

    /// Picks choice `key` of the question the session asks (`question`: its text, which the Mac
    /// checks it still asks). Throws when that did not reach the Mac.
    func answer(key: String, question: String?, in s: SessionStore, from: Telemetry.AnswerSource) async throws {
        Telemetry.shared.track(.questionAnswered(.choice, from: from))
        s.pendingChoice = key
        do {
            // As an answer, not a key: the Mac walks the cursor to an option of a list
            // without numbers ("~2", Claude's folder-trust question), which as a plain key
            // went to the terminal as text and the question stayed.
            try await backend.answer(key, question: question, in: s.id)
        } catch {
            if s.pendingChoice == key { s.pendingChoice = nil }
            throw error
        }
    }

    /// Fills in Claude's question form on the Mac. Throws what went wrong, for the form to say.
    func answerForm(_ answers: [FormAnswer], for form: QuestionForm, in s: SessionStore) async throws {
        guard s.form == form, !s.formSending else { return }
        Telemetry.shared.track(.questionAnswered(.form, from: .app))
        s.formSending = true
        do {
            try await backend.answerForm(answers, requestId: form.requestId, in: s.id)
            if form.requestId != nil {
                // Acknowledging a keypress does not mean the CLI has closed this form.
                for _ in 0..<40 {
                    if s.form != form { return }
                    try await Task.sleep(for: .milliseconds(250))
                }
                if s.form == form { throw MauError.Rejected(message: String(localized: "Check on your computer.")) }
            }
        } catch {
            if s.form == form { s.formSending = false }
            throw error
        }
    }

    /// Claude takes your queued messages now instead of when its turn ends (Ctrl+X Ctrl+S): what
    /// it is running moves to the background.
    func sendNow(_ s: SessionStore) {
        Task { try? await backend.key("SendNow", in: s.id) }
    }

    /// Interrupts the agent's turn (Escape in its terminal).
    func stop(_ s: SessionStore) {
        Telemetry.shared.track(.agentStopped)
        s.stopping = true
        Task {
            do {
                try await backend.key("Escape", in: s.id)
                // If the agent ignores it, offer Stop again.
                try await Task.sleep(for: .seconds(5))
            } catch {}
            s.stopping = false
        }
    }

    /// Switches Claude's permission mode.
    func setMode(_ mode: String, in s: SessionStore) async throws {
        try await backend.setMode(mode, in: s.id)
        Telemetry.shared.track(.modeChanged(Telemetry.Mode(mode)))
    }

    /// Suggestions for the word being typed: the Mac's list, or (offline, in the demo) the
    /// agent's usual commands.
    func complete(_ word: String, in s: SessionStore, agent: String) async -> [Completion] {
        if let items = try? await backend.complete(word, in: s.id) { return items }
        guard word.hasPrefix("/") else { return [] }
        let usual = Catalog.shared.agent(agent, on: HostID.split(s.id).host)?.commands ?? []
        return usual.filter { $0.hasPrefix(word.lowercased()) && $0 != word }
            .map { Completion(insert: $0, title: $0, detail: "") }
    }

    /// The end of a background task's output on the Mac.
    func taskOutput(_ path: String) async throws -> String { try await backend.taskOutput(path) }

    /// A picture on the Mac an agent's message points at, as a file here.
    func remoteImage(_ path: String) async -> URL? { await backend.image(path) }

    /// Fetches the rest of a clipped tool call when it is opened.
    func loadFull(_ idx: UInt64, in s: SessionStore) {
        Task { if let item = try? await backend.item(idx, in: s.id) { s.replace(item) } }
    }

    // MARK: From notifications (the app may have just been launched in the background)

    /// Picks a choice tapped on a notification; tells you if it no longer applies.
    func answerFromNotification(session: String, key: String, question: String?) async {
        Telemetry.shared.track(.questionAnswered(.choice, from: .notification))
        defer { Telemetry.shared.flushInBackground() }
        do {
            try await backend.answer(key, question: question, in: session)
        } catch {
            await notifyFailure(session: session, error.userMessage)
        }
    }

    /// Sends a reply typed on a notification through the session's outbox, as if typed in the
    /// app: one that does not get through stays there with a Retry, and a notification says so.
    func replyFromNotification(session: String, text: String) async {
        guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        Telemetry.shared.track(.notificationReply)
        defer { Telemetry.shared.flushInBackground() }
        let held = BackgroundTime(name: "notification reply")
        defer { held.end() }
        Self.trace("reply from notification: posting, conn=\(String(describing: connection.state))")
        let outcome = await post(text, to: store(session))?.value
        Self.trace("reply from notification: \(String(describing: outcome))")
        if case .failed(let reason)? = outcome {
            await notifyFailure(session: session, reason)
        }
    }

    private func notifyFailure(session: String, _ reason: String) async {
        let content = UNMutableNotificationContent()
        content.title = String(localized: "Not sent")
        content.body = reason
        content.userInfo = ["session": session]
        try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
    }

    /// `from`: what `session_opened` reports.
    func open(_ id: String, from: Telemetry.OpenSource, checkQuestion: Bool = false) {
        guard ticket != nil || !extras.isEmpty else { return }
        if checkQuestion {
            let s = store(id)
            s.checkQuestion = true
            // Returning from the background can leave this same chat open.
            if watched.contains(id) { startWatch(s) }
        }
        if path.last != id {
            Self.trace("open session")
            openingFrom = from
            path = [id]
        }
    }

    // MARK: Managing sessions

    // These throw what went wrong: the screen that asked says so (they used to fail silently).

    func rename(_ id: String, to title: String) async throws {
        try await backend.rename(id, to: title)
    }

    /// Its screen closes once the Mac has closed it, not before.
    func close(_ id: String) async throws {
        try await backend.close(id)
        Telemetry.shared.track(.sessionClosed)
        if path.contains(id) { path = [] }
    }

    func registerLive(token: String, start: Bool) {
        Task { try? await backend.registerLive(token: token, start: start) }
    }

    func folders() async throws -> [String] { try await backend.folders() }

    /// The computers asked for their capabilities since their link came up ("" the primary).
    @ObservationIgnored private var capsAsked: Set<String> = []

    /// A computer's link is up: it is asked what its agents and holders are, once per link.
    private func capabilitiesOnline(_ host: String?, _ state: ConnState) {
        guard case .online = state, capsAsked.insert(host ?? "").inserted else { return }
        Task {
            if await !refreshCapabilities(on: host) { capsAsked.remove(host ?? "") }
        }
    }

    /// Asks `host` (nil: the primary) for its agents, models and holders; the screens draw
    /// them from `Catalog`. New Session and Session settings ask again for fresh models.
    @discardableResult
    func refreshCapabilities(on host: String?) async -> Bool {
        guard let c = try? await backend.capabilities(on: host) else { return false }
        // The demo's are never kept: they would stand in for the real Mac's.
        if backend is DemoBackend { Catalog.shared.demo = c } else { Catalog.shared.set(c, host: host) }
        return true
    }
    /// Herdr's spaces and the holders a new session can start in; none of either when the
    /// computer does not answer.
    func places() async -> Places { (try? await backend.places()) ?? Places(spaces: [], starts: nil, makes: nil) }
    /// The folders in `path` on the Mac ("" = home).
    func dir(_ path: String) async throws -> Dir { try await backend.dir(path) }
    /// Conversations that can be picked up again.
    func recent() async -> [PastSession] { (try? await backend.recent()) ?? [] }

    /// `space`: the Herdr space to open it in (nil: where `cwd` already runs).
    /// `host`: the computer to start it on (nil: the Mac).
    /// `spaceName`: the name of the space made for it, when `space` is "new".
    func newSession(agent: String, cwd: String, prompt: String?, resume: String? = nil, space: String? = nil, model: String? = nil, holder: String? = nil, spaceName: String? = nil, host: String? = nil, desktopToken: String? = nil) async throws -> String {
        let id = try await backend.newSession(agent: agent, cwd: cwd, prompt: prompt, resume: resume, space: space, model: model, holder: holder, spaceName: spaceName, host: host, desktopToken: desktopToken)
        Telemetry.shared.track(.sessionCreated(agent: Telemetry.Agent(agent), resumed: resume != nil, withPrompt: !(prompt ?? "").isEmpty))
        // Desktop ids belong to the thread. Continuing it must keep its outbox.
        // A pane id, on the other hand, may have been used for an earlier session.
        let store = list.store(id)
        let desktop = agent == "codex-app"
        let emptyDesktop = desktop && resume == nil && (prompt ?? "").isEmpty
        if emptyDesktop { store.newDesktopThread() }
        if !desktop { store.startedAnew() }
        // The first message shows at once, as one already on the Mac; the transcript's copy
        // takes its place when the agent has written it.
        if let prompt, !prompt.isEmpty, resume == nil {
            store.outbox.append(Outgoing(text: prompt, deliveredAt: Date()))
        }
        let now = Self.nowMs
        let onHost = self.host(of: id)
        let neighbour = sessions.first { $0.space != nil && $0.space == space && HostID.split($0.id).host == onHost?.host }
        let folder = onHost.map { "\($0.name) · \(Format.folder(cwd))" } ?? Format.folder(cwd)
        list.addProvisional(SessionInfo(
            id: id, backend: desktop ? "codex-app" : "", agent: desktop ? "codex" : agent, title: Format.folder(cwd), cwd: cwd,
            status: emptyDesktop ? .idle : .working, activityMs: now, hasChat: false, lastMessageMs: now, lastReplyMs: 0, seenMs: 0,
            group: neighbour?.group ?? folder, space: space, spaceOrder: neighbour?.spaceOrder ?? 0))
        return id
    }

    // MARK: Speech model and kept dictations, through the Mac

    func modelInfo(_ name: String) async throws -> ModelInfo { try await backend.modelInfo(name) }

    /// A take read by the computer `session` is on, in the phone's languages; `preparing` hears
    /// how that computer's speech model gets on (nil once it reads the take).
    func transcribe(_ take: URL, for session: String, preparing: @escaping @MainActor @Sendable (Double?) -> Void) async throws -> String {
        // The core says it from its threads: heard here in the order it was said.
        let (said, saying) = AsyncStream<Double?>.makeStream()
        Task { @MainActor in for await ready in said { preparing(ready) } }
        defer { saying.finish() }
        let news = TakeNews { saying.yield($0) }
        // Swift's calls into the core are not cancelled with their Task: the token stops the
        // take on the computer, which then reads the next one.
        let cancel = CancelToken()
        return try await withTaskCancellationHandler {
            try await backend.transcribe(take.path, for: session, languages: Locale.preferredLanguages, listener: news, cancel: cancel).text
        } onCancel: {
            cancel.cancel()
        }
    }

    func keepDictation(id: String, at: Int64, text: String, engine: String, path: String) async throws {
        try await backend.keepDictation(id: id, at: at, text: text, engine: engine, path: path)
    }

    func fetchModelFile(_ name: String, path: String, offset: UInt64, dest: String, progress: CopyProgress) async throws -> UInt64 {
        try await backend.fetchModelFile(name, path: path, offset: offset, dest: dest, progress: progress)
    }

    // MARK: Log

    /// The core's log as a file to share (written off the main thread).
    func logFile() async -> URL {
        await Task.detached(priority: .userInitiated) {
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("mau-log.txt")
            try? debugLog().write(to: url, atomically: true, encoding: .utf8)
            return url
        }.value
    }

    func didRegister(deviceToken: Data) {
        pushToken = deviceToken
        connection.didRegister(deviceToken: deviceToken)
        for h in extras { h.connection.didRegister(deviceToken: deviceToken) }
    }
}
