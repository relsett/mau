import Foundation
import Observation

/// A message you sent. It shows at the end of the chat at once and stays there until the
/// agent's transcript has it (then that copy takes over); on failure it stays with a Retry,
/// so nothing typed is ever lost.
struct Outgoing: Identifiable, Codable, Equatable {
    var id = UUID()
    var text: String
    var failed = false
    /// When the Mac confirmed it; nil while it is on its way.
    var deliveredAt: Date?
    /// When you first sent it: a copy in the transcript from before then is not this one.
    var sentAt: Date?
    /// What the Mac checks the message's age against (Unix ms): when you pressed Send, or the
    /// last Retry. The Mac refuses a message that has become too old.
    var sentMs: Int64?
    /// Attached photos (file names for `Uploads.url`).
    var images: [String]?
    /// Where the Mac saved them, once uploaded (a retry does not upload again).
    var remote: [String]?
    /// Why it did not go.
    var error: String?
    /// The session it was written to (`SessionInfo.instance`): a later session with the same
    /// id is another one. Nil from versions before, or a host that does not say.
    var instance: String?

    init(text: String, images: [String]? = nil, deliveredAt: Date? = nil, instance: String? = nil, now: Date = Date()) {
        self.text = text
        self.images = images
        self.deliveredAt = deliveredAt
        self.instance = instance
        sentAt = now
        sentMs = Int64(now.timeIntervalSince1970 * 1000)
    }
}

/// Everything the phone knows about one session. Each session has its own store, so a
/// screen only ever shows its own session's content — cached first, then live.
@Observable @MainActor
final class SessionStore {
    let id: String
    @ObservationIgnored let storage: MacStorage?

    // Chat
    private(set) var items: [ChatItem] = []
    /// `items` as the chat draws them, made once per change.
    private(set) var blocks: [Block] = []
    /// The files the agent changed since your last message.
    private(set) var changes: [TurnChanges.File] = []
    /// The transcript `items` came from (kept with the on-disk cache).
    private(set) var chatKey: String?
    /// Photos you sent with a message, by its chat index (the transcript only says "[Image #1]").
    private(set) var attachments: [UInt64: [String]] = [:]
    /// Where the next watch starts, as the core worked it out (see `SessionListener.chat`).
    @ObservationIgnored var resume: UInt64 = 0
    /// While you read back past what is kept in memory: items from here on stay. Nil: only the
    /// newest `keep` stay.
    @ObservationIgnored var floor: UInt64?
    /// Your messages in the transcript that took the place of one sent from here: they appear
    /// in its place, without the arrival of something new.
    @ObservationIgnored private(set) var tookOver: Set<UInt64> = []
    @ObservationIgnored private var chatDirty = false
    @ObservationIgnored private var itemIndex: [UInt64: Int] = [:]
    static let keep = 600
    /// On disk: a session opens instantly with these, then only what is new arrives.
    static let cached = 300

    // State
    var status: Status?
    var choices: [Choice] = []
    /// What the agent is doing right now ("Billowing… 7m 26s"), while it works.
    var activity: String?
    /// The agent's question while it waits for an answer.
    var question: String?
    /// Model, context, limits and the agent's plan.
    var meta: Meta?
    /// Claude's question form while it waits for answers.
    var form: QuestionForm?
    /// The form's answers are on their way.
    var formSending = false
    /// A tap on an agy alert. Wait for the watch, never reconstruct a form from a push.
    var checkQuestion = false
    var questionClosed = false
    /// Stop was tapped; cleared when the agent stops working.
    var stopping = false
    var gone = false
    /// The watch has delivered since it (re)started: what is shown is current.
    var fresh = false

    // A Desktop thread may report its status before the Mac can read its history.
    // Only Chat settles that wait. Older hosts send nothing for an unchanged cache
    // or a thread we just started without a first message.
    enum DesktopHistory: Equatable {
        case new, loading(Int), failed, ready

