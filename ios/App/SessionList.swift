import Foundation
import Observation
import SwiftUI

/// The Mac's sessions: the list, what you have read, and one store per session (a few kept
/// in memory; the rest are on disk).
@Observable @MainActor
final class SessionList {
    @ObservationIgnored private(set) var positions = SessionPositions()
    private(set) var sessions: [SessionInfo] = []
    /// A list is there (from the Mac, or the cache from last time).
    private(set) var loaded = false
    /// The list came from the Mac since the last return to the app (not just the cache).
    var fresh = false
    /// Subscription limits per agent account, for the top of the list.
    var usage: [AgentUsage] = []
    /// Bumped a moment after a session goes quiet, to move it to "Done" then.
    private(set) var settleTick = 0
    /// When you last saw each session's newest agent message (unix ms).
    private(set) var lastSeen: [String: Int64] = [:]
    /// Whether the session's computer keeps what the phones have seen: then its `seenMs` is
    /// what is read, and `lastSeen` only covers the moment before the computer has heard.
    @ObservationIgnored var keepsSeen: @MainActor (String) -> Bool = { _ in false }
    /// Tells the session's computer its replies up to a time were seen here (with the
    /// session's `instance`); false: it did not hear.
    @ObservationIgnored var tellSeen: @MainActor (String, Int64, String?) async -> Bool = { _, _, _ in true }
    /// Seen here, until the computer's list says it has heard.
    @ObservationIgnored private var looked: [String: Int64] = [:]
    /// What was told (or is being told), so the same is not told again with every list.
    @ObservationIgnored private var told: [String: Int64] = [:]
    /// The app is in front: the open session counts as seen only then.
    @ObservationIgnored var inFront = true

    /// Where this Mac's data lives; nil in the demo (nothing is kept).
    @ObservationIgnored private(set) var storage: MacStorage?
    /// The other computers' storages (`ExtraHost`): what is kept of their sessions lives with
    /// them, so forgetting the Mac leaves it alone, and forgetting one of them takes it along.
    @ObservationIgnored var extraStorages: () -> [MacStorage] = { [] }

    /// Where a session's data lives: the Mac's, or its own computer's.
    private func storage(for id: String) -> MacStorage? {
        guard let host = HostID.split(id).host else { return storage }
        return extraStorages().first { $0.mac == host }
    }

    /// Every storage with what it keeps of the sessions you have seen.
    private var allStorages: [MacStorage] { (storage.map { [$0] } ?? []) + extraStorages() }

    /// Writes `lastSeen` back, each computer's part to its own storage.
    private func saveSeen() {
        for s in allStorages {
            let mine = s === storage ? nil as String? : s.mac
            s.seen = lastSeen.filter { HostID.split($0.key).host == mine }
        }
    }

    private func loadSeen() -> [String: Int64] {
        allStorages.reduce(into: [:]) { all, s in all.merge(s.seen) { a, _ in a } }
    }

    /// A computer was added: what you had seen of its sessions counts again.
    func adoptSeen(_ seen: [String: Int64]) {
        lastSeen.merge(seen) { a, b in max(a, b) }
    }
    /// Sessions we just started and the Mac has not listed yet.
    @ObservationIgnored private var provisional: [String: SessionInfo] = [:]
    @ObservationIgnored private var stores: [String: SessionStore] = [:]
    /// Store ids, least recently used first.
    @ObservationIgnored private var recency: [String] = []
    @ObservationIgnored private var busyAt: [String: Date] = [:]
    @ObservationIgnored private var listFrozen = false
    @ObservationIgnored private var pendingList: [SessionInfo]?
    @ObservationIgnored private var prunedAt: Date?
    /// Stores kept in memory besides the ones on screen.
    static let keepStores = 8

