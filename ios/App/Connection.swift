import Foundation
import Network
import Observation
import Security
import SwiftUI
import UIKit
import UserNotifications

/// The link to the paired Mac: the core's `Mau` object, its state, network changes and push
/// registration. Knows nothing of sessions: `AppModel` hands what arrives to `SessionList`.
@Observable @MainActor
final class Connection {
    private(set) var ticket: String?
    private(set) var state: ConnState = .connecting { didSet { stateChanged() } }
    /// The Mac has not answered for a while: what the screens show may be old.
    private(set) var macLost = false
    /// The Mac does not know this phone any more. Nothing is deleted until you pair again or
    /// forget it.
    private(set) var unpaired = false
    var pairingError: String?
    @ObservationIgnored private(set) var mau: Mau?

    /// What the core reports, on the main thread.
    @ObservationIgnored var onSessions: ([SessionInfo]) -> Void = { _ in }
    @ObservationIgnored var onUsage: ([AgentUsage]) -> Void = { _ in }
    /// A new core object is up (paired, or the key became readable): watches start over.
    @ObservationIgnored var onConnect: () -> Void = {}
    /// Every state the core reports, after it is applied.
    @ObservationIgnored var onState: (ConnState) -> Void = { _ in }
    /// The link is not up: what the open screens show may be behind.
    @ObservationIgnored var onDown: () -> Void = {}
    /// The ticket changed without a new pairing (the host moved to another relay): keep it.
    @ObservationIgnored var onTicket: (String) -> Void = { _ in }

    @ObservationIgnored private var listener: ConnectionListener?
    @ObservationIgnored private var lostTimer: Task<Void, Never>?
    @ObservationIgnored private let monitor = NWPathMonitor()
    @ObservationIgnored private var lastNetwork: String?
    @ObservationIgnored private var pushToken: String?
    /// Ask for notification permission once connected (not in UI tests).
    @ObservationIgnored var askForPush: Bool
    /// Paired, but the phone's key could not be read (keychain locked): try again on wake.
    @ObservationIgnored private var waitingForKey = false
    @ObservationIgnored private var backgroundAt: Date?
    @ObservationIgnored private let createdAt = Date()
    @ObservationIgnored private var hasBeenActive = false
    /// The demo's Mac: never really there, never lost.
    @ObservationIgnored private var pretending = false

    /// The keychain item of this phone's identity towards this computer: "phone-key" for the
    /// primary, one of its own for each other computer (`HostID`). Two endpoints with one key
    /// would push each other off the relay. While another computer is paired as the primary,
    /// `nextAccount` until it lets the phone in (`useNextIdentity`).
    @ObservationIgnored private(set) var keyAccount: String
    /// The account the identity is kept in for good.
    @ObservationIgnored let baseAccount: String
    /// A computer besides the primary: its own push key too.
    @ObservationIgnored let extra: Bool

    init(askForPush: Bool, keyAccount: String = "phone-key", extra: Bool = false) {
        self.askForPush = askForPush
        self.keyAccount = keyAccount
        self.baseAccount = keyAccount
        self.extra = extra
    }