        var pending: Bool {
            switch self {
            case .loading, .failed: true
            case .new, .ready: false
            }
        }
    }
    private(set) var desktopHistory: DesktopHistory?

    func beginHistory() {
        let local = HostID.split(id).id
        guard local.hasPrefix("codex-app:"), !local.contains("#"), desktopHistory != .new else { return }
        desktopHistory = items.isEmpty ? .loading(generation) : .ready
    }

    func historyTimedOut(_ watch: Int) {
        guard generation == watch, desktopHistory == .loading(watch) else { return }
        desktopHistory = .failed
    }

    func newDesktopThread() { desktopHistory = .new }

    var outbox: [Outgoing] = [] { didSet { saveOutbox() } }
    var pendingChoice: String?
    /// Text handed back to the composer (Edit on an unsent message).
    var injected: String?
    /// The agent waits for your words (you answered "No, and tell it…"): focus the field.
    var wantsText = false
    /// The commands sent with a message's run button ("<idx> <command>"), while the app runs.
    var ran: Set<String> = []

    // Watching
    @ObservationIgnored var watcher: Watcher?
    @ObservationIgnored var generation = 0
    /// When the current watch started; the first chat is timed against it.
    @ObservationIgnored var watchStarted: Date?

    init(id: String, storage: MacStorage?) {
        self.id = id
        self.storage = storage
        AppModel.trace("cache read")
        loadChat()
        AppModel.trace("cache loaded items=\(items.count)")
        if let data = storage?.outbox(id), let saved = try? JSONDecoder().decode([Outgoing].self, from: data) {
            // Whatever was in flight when the app died did not get a confirmation. One still on
            // its way in this run (this store was let go and made again meanwhile) is not failed:
            // its delivery reports to this store when it ends.
            outbox = saved.map { o in
                var o = o
                if o.deliveredAt == nil && !Self.inFlight.contains(o.id) { o.failed = true }
                return o
            }
        }
    }

    /// The session behind this id as the Mac lists it (`SessionInfo.instance`): what is sent
    /// here is marked with it. Nil until the Mac says.
    private(set) var instance: String?
    /// The session that had this id before the phone started a new one under it: a list that
    /// still shows it is older than the start.
    @ObservationIgnored private var replaced: String?

    /// The Mac lists `instance` under this id. What was written to an earlier session with the
    /// same id goes (Herdr hands a closed pane's id out again, and that session's unsent
    /// messages showed up in the new one); what was written before anyone knew (nil) is this
    /// session's from now on.
    func belongs(to instance: String) {
        guard instance != replaced else { return }
        replaced = nil
        self.instance = instance
        let box = outbox.compactMap { o -> Outgoing? in
            if Self.inFlight.contains(o.id) || o.instance == instance { return o }
            guard o.instance == nil else { return nil }
            var o = o
            o.instance = instance
            return o
        }
        if box.count != outbox.count { AppModel.trace("outbox of an earlier session dropped: \(outbox.count - box.count)") }
        if box != outbox { outbox = box }
    }

    /// The phone started a new session under this id: what was kept under it is an earlier
    /// session's.
    func startedAnew() {
        replaced = instance
        instance = nil
        let box = outbox.filter { Self.inFlight.contains($0.id) }
        if box != outbox { outbox = box }
    }

    /// Messages being delivered in this run, in any store.
    static var inFlight: Set<UUID> = []

    /// A message of this session is on its way: the store is not let go meanwhile.
    var sending: Bool { outbox.contains { Self.inFlight.contains($0.id) } }

    /// Where a watch starts.
    var chatFrom: UInt64 { resume }
    /// The Mac has older messages than the ones here.
    var hasEarlier: Bool { (items.first?.idx ?? 0) > 0 }
    /// The index a new item would get (the demo makes its own).
    var nextIndex: UInt64 { items.last.map { $0.idx + 1 } ?? 0 }