    /// Switches to another Mac's data (nil: none): stores, list and seen state start over.
    func use(_ storage: MacStorage?) {
        for s in stores.values { s.watcher?.stop() }
        stores.removeAll()
        recency.removeAll()
        provisional.removeAll()
        busyAt.removeAll()
        positions = SessionPositions()
        sessions = []
        usage = []
        loaded = false
        fresh = false
        self.storage = storage
        lastSeen = loadSeen()
        if let data = storage?.sessions { set(decodeSessions(data: data), visible: nil) }
    }

    // MARK: The list

    func info(_ id: String) -> SessionInfo? {
        sessions.first { $0.id == id } ?? provisional[id]
    }

    /// The Mac's list. `visible`: the session on screen (it stays read).
    func didList(_ list: [SessionInfo], visible: String?) {
        if !fresh { AppModel.trace("sessions \(list.count)") }
        fresh = true
        for s in list { provisional[s.id] = nil }
        prune(list)
        // While you scroll the list, nothing in it moves: the news waits for you to stop.
        if listFrozen {
            pendingList = list
            return
        }
        withAnimation(.snappy) { set(list, visible: visible) }
    }

    /// The list is being scrolled.
    func freeze(_ frozen: Bool, visible: String?) {
        listFrozen = frozen
        if !frozen, let list = pendingList {
            pendingList = nil
            withAnimation(.smooth(duration: 0.4)) { set(list, visible: visible) }
        }
    }

    /// A session we started, until the Mac lists it.
    func addProvisional(_ info: SessionInfo) {
        if self.info(info.id) == nil { provisional[info.id] = info }
    }

    func remove(_ id: String) {
        sessions.removeAll { $0.id == id }
    }

    /// Newest message first. Bookkeeping (compaction, redraws) does not move a session.
    func set(_ list: [SessionInfo], visible: String?) {
        // A chat left open while the phone is locked is not being read.
        let visible = inFront ? visible : nil
        let now = Date()
        var quieted = false
        for s in list {
            if s.status == .working || s.status == .blocked {
                busyAt[s.id] = now
            } else if let t = busyAt[s.id], now.timeIntervalSince(t) < 5 {
                quieted = true
            }
        }
        if quieted {
            Task { @MainActor in
                try? await Task.sleep(for: .seconds(5.2))
                withAnimation(.smooth(duration: 0.4)) { self.settleTick += 1 }
            }
        }
        sessions = list.sorted { $0.sortMs > $1.sortMs }
        loaded = true
        for s in list {
            if let instance = s.instance { stores[s.id]?.belongs(to: instance) }
        }
        // Sessions seen for the first time start read, unless their computer keeps what was
        // seen; the open one stays read.
        var changed = false
        for s in list where (lastSeen[s.id] == nil && !keepsSeen(s.id)) || s.id == visible {
            let seen = max(lastSeen[s.id] ?? 0, s.lastReplyMs)
            if lastSeen[s.id] != seen { lastSeen[s.id] = seen; changed = true }
        }
        if changed { saveSeen() }
        for s in list where s.id == visible || looked[s.id] != nil {
            if s.id == visible { look(s) }
            tell(s)
        }
    }

    /// The status that decides a session's section: one that just stopped working stays with
    /// the working ones for a few seconds, so a pause between two steps does not bounce it
    /// down to "Done" and back.
    func steadyStatus(_ s: SessionInfo) -> Status {
        if s.status == .working || s.status == .blocked { return s.status }
        if let t = busyAt[s.id], Date().timeIntervalSince(t) < 5 { return .working }
        return s.status
    }

    /// Keeps track of sessions the Mac stopped listing, and deletes what is kept for those
    /// gone for a while (that pass at most once a minute). An empty list says nothing: a Mac
    /// still starting up, not every session ended.
    private func prune(_ list: [SessionInfo]) {
        let storages = allStorages
        guard !storages.isEmpty, !list.isEmpty else { return }
        let alive = Set(list.map(\.id)).union(provisional.keys)
        for s in storages { s.present(alive) }
        guard prunedAt.map({ Date().timeIntervalSince($0) > 60 }) ?? true else { return }
        prunedAt = Date()
        let gone = storages.reduce(into: Set<String>()) { $0.formUnion($1.prune(keeping: alive)) }
        lastSeen = loadSeen()
        for id in stores.keys where gone.contains(id) && stores[id]?.watcher == nil && stores[id]?.sending == false {
            stores[id] = nil
            recency.removeAll { $0 == id }
        }
    }