    /// Watches the network, so the core hears of a change at once.
    func startMonitoring() {
        monitor.pathUpdateHandler = { [weak self] path in
            let key = path.status == .satisfied
                ? path.availableInterfaces.map(\.name).joined(separator: ",") + "|" + (PhysicalIP.current() ?? "")
                : "offline"
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.networkChanged(key) } }
        }
        monitor.start(queue: .global(qos: .utility))
    }

    /// The demo: a Mac that is always there.
    func pretendOnline() {
        pretending = true
        ticket = "demo"
        state = .online(direct: true, rttMs: 12)
    }

    #if DEBUG
    /// MAU_DEMO_LOST=1: the Mac stops answering.
    func pretendLost() { state = .connecting }
    func markLostForTest() { macLost = true }
    #endif

    // MARK: Pairing

    /// Connects to the Mac in `ticket` (as kept: its relay's token comes from the keychain);
    /// false if it is not a ticket.
    @discardableResult
    func connect(_ ticket: String) -> Bool {
        connect(ticket, handOver: false).connected
    }

    /// Connects like `connect`, but hands back the core object of the link it replaces still
    /// running, for one last request (`leave`), instead of stopping it. Whoever takes it stops it.
    func connectHandingOver(_ ticket: String) -> (connected: Bool, old: Mau?) {
        connect(ticket, handOver: true)
    }

    private func connect(_ ticket: String, handOver: Bool) -> (connected: Bool, old: Mau?) {
        let key: String
        var ticket = ticket
        do {
            key = try Self.phoneKey(keyAccount)
            ticket = try TicketTokens.completed(ticket)
        } catch {
            // Not "no key": a new identity now would make the Mac forget this phone.
            // Handing over, the old link goes along untouched: its news no longer comes here.
            let old = handOver ? mau : nil
            if handOver {
                mau = nil
                listener?.owner = nil
                listener = nil
            }
            self.ticket = ticket
            waitingForKey = true
            state = .offline(reason: String(localized: "Unlock your iPhone to connect"))
            return (true, old)
        }
        Self.markOwn(keyAccount)
        let listener = ConnectionListener(connection: self)
        let mau: Mau
        do {
            mau = try Mau(ticket: ticket, key: key, pushKey: PushKey.hex(for: ticket, extra: extra), physicalIp: PhysicalIP.behindVPN(),
                          relays: RelayList.shared.all, listener: listener)
        } catch {
            pairingError = String(localized: "Not a Mau code")
            return (false, nil)
        }
        let old = handOver ? self.mau : nil
        if handOver { self.mau = nil }
        disconnect()
        self.mau = mau
        self.listener = listener
        self.ticket = ticket
        waitingForKey = false
        unpaired = false
        pairingError = nil
        state = .connecting
        if let pushToken { mau.registerPush(token: pushToken, env: PushEnvironment.current) }
        if askForPush { requestPush() }
        onConnect()
        return (true, old)
    }

    /// Ends the link (forgetting the Mac, or before pairing anew).
    func disconnect() {
        mau?.stop()
        mau = nil
        listener?.owner = nil
        listener = nil
        ticket = nil
        unpaired = false
        lostTimer?.cancel()
        lostTimer = nil
        macLost = false
    }

    /// Ends the link like `disconnect`, but hands over the core object still running, for one
    /// last request (`leave`). Whoever takes it stops it.
    func detach() -> Mau? {
        let link = mau
        mau = nil
        disconnect()
        return link
    }

    /// The next pairing goes under a new identity: a computer that knew this one can no longer
    /// let the phone back in with it, whether or not it heard the phone leave. One being paired
    /// (`nextAccount`) goes too.
    func forgetIdentity() {
        keyAccount = baseAccount
        for account in [baseAccount, nextAccount] where !Keychain.write("", for: account) {
            AppModel.trace("identity not forgotten: keychain")
        }
    }

    /// Where the identity for another computer being paired as the primary is kept until it lets
    /// the phone in: the computer to go back to knows only the one in `baseAccount`.
    var nextAccount: String { baseAccount + ".next" }

    /// The next `connect` goes under a new identity, kept apart (`nextAccount`) until
    /// `adoptNextIdentity`; `dropNextIdentity` goes back to the old one.
    func useNextIdentity() {
        if !Keychain.write("", for: nextAccount) { AppModel.trace("next identity not cleared: keychain") }
        keyAccount = nextAccount
    }

    /// The computer paired under the next identity let the phone in: that identity is the one
    /// from now on, the old one is gone. False (nothing changed) if the keychain refused.
    func adoptNextIdentity() -> Bool {
        guard keyAccount == nextAccount else { return true }
        guard let key = try? Keychain.read(nextAccount), key.count == 64, Keychain.write(key, for: baseAccount) else {
            AppModel.trace("next identity not adopted: keychain")
            return false
        }
        keyAccount = baseAccount
        Keychain.write("", for: nextAccount)
        return true
    }

    /// The computer paired under the next identity did not let the phone in: back to the old one.
    func dropNextIdentity() {
        guard keyAccount == nextAccount else { return }
        keyAccount = baseAccount
        Keychain.write("", for: nextAccount)
    }

    // MARK: Identities of this install

    /// Identities made or used since the app was installed. The keychain outlives the app, the
    /// app's defaults do not: one found in the keychain but not here was left by an earlier
    /// install, and a computer may still know it (`ExtraHost.dropStale`).
    static let ownKey = "ownIdentities"

    static func markOwn(_ account: String) {
        var own = UserDefaults.standard.stringArray(forKey: ownKey) ?? []
        guard !own.contains(account) else { return }
        own.append(account)
        UserDefaults.standard.set(own, forKey: ownKey)
    }

    static func isOwn(_ account: String) -> Bool {
        UserDefaults.standard.stringArray(forKey: ownKey)?.contains(account) ?? false
    }

    /// This iPhone's identity, the one the Mac remembers once paired. Lives in the keychain,
    /// so it outlasts the app's data. Made only when the keychain says there is none.
    static func phoneKey(_ account: String) throws -> String {
        if let k = try Keychain.read(account), k.count == 64 { return k }
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else {
            throw Keychain.Unavailable(status: errSecAllocate)
        }
        let k = bytes.map { String(format: "%02x", $0) }.joined()
        guard Keychain.write(k, for: account) else { throw Keychain.Unavailable(status: errSecIO) }
        return k
    }

    // MARK: State

    fileprivate func didChange(_ state: ConnState) {
        if !Self.sameKind(state, self.state) { AppModel.trace("conn \(state)") }
        if case .unpaired = state { unpaired = true }
        if case .online = state {} else { onDown() }
        self.state = state
        onState(state)
    }

    private func stateChanged() {
        if case .online = state {
            lostTimer?.cancel()
            lostTimer = nil
            if macLost { macLost = false }
            return
        }
        guard lostTimer == nil, !macLost else { return }
        lostTimer = Task { [weak self] in
            // A connection often takes a few seconds (a phone on LTE, behind a VPN): say it is
            // lost only once that is clearly not the case.
            try? await Task.sleep(for: .seconds(12))
            guard !Task.isCancelled, let self else { return }
            self.lostTimer = nil
            if case .online = self.state {} else { self.macLost = true }
        }
    }

    /// The host is on `relay` now (nil: ours): the ticket says so from here on.
    fileprivate func relayMoved(_ relay: Relay?) {
        guard let old = ticket, let new = ticketWithRelay(ticket: old, relay: relay), new != old else { return }
        AppModel.trace("relay moved")
        ticket = new
        onTicket(new)
    }

    private static func sameKind(_ a: ConnState, _ b: ConnState) -> Bool {
        switch (a, b) {
        case (.online, .online), (.connecting, .connecting), (.offline, .offline), (.unpaired, .unpaired): true
        default: false
        }
    }

    private func networkChanged(_ key: String) {
        defer { lastNetwork = key }
        guard let last = lastNetwork, last != key else { return }
        mau?.setNetwork(physicalIp: PhysicalIP.behindVPN())
    }

    /// Back in the foreground. Returns whether the app was away long enough that what is on
    /// screen may be old.
    @discardableResult
    func wake(now: Date = Date()) -> Bool {
        if pretending { return false }
        let since: Date? = backgroundAt ?? (!hasBeenActive ? createdAt : nil)
        let away = since.map { now.timeIntervalSince($0) > 3 } ?? false
        let firstLaunch = !hasBeenActive && backgroundAt == nil && !away
        backgroundAt = nil
        hasBeenActive = true
        if waitingForKey, let ticket {
            connect(ticket)
            return away
        }
        // Cold foreground launch: `connect` just started dialing, do not interrupt it.
        if firstLaunch { return false }
        // Until the Mac answers, what is on screen is the cache. Say so (a live connection
        // answers in a moment and the pill never shows).
        if away, case .online = state { state = .connecting }
        if away {
            // After suspension the socket or VPN/Wi-Fi IP may have gone stale: refresh the IP
            // and drop any pre-suspension connect attempt instead of waiting out its timeout.
            mau?.setNetwork(physicalIp: PhysicalIP.behindVPN())
        } else {
            mau?.wake()
        }
        return away
    }

    func didEnterBackground() {
        backgroundAt = Date()
    }

    /// Try again, pressed: a new connect at once, not only a nudge. A wake is heard only between
    /// connects, so one hanging on a dead path would keep the button doing nothing for its whole
    /// timeout; a network change ends it and dials afresh.
    func retry() {
        if waitingForKey {
            if let ticket { connect(ticket) }
            return
        }
        AppModel.trace("link try again")
        lostTimer?.cancel()
        lostTimer = nil
        macLost = false
        state = .connecting
        if !pretending { mau?.setNetwork(physicalIp: PhysicalIP.behindVPN()) }
    }

    // MARK: Push

    private func requestPush() {
        Task {
            let center = UNUserNotificationCenter.current()
            let asking = await center.notificationSettings().authorizationStatus == .notDetermined
            let granted = (try? await center.requestAuthorization(options: [.alert, .sound, .badge])) ?? false
            if asking { Telemetry.shared.track(.notificationsPermission(granted: granted)) }
            if granted { UIApplication.shared.registerForRemoteNotifications() }
        }
    }

    /// Registers this phone's push token again: an old link that `leave` took off the computer
    /// may have registered the same token for the old identity just before.
    func registerPushAgain() {
        if let pushToken { mau?.registerPush(token: pushToken, env: PushEnvironment.current) }
    }

    func didRegister(deviceToken: Data) {
        let hex = deviceToken.map { String(format: "%02x", $0) }.joined()
        pushToken = hex
        mau?.registerPush(token: hex, env: PushEnvironment.current)
    }
}

/// Bridges the core's connection callbacks (any thread) to the main thread.
final class ConnectionListener: Listener, @unchecked Sendable {
    /// Read and written on the main thread only.
    weak var owner: Connection?

    init(connection: Connection) { owner = connection }

    func connection(state: ConnState) {
        DispatchQueue.main.async { MainActor.assumeIsolated { self.owner?.didChange(state) } }
    }

    func sessions(list: [SessionInfo]) {
        DispatchQueue.main.async { MainActor.assumeIsolated { self.owner?.onSessions(list) } }
    }

    func usage(usage: [AgentUsage]) {
        DispatchQueue.main.async { MainActor.assumeIsolated { self.owner?.onUsage(usage) } }
    }

    func relayMoved(relay: Relay?) {
        DispatchQueue.main.async { MainActor.assumeIsolated { self.owner?.relayMoved(relay) } }
    }
}