    /// What you were typing here.
    var draft: String {
        get { storage?.draft(id) ?? "" }
        set { storage?.setDraft(newValue, for: id) }
    }

    func apply(_ events: [SessionEvent]) {
        if !events.isEmpty && !fresh {
            fresh = true
            AppModel.trace("first session event")
        }
        var chatChanged = false
        for event in events {
            switch event {
            case .chat(let new, let reset, let key, let resume):
                if desktopHistory != nil { desktopHistory = .ready }
                if let key { chatKey = key }
                self.resume = resume
                chatDirty = true
                if let t = watchStarted {
                    watchStarted = nil
                    AppModel.log.notice("first chat \(self.id, privacy: .private): \(new.count) items after \(Date().timeIntervalSince(t), format: .fixed(precision: 2)) s")
                }
                // An unchanged cursor only acknowledges the cache. Avoid rebuilding
                // hundreds of blocks on the main thread for an empty delta.
                if reset || !new.isEmpty {
                    AppModel.trace("history items=\(new.count) reset=\(reset)")
                    merge(new, reset: reset)
                    chatChanged = true
                }
            case .state(let s, let c, let a, let q, let f):
                if s != .working { stopping = false }
                if checkQuestion || s == .blocked {
                    questionClosed = checkQuestion && (s == .idle || s == .working)
                    checkQuestion = false
                }
                if f != form { formSending = false }
                form = f
                status = s
                choices = c
                activity = a
                question = q
                pendingChoice = nil
            case .meta(let m):
                meta = m
            case .gone:
                desktopHistory = nil
                gone = true
                checkQuestion = false
                questionClosed = false
                formSending = false
                pendingChoice = nil
                choices = []
                question = nil
                form = nil
            }
        }
        if chatChanged {
            trim()
            rebuild()
        }
    }

    /// New items into the chat: an index we hold is replaced (a tool call that finished),
    /// others are added in order.
    private func merge(_ new: [ChatItem], reset: Bool) {
        // A new transcript (/clear, /resume): start over.
        if reset {
            items.removeAll()
            itemIndex.removeAll()
            attachments.removeAll()
            tookOver.removeAll()
        }
        // Your message reached the transcript: its copy there replaces the local one. The outbox
        // is written only when something leaves it (each write saves it): a long chat arriving
        // must not save it once per message.
        if outbox.contains(where: { $0.deliveredAt != nil }) {
            var box = outbox
            for item in new where item.role == .user {
                let said = Self.normalized(item.text)
                // Also one already said not to be in the chat: its copy came late after all.
                if let i = box.firstIndex(where: { o in
                    o.deliveredAt != nil && item.atMs >= Self.since(o) && Self.same(Self.normalized(o.text), said)
                }) {
                    let taken = box.remove(at: i)
                    if let images = taken.images, !images.isEmpty { attachments[item.idx] = images }
                    tookOver.insert(item.idx)
                    // The Mac took these before this one, and the agent takes messages in order:
                    // it passed these by.
                    box = box.map { o in
                        (o.deliveredAt ?? .distantFuture) < (taken.deliveredAt ?? .distantPast) && item.atMs > Self.since(o) + 8_000 ? Self.unseen(o) : o
                    }
                    continue
                }
                // Went in one with others (queued ones taken together, or one joined to a prompt
                // Claude put back after Stop, by an older host): this copy is theirs.
                let within = box.filter { o in o.deliveredAt != nil && item.atMs >= Self.since(o) && Self.within(Self.normalized(o.text), said) }
                if !within.isEmpty {
                    box.removeAll { o in within.contains { $0.id == o.id } }
                    tookOver.insert(item.idx)
                    continue
                }
                // Not one of these: written well after a message was sent, it says the agent
                // passed that one by.
                box = box.map { o in item.atMs > Self.since(o) + 8_000 ? Self.unseen(o) : o }
            }
            // A turn may hold a queued message back for long.
            if status != .working { box = Self.unseenLong(box) }
            if box != outbox { outbox = box }
        }
        var needsSort = false
        for item in new {
            if let i = itemIndex[item.idx] {
                items[i] = item
            } else {
                if let last = items.last, last.idx > item.idx { needsSort = true }
                itemIndex[item.idx] = items.count
                items.append(item)
            }
        }
        if needsSort {
            items.sort { $0.idx < $1.idx }
            reindex()
        }
    }