    // MARK: Unread

    /// The agent's latest message is newer than anything you wrote since, and you have not
    /// seen it here or on the Mac.
    func isUnread(_ s: SessionInfo) -> Bool {
        let mine = lastSeen[s.id] ?? (keepsSeen(s.id) ? 0 : .max)
        return s.lastReplyMs > 0 && s.lastReplyMs >= s.lastMessageMs && s.lastReplyMs > max(mine, s.seenMs)
    }

    func markSeen(_ id: String) {
        guard let s = info(id) else { return }
        look(s)
        tell(s)
        let seen = max(lastSeen[id] ?? 0, s.lastReplyMs)
        guard lastSeen[id] != seen else { return }
        lastSeen[id] = seen
        saveSeen()
    }

    /// Its replies so far were seen here: its computer is to hear it, if it keeps that.
    private func look(_ s: SessionInfo) {
        guard keepsSeen(s.id), s.lastReplyMs > s.seenMs else { return }
        looked[s.id] = max(looked[s.id] ?? 0, s.lastReplyMs)
    }

    /// Tells the computer what was seen here until its list says it heard: once each, again
    /// after a failure with the next list.
    private func tell(_ s: SessionInfo) {
        guard let at = looked[s.id] else { return }
        if s.seenMs >= at || !keepsSeen(s.id) {
            looked[s.id] = nil
            return
        }
        guard told[s.id] != at else { return }
        let id = s.id
        told[id] = at
        Task {
            if await !tellSeen(id, at, s.instance), told[id] == at { told[id] = nil }
        }
    }

    // MARK: Stores

    /// The session's store, made (from its cache) if it is not in memory.
    func store(_ id: String) -> SessionStore {
        if let s = stores[id] {
            if recency.last != id {
                recency.removeAll { $0 == id }
                recency.append(id)
            }
            return s
        }
        let s = SessionStore(id: id, storage: storage(for: id))
        if let instance = info(id)?.instance { s.belongs(to: instance) }
        stores[id] = s
        recency.append(id)
        return s
    }

    /// The store that holds `s`'s session now. A delivery reports to it when it ends: `s` may have
    /// been let go meanwhile (the list switched to another Mac and back) and the session's store
    /// made anew from disk. One of a Mac no longer in use stays `s`.
    func current(_ s: SessionStore) -> SessionStore {
        if stores[s.id] === s { return s }
        guard let storage, !storage.wiped, storage.mac == s.storage?.mac else { return s }
        return store(s.id)
    }

    /// Stores in memory (watched or not).
    var loadedStores: [SessionStore] { Array(stores.values) }

    /// Lets go of stores not on screen beyond the newest `spare`, saving their chats first. One
    /// with a message on its way stays: made again from disk meanwhile, it would have that
    /// message twice (the delivery writes the same outbox).
    func evict(keeping onScreen: Set<String>, spare limit: Int = keepStores) {
        // Without a disk (the demo) a store let go would be gone.
        guard storage != nil else { return }
        var spare = recency.filter { !onScreen.contains($0) && stores[$0]?.sending != true }
        while spare.count > limit {
            let id = spare.removeFirst()
            stores[id]?.saveChat()
            stores[id] = nil
            recency.removeAll { $0 == id }
        }
    }

    func saveAll() {
        guard let storage else { return }
        if !sessions.isEmpty { storage.sessions = encodeSessions(list: sessions) }
        for s in stores.values { s.saveChat() }
    }
}
