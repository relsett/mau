import Foundation

/// What the phone keeps about one Mac's sessions, under that Mac's id: drafts, unsent
/// messages, what you have read, cached chats, the list. tmux reuses pane ids ("tmux:%12"), so
/// whatever belonged to a session that ended is deleted once the Mac stops listing it (see
/// `prune`) — a new session with the same id must not inherit an old draft or a failed message
/// whose Retry would type stale text into an unrelated agent. Forgetting the Mac wipes it all.
///
/// What you typed (drafts, unsent messages) and the session list are files, like the chats:
/// readable only while the phone is unlocked or the app has them open, and left out of backups
/// (`PrivateFolder`). Read state and upload names stay in the defaults.
@MainActor
final class MacStorage {
    /// The Mac's endpoint id (first 16 hex digits).
    let mac: String
    let chatDir: URL
    /// Drafts, the outbox and the session list of this Mac.
    let dataDir: URL
    private let defaults: UserDefaults
    private var prefix: String { "mac.\(mac)." }
    /// Wiped (the Mac forgotten, or another taking its place): what is still under way for it
    /// (a message being sent, a chat being saved) writes nothing back.
    private(set) var wiped = false
    /// Drafts as read or written in this run ("" none): the composer reads it at every keystroke.
    private var drafts: [String: String] = [:]
    /// Files that are there but could not be read (the phone was locked when a watch or a
    /// notification woke the app): what was made without them must not be written over them.
    private var unreadable: Set<URL> = []
    /// Outboxes written while their file could not be read: this run's file beside it, merged
    /// into it once it can be read.
    private var beside: [String: URL] = [:]

    /// `caches`: where the chats go, and, in tests, everything else too.
    init(mac: String, defaults: UserDefaults = .standard, caches: URL? = nil) {
        self.mac = mac
        self.defaults = defaults
        let root = caches ?? FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        chatDir = root.appendingPathComponent("chats/\(mac)", isDirectory: true)
        try? FileManager.default.createDirectory(at: chatDir, withIntermediateDirectories: true,
                                                 attributes: [.protectionKey: FileProtectionType.completeUnlessOpen])
        dataDir = Self.dataRoot(caches).appendingPathComponent(mac, isDirectory: true)
        for dir in [dataDir, dataDir.appendingPathComponent("drafts"), dataDir.appendingPathComponent("outbox")] {
            PrivateFolder.prepare(dir)
        }
        migrateFromDefaults()
    }