    private func reindex() {
        itemIndex = Dictionary(uniqueKeysWithValues: items.enumerated().map { ($1.idx, $0) })
    }

    /// Keeps the newest `keep` items in memory (a little over, so not every item trims).
    private func trim() {
        guard floor == nil, items.count > Self.keep + Self.keep / 4 else { return }
        items.removeFirst(items.count - Self.keep)
        reindex()
        let first = items[0].idx
        attachments = attachments.filter { $0.key >= first }
    }

    private func rebuild() {
        blocks = Block.make(items, attachments: attachments, uploads: storage?.uploads ?? [:])
        changes = TurnChanges.of(items)
    }

    /// Done reading back: memory goes back to the newest items.
    func releaseEarlier() {
        guard floor != nil else { return }
        floor = nil
        trim()
        rebuild()
    }

    /// The Mac has it. It stays in view until the transcript shows it (it may already: the
    /// agent can be faster than the confirmation), also while the chat is still empty: a new
    /// session's transcript comes a moment later, and the message must not go and come back.
    /// Only a session that will never have a chat (`chatless`) lets it go at once.
    func delivered(_ id: UUID, chatless: Bool = false) {
        guard let i = outbox.firstIndex(where: { $0.id == id }) else { return }
        let said = Self.normalized(outbox[i].text)
        // Only a copy written after it was sent counts (the same "ok" may be in the history).
        let since = Self.since(outbox[i])
        let match = items.suffix(30).last { $0.role == .user && $0.atMs >= since && Self.same(said, Self.normalized($0.text)) }
        if let match, let images = outbox[i].images, !images.isEmpty {
            attachments[match.idx] = images
            chatDirty = true
            rebuild()
        }
        if let match { tookOver.insert(match.idx) }
        if match != nil || (chatless && chatKey == nil && items.isEmpty) {
            outbox.remove(at: i)
        } else {
            outbox[i].deliveredAt = Date()
        }
    }

    /// A message the Mac has that the chat passed by (a dialog took the keys, or it was
    /// rewritten), or that it has not shown for a quarter of an hour while the agent was not
    /// working, will not show any more: it says so and offers Retry, Edit and Delete,
    /// rather than sitting as "Sent" under everything newer. A copy that still comes takes its place.
    private static func unseen(_ o: Outgoing) -> Outgoing {
        guard o.deliveredAt != nil, !o.failed else { return o }
        var o = o
        o.failed = true
        o.error = String(localized: "It didn't reach the chat.")
        return o
    }

    private static func unseenLong(_ box: [Outgoing], now: Date = Date()) -> [Outgoing] {
        box.map { o in (o.deliveredAt.map { now.timeIntervalSince($0) } ?? 0) > 900 ? unseen(o) : o }
    }

    /// It did not go: kept with a Retry and the reason.
    func failed(_ id: UUID, _ error: Error) {
        guard let i = outbox.firstIndex(where: { $0.id == id }) else { return }
        outbox[i].failed = true
        outbox[i].error = error.userMessage
    }

    /// Retry: a new attempt, with a new time for the Mac's age check (the old one may be
    /// too old now). Returns false if it is no longer here.
    func retrying(_ id: UUID, now: Date = Date()) -> Bool {
        guard let i = outbox.firstIndex(where: { $0.id == id }) else { return false }
        outbox[i].failed = false
        outbox[i].error = nil
        // On its way again: only a copy from now on is this one (one the chat passed by had one).
        outbox[i].deliveredAt = nil
        outbox[i].sentAt = now
        outbox[i].sentMs = Int64(now.timeIntervalSince1970 * 1000)
        return true
    }

