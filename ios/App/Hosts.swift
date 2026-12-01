import Foundation
import Observation

/// A computer paired besides the primary one: its link, its name, and its sessions as it last
/// listed them (kept, so they show while it is away). Its sessions reach the screens with ids
/// qualified by `HostID`; the primary's come as they are.
@Observable @MainActor
final class ExtraHost: Identifiable {
    /// 16 hex digits of its endpoint id: what `HostID` puts in front of its sessions' ids.
    let host: String
    private(set) var ticket: String
    var name: String { didSet { if name != oldValue { ExtraHost.save() } } }
    let connection: Connection
    /// What it listed last, its own ids.
    private(set) var sessions: [SessionInfo] = []
    /// Its cache: the list as last seen. Drafts, chats and seen state of its sessions live with
    /// the primary's (their ids say whose they are).
    @ObservationIgnored let storage: MacStorage

    nonisolated var id: String { host }

    init(ticket: String, name: String) {
        self.ticket = ticket
        self.name = name
        host = HostID.short(PushKey.mac(of: ticket) ?? "")
        connection = Connection(askForPush: false, keyAccount: Self.account(host), extra: true)
        storage = MacStorage(mac: host)
        if let data = storage.sessions { sessions = decodeSessions(data: data) }
        // Moved to another relay: the next launch looks for it there.
        connection.onTicket = { [weak self] t in
            guard let self else { return }
            self.ticket = t
            // Only one kept (not a test's MAU_TICKET2): saving writes the kept list.
            if ExtraHost.all.contains(where: { $0 === self }) { ExtraHost.save() }
        }
    }

    /// Its sessions as the screens know them: ids qualified, and grouped under its name.
    var listed: [SessionInfo] {
        sessions.map { s in
            var s = s
            s.id = HostID.qualify(s.id, host: host)
            let group = s.group.isEmpty ? Format.folder(s.cwd) : s.group
            s.group = "\(name) · \(group)"
            // Its own groups too: "main" in tmux on two computers are two groups.
            s.holderGroup = s.holderGroup.map { "\(name) · \($0)" }
            return s
        }
    }

    /// A new list from it, kept for the next launch.
    func didList(_ list: [SessionInfo]) {
        sessions = list
        if !list.isEmpty { storage.sessions = encodeSessions(list: list) } else { storage.sessions = nil }
    }

    func connect(_ ticket: String) {
        self.ticket = ticket
        connection.connect(ticket)
    }

    /// Lets it go: the link, its keys, its cache.
    func forget() {
        connection.disconnect()
        PushKey.forgetExtra(PushKey.mac(of: ticket) ?? "")
        Keychain.write("", for: Self.account(host))
        storage.wipe()
    }

    /// The keychain item of the phone's identity towards `host`.
    static func account(_ host: String) -> String { "phone-key.\(host)" }

    /// About to add the computer in `ticket`: an identity and push key towards it left by an
    /// earlier install of the app (the keychain outlives it) go, so that the computer, which may
    /// never have heard the phone leave, cannot let it in with them or send it anything that
    /// opens. True if there was one. (Not released on the relay license: where it was used is
    /// not known, and unseen for a month it makes way anyway.)
    @discardableResult
    static func dropStale(ticket: String) -> Bool {
        guard let mac = PushKey.mac(of: ticket) else { return false }
        let account = account(HostID.short(mac))
        guard !Connection.isOwn(account), ((try? Keychain.read(account)) ?? nil) != nil else { return false }
        AppModel.trace("hosts stale identity dropped")
        Keychain.write("", for: account)
        PushKey.forgetExtra(mac)
        return true
    }

    // MARK: Kept across launches

    private static let key = "extraHosts"

    /// The other computers paired, in the order they were added.
    static var all: [ExtraHost] = []

    static func load() -> [ExtraHost] {
        let saved = UserDefaults.standard.array(forKey: key) as? [[String: String]] ?? []
        return saved.compactMap { d in
            guard let t = d["ticket"], PushKey.mac(of: t) != nil else { return nil }
            return ExtraHost(ticket: t, name: d["name"] ?? defaultName)
        }
    }

    static func save() {
        // Without their relays' tokens: those are kept in the keychain (`TicketTokens`).
        UserDefaults.standard.set(all.map { ["ticket": TicketTokens.stripped($0.ticket) ?? $0.ticket, "name": $0.name] }, forKey: key)
    }

    static var defaultName: String { String(localized: "Server") }
}