    /// Where every Mac's drafts, outboxes and lists are.
    static func dataRoot(_ caches: URL? = nil) -> URL {
        (caches ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0])
            .appendingPathComponent("macs", isDirectory: true)
    }

    /// The Mac a ticket names ("mau1:<64 hex>-<secret>").
    static func mac(of ticket: String) -> String? {
        guard let m = ticket.firstMatch(of: /mau1:([0-9a-f]{16})/) else { return nil }
        return String(m.output.1)
    }

    // MARK: Per session

    func draft(_ session: String) -> String? {
        if let d = drafts[session] { return d.isEmpty ? nil : d }
        let url = file("drafts", session)
        guard let data = read(url) else {
            if !unreadable.contains(url) { drafts[session] = "" }
            return nil
        }
        let d = String(data: data, encoding: .utf8) ?? ""
        drafts[session] = d
        return d.isEmpty ? nil : d
    }

    func setDraft(_ text: String, for session: String) {
        guard !wiped else { return }
        let url = file("drafts", session)
        if unreadable.contains(url) {
            // Unreadable before, and still: the draft there stays.
            _ = read(url)
            if unreadable.contains(url) { return }
        }
        drafts[session] = text
        write(text.isEmpty ? nil : Data(text.utf8), to: url)
    }

    func outbox(_ session: String) -> Data? {
        let url = file("outbox", session)
        let main = read(url)
        let sides = sideFiles(session)
        guard !sides.isEmpty, !unreadable.contains(url) else { return main }
        // Messages written beside it while it could not be read: in, the newest last.
        var all = main
        for side in sides {
            guard let newer = try? Data(contentsOf: side) else { return main }
            all = all.map { Self.merged($0, into: newer) } ?? newer
        }
        guard write(all, to: url) else { return all }
        for side in sides { try? FileManager.default.removeItem(at: side) }
        beside[session] = nil
        return all
    }

    func setOutbox(_ data: Data?, for session: String) {
        guard !wiped else { return }
        let url = file("outbox", session)
        var data = data
        if unreadable.contains(url) {
            // Made without what is there. Until it can be read, this goes beside it (a new
            // file can be written while the phone is locked); then what it holds that this
            // doesn't (unsent messages from before) is kept.
            guard let there = read(url) else {
                let side = beside[session] ?? url.deletingLastPathComponent()
                    .appendingPathComponent(url.lastPathComponent + ".locked." + UUID().uuidString)
                beside[session] = side
                write(data, to: side)
                return
            }
            data = Self.merged(there, into: data)
        }
        guard write(data, to: url) else { return }
        for side in sideFiles(session) { try? FileManager.default.removeItem(at: side) }
        beside[session] = nil
    }

    /// The outboxes written beside `session`'s, oldest first.
    private func sideFiles(_ session: String) -> [URL] {
        let dir = dataDir.appendingPathComponent("outbox", isDirectory: true)
        let prefix = Self.fileName(session) + ".locked."
        let files = (try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentModificationDateKey])) ?? []
        func date(_ u: URL) -> Date { (try? u.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast }
        return files.filter { $0.lastPathComponent.hasPrefix(prefix) }.sorted { date($0) < date($1) }
    }

    /// The messages in `old` that `new` doesn't have, then `new`.
    private static func merged(_ old: Data, into new: Data?) -> Data? {
        guard let before = try? JSONDecoder().decode([Outgoing].self, from: old) else { return new }
        let now = new.flatMap { try? JSONDecoder().decode([Outgoing].self, from: $0) } ?? []
        let ids = Set(now.map(\.id))
        let all = before.filter { !ids.contains($0.id) } + now
        return all.isEmpty ? nil : try? JSONEncoder().encode(all)
    }

    func chatURL(_ session: String) -> URL {
        chatDir.appendingPathComponent(Self.fileName(session))
    }

    private static func fileName(_ session: String) -> String {
        session.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? session
    }

    private func file(_ kind: String, _ session: String) -> URL {
        dataDir.appendingPathComponent(kind, isDirectory: true).appendingPathComponent(Self.fileName(session))
    }

    /// The sessions with a file of `kind` (one written beside counts).
    private func listed(_ kind: String) -> Set<String> {
        let files = (try? FileManager.default.contentsOfDirectory(atPath: dataDir.appendingPathComponent(kind).path)) ?? []
        return Set(files.map { name in
            let base = name.components(separatedBy: ".locked.")[0]
            return base.removingPercentEncoding ?? base
        })
    }

    /// The file's contents; nil if there is none or it can't be read now (noted in `unreadable`).
    private func read(_ url: URL) -> Data? {
        guard FileManager.default.fileExists(atPath: url.path) else {
            unreadable.remove(url)
            return nil
        }
        do {
            let data = try Data(contentsOf: url)
            unreadable.remove(url)
            return data
        } catch {
            unreadable.insert(url)
            return nil
        }
    }

    /// False if it could not be written.
    @discardableResult
    private func write(_ data: Data?, to url: URL) -> Bool {
        guard !wiped else { return false }
        do {
            if let data {
                try data.write(to: url, options: [.atomic, .completeFileProtectionUnlessOpen])
            } else if FileManager.default.fileExists(atPath: url.path) {
                try FileManager.default.removeItem(at: url)
            }
            return true
        } catch {
            return false
        }
    }

    /// Cached chats hold what the agents said: readable only while the phone is unlocked
    /// (or while the app has the file open).
    func writeChat(_ data: Data, for session: String) {
        guard !wiped else { return }
        try? data.write(to: chatURL(session), options: [.atomic, .completeFileProtectionUnlessOpen])
    }

    // MARK: Per Mac

    /// When you last saw each session's newest agent message (unix ms).
    var seen: [String: Int64] {
        get { (defaults.dictionary(forKey: prefix + "seen") as? [String: Int64]) ?? [:] }
        set { if !wiped { defaults.set(newValue, forKey: prefix + "seen") } }
    }

    /// The Mac's file name of an upload → ours, for messages that name the path.
    var uploads: [String: String] {
        get { (defaults.dictionary(forKey: prefix + "uploads") as? [String: String]) ?? [:] }
        set { if !wiped { defaults.set(newValue, forKey: prefix + "uploads") } }
    }

    /// The session list as last seen (shown at launch until the Mac answers).
    var sessions: Data? {
        get { read(dataDir.appendingPathComponent("sessions")) }
        set { write(newValue, to: dataDir.appendingPathComponent("sessions")) }
    }

    /// Sessions with something kept here that the Mac stopped listing, and since when.
    private var missing: [String: Double] {
        get { (defaults.dictionary(forKey: prefix + "missing") as? [String: Double]) ?? [:] }
        set { if !wiped { defaults.set(newValue, forKey: prefix + "missing") } }
    }

    // MARK: Cleaning up

    /// How long a session may be missing from the Mac's list before its data goes: a session
    /// that is restarting, or one just started, is not gone.
    static let grace: TimeInterval = 60

    /// A session in `alive` is not missing any more. Called with every list the Mac sends,
    /// so a session that was absent for a moment starts its grace period over next time.
    func present(_ alive: Set<String>) {
        let missing = missing
        let still = missing.filter { !Self.lives($0.key, in: alive) }
        if still.count != missing.count { self.missing = still }
    }

    /// Notes sessions with data here that `alive` (a list from the Mac, not empty) lacks, and
    /// deletes what belongs to those missing for `grace`: their chat cache and read state.
    /// What you typed stays: a draft, and messages that did not reach the Mac (unsent or
    /// failed) — you decide about those. Returns the ids whose data went.
    @discardableResult
    func prune(keeping alive: Set<String>, now: Date = Date()) -> Set<String> {
        guard !alive.isEmpty, !wiped else { return [] }
        var known = Set(seen.keys).union(listed("drafts")).union(listed("outbox"))
        let files = (try? FileManager.default.contentsOfDirectory(at: chatDir, includingPropertiesForKeys: nil)) ?? []
        var fileOf: [String: URL] = [:]
        for f in files {
            let id = f.lastPathComponent.removingPercentEncoding ?? f.lastPathComponent
            fileOf[id] = f
            known.insert(id)
        }
        var missing = missing.filter { known.contains($0.key) && !Self.lives($0.key, in: alive) }
        var seen = seen
        var gone: Set<String> = []
        for id in known where !Self.lives(id, in: alive) {
            guard let since = missing[id] else {
                missing[id] = now.timeIntervalSince1970
                continue
            }
            guard now.timeIntervalSince1970 - since >= Self.grace else { continue }
            seen[id] = nil
            if let f = fileOf[id] { try? FileManager.default.removeItem(at: f) }
            // Kept for you, as is what can't be read now (the phone locked): checked again on
            // later passes.
            if hasTyped(id) || unreadable.contains(file("drafts", id)) || unreadable.contains(file("outbox", id)) || !sideFiles(id).isEmpty {
                continue
            }
            drafts[id] = nil
            write(nil, to: file("drafts", id))
            write(nil, to: file("outbox", id))
            missing[id] = nil
            gone.insert(id)
        }
        self.seen = seen
        self.missing = missing
        return gone
    }

    /// The photos and files of messages that have not reached a Mac (any Mac's: one being
    /// switched to keeps its own). Nil while an outbox can't be read (the phone locked).
    static func unsentUploads(root: URL = dataRoot()) -> Set<String>? {
        let fm = FileManager.default
        var names: Set<String> = []
        for mac in (try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? [] {
            let dir = mac.appendingPathComponent("outbox")
            for f in (try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)) ?? [] {
                guard let data = try? Data(contentsOf: f) else { return nil }
                guard let box = try? JSONDecoder().decode([Outgoing].self, from: data) else { continue }
                for o in box where o.deliveredAt == nil { names.formUnion(o.images ?? []) }
            }
        }
        return names
    }

    /// A draft, or a message that has not reached the Mac.
    private func hasTyped(_ session: String) -> Bool {
        if let d = draft(session), !d.isEmpty { return true }
        guard let data = outbox(session), let box = try? JSONDecoder().decode([Outgoing].self, from: data) else { return false }
        return box.contains { $0.deliveredAt == nil }
    }

    /// A subagent "id#agent" lives as long as its session.
    private static func lives(_ id: String, in alive: Set<String>) -> Bool {
        alive.contains(String(id.split(separator: "#", maxSplits: 1).first ?? ""))
    }

    /// Everything about this Mac.
    func wipe() {
        wiped = true
        for k in defaults.dictionaryRepresentation().keys where k.hasPrefix(prefix) {
            defaults.removeObject(forKey: k)
        }
        drafts = [:]
        try? FileManager.default.removeItem(at: chatDir)
        try? FileManager.default.removeItem(at: dataDir)
    }

    /// Versions before kept drafts, the outbox and the list in the defaults (and so in
    /// backups): they move into the files, once. A key goes only once its file is written.
    private func migrateFromDefaults() {
        for (k, v) in defaults.dictionaryRepresentation() where k.hasPrefix(prefix) {
            let rest = k.dropFirst(prefix.count)
            let moved: Bool
            if rest.hasPrefix("draft."), let text = v as? String {
                moved = write(Data(text.utf8), to: file("drafts", String(rest.dropFirst("draft.".count))))
            } else if rest.hasPrefix("outbox."), let data = v as? Data {
                moved = write(data, to: file("outbox", String(rest.dropFirst("outbox.".count))))
            } else if rest == "sessions", let data = v as? Data {
                moved = write(data, to: dataDir.appendingPathComponent("sessions"))
            } else {
                continue
            }
            if moved { defaults.removeObject(forKey: k) }
        }
    }

    /// Data from versions that kept it for one Mac without saying which: it moves under `into`
    /// (the Mac paired then, if any). The old caches are in another format and just go.
    static func migrateUnscoped(into storage: MacStorage?, defaults: UserDefaults = .standard) {
        guard !defaults.bool(forKey: "storage.v2") else { return }
        for (k, v) in defaults.dictionaryRepresentation() {
            let moves = ["seen", "uploads"].contains(k) || k.hasPrefix("draft.") || k.hasPrefix("outbox.")
            if moves, let storage { defaults.set(v, forKey: storage.prefix + k) }
            if moves || k == "sessions" || k.hasPrefix("tab.") { defaults.removeObject(forKey: k) }
        }
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
        try? FileManager.default.removeItem(at: caches.appendingPathComponent("chat"))
        defaults.set(true, forKey: "storage.v2")
        // On to the files.
        storage?.migrateFromDefaults()
    }
}