    private static func since(_ o: Outgoing) -> Int64 {
        Int64(((o.sentAt ?? .distantPast).timeIntervalSince1970 - 5) * 1000)
    }

    /// Photo paths and "[Image #1]" marks do not count: the transcript has one where we had
    /// the other.
    private static func normalized(_ s: String) -> String {
        Uploads.strip(s).text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    /// `a` is one of the messages that went in `b`: a whole run of its words, or its end (a
    /// message typed after another text without a break; long enough not to be any word's end).
    private static func within(_ a: String, _ b: String) -> Bool {
        !a.isEmpty && a != b && (" \(b) ".contains(" \(a) ") || (a.count > 10 && b.hasSuffix(a)))
    }

    private static func same(_ a: String, _ b: String) -> Bool {
        a == b || (a.count > 40 && b.hasPrefix(String(a.prefix(60)))) || (b.count > 40 && a.hasPrefix(String(b.prefix(60))))
    }

    /// Puts a full item (fetched on demand) in place of its clipped copy.
    func replace(_ item: ChatItem) {
        guard let i = itemIndex[item.idx] else { return }
        items[i] = item
        chatDirty = true
        rebuild()
    }

    // MARK: On-disk chat cache

    func saveChat() {
        // A confirmed empty reset must replace the old snapshot on disk too.
        guard chatDirty, let storage else { return }
        chatDirty = false
        let kept = items.suffix(Self.cached)
        let first = kept.first?.idx ?? 0
        let cache = ChatCache(key: chatKey, items: Array(kept), resume: resume,
                              attachments: attachments.filter { $0.key >= first }.map { Attachment(idx: $0.key, images: $0.value) })
        storage.writeChat(encodeChat(cache: cache), for: id)
    }

    private func loadChat() {
        guard let storage, let data = try? Data(contentsOf: storage.chatURL(id)),
              let cache = decodeChat(data: data) else { return }
        chatKey = cache.key
        resume = cache.resume
        merge(cache.items, reset: true)
        for a in cache.attachments { attachments[a.idx] = a.images }
        rebuild()
    }

    /// Demo data only.
    func seed(items: [ChatItem], status: Status, choices: [Choice], activity: String?, question: String?) {
        merge(items, reset: true)
        rebuild()
        self.status = status
        self.choices = choices
        self.activity = activity
        self.question = question
    }

    private func saveOutbox() {
        guard let storage else { return }
        storage.setOutbox(outbox.isEmpty ? nil : try? JSONEncoder().encode(outbox), for: id)
    }
}

enum SessionEvent: Sendable {
    /// Items, whether they start a new transcript, its key, and where the next watch starts.
    case chat([ChatItem], Bool, String?, UInt64)
    case state(Status, [Choice], String?, String?, QuestionForm?)
    case meta(Meta)
    case gone
}

/// What the chat draws: messages, and runs of tool calls folded into one card.
struct Block: Identifiable {
    enum Kind {
        case user(ChatItem, UserText)
        /// An answer and the pictures on the Mac it names.
        case assistant(ChatItem, [String])
        case note(ChatItem)
        case steps([ChatItem])
        /// A subagent: its own row, which opens its chat.
        case agent(ChatItem)
        case recap(ChatItem)
    }

    let kind: Kind
    /// The day above it, when a day starts: "Today", "Yesterday", "12 Nov". Each message
    /// shows its own time.
    var header: String?

    var id: UInt64 {
        switch kind {
        case .user(let i, _), .assistant(let i, _), .note(let i), .agent(let i), .recap(let i): i.idx
        case .steps(let s): s[0].idx
        }
    }

    /// When it was written (the last step for a run of steps).
    var time: Int64? {
        switch kind {
        case .user(let i, _), .assistant(let i, _), .note(let i), .agent(let i), .recap(let i): i.atMs
        case .steps(let s): s.last?.atMs
        }
    }

    @MainActor
    static func make(_ items: [ChatItem], attachments: [UInt64: [String]], uploads: [String: String]) -> [Block] {
        var out: [Block] = []
        var run: [ChatItem] = []
        func add(_ kind: Kind) {
            var block = Block(kind: kind)
            block.header = header(block.time, before: out.last?.time)
            out.append(block)
        }
        func flush() {
            if !run.isEmpty { add(.steps(run)) }
            run = []
        }
        for item in items {
            switch item.role {
            case .tool where item.tool?.agent != nil: flush(); add(.agent(item))
            case .tool: run.append(item)
            case .user: flush(); add(.user(item, UserText(item.text, attached: attachments[item.idx], uploads: uploads)))
            case .assistant: flush(); add(.assistant(item, RemoteImages.paths(in: item.text)))
            case .note: flush(); add(.note(item))
            case .recap: flush(); add(.recap(item))
            }
        }
        flush()
        return out
    }

    private static func header(_ ms: Int64?, before prevMs: Int64?) -> String? {
        guard let ms, ms > 0 else { return nil }
        let date = Date(timeIntervalSince1970: Double(ms) / 1000)
        let cal = Calendar.current
        guard let prevMs, prevMs > 0 else { return cal.isDateInToday(date) ? nil : day(date) }
        let prev = Date(timeIntervalSince1970: Double(prevMs) / 1000)
        return cal.isDate(prev, inSameDayAs: date) ? nil : day(date)
    }

    private static func day(_ date: Date) -> String {
        if Calendar.current.isDateInToday(date) { return String(localized: "Today") }
        if Calendar.current.isDateInYesterday(date) { return String(localized: "Yesterday") }
        return date.formatted(.dateTime.day().month(.abbreviated))
    }
}

/// Your message as the bubble shows it: photo paths and "[Image #1]" marks stand for photos,
/// so the photos show instead (the ones we know) and the rest is counted.
struct UserText: Equatable {
    let text: String
    let photos: [String]
    let missing: Int

    init(_ raw: String, attached: [String]?, uploads: [String: String]) {
        let (shown, files) = Uploads.strip(raw)
        text = shown
        photos = attached ?? files.compactMap { uploads[$0] }
        missing = attached == nil ? files.count - photos.count + raw.matches(of: /\[Image #\d+\]/).count : 0
    }
}

/// Receives a watcher's callbacks on the core's threads and hands them to the store on the
/// main thread, in order and batched (one main-thread hop per burst of events).
final class SessionBridge: SessionListener, @unchecked Sendable {
    private let lock = NSLock()
    private var queue: [SessionEvent] = []
    private var scheduled = false
    private weak var store: SessionStore?
    private let generation: Int

    @MainActor init(store: SessionStore) {
        self.store = store
        self.generation = store.generation
    }

    func chat(items: [ChatItem], reset: Bool, key: String?, resume: UInt64) { push(.chat(items, reset, key, resume)) }
    func state(status: Status, choices: [Choice], activity: String?, question: String?, form: QuestionForm?) {
        push(.state(status, choices, activity, question, form))
    }
    func meta(meta: Meta) { push(.meta(meta)) }
    func gone() { push(.gone) }

    private func push(_ event: SessionEvent) {
        let schedule = lock.withLock {
            queue.append(event)
            if scheduled { return false }
            scheduled = true
            return true
        }
        if schedule { DispatchQueue.main.async { self.drain() } }
    }

    private func drain() {
        let events = lock.withLock {
            scheduled = false
            defer { queue.removeAll() }
            return queue
        }
        MainActor.assumeIsolated {
            // A stopped watcher's late callbacks must not touch the next watch.
            guard let store, store.generation == generation else { return }
            store.apply(events)
        }
    }
}
