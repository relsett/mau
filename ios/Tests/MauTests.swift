import WebKit
import XCTest
@testable import Mau

/// A Mac that records what it was asked and fails when told to.
@MainActor
final class FakeBackend: Backend {
    struct Sent { let text: String; let session: String; let sentMs: Int64 }
    var sent: [Sent] = []
    var failNext: Error?

    func watch(_ store: SessionStore) -> Watcher? { nil }
    func send(_ text: String, to session: String, sentMs: Int64) async throws {
        sent.append(Sent(text: text, session: session, sentMs: sentMs))
        if let e = failNext {
            failNext = nil
            throw e
        }
    }
    func upload(_ name: String, for session: String) async throws -> String { "/Users/me/.config/mau/uploads/\(name)" }
    func key(_ key: String, in session: String) async throws {}
    func answer(_ key: String, question: String?, in session: String) async throws {}
    func answerForm(_ answers: [FormAnswer], requestId: String?, in session: String) async throws {}
    func setMode(_ mode: String, in session: String) async throws {}
    func complete(_ word: String, in session: String) async throws -> [Completion] { [] }
    func taskOutput(_ path: String) async throws -> String { "" }
    func item(_ idx: UInt64, in session: String) async throws -> ChatItem { throw MauError.Unreachable }
    func image(_ path: String) async -> URL? { nil }
    func fileInfo(_ path: String, in session: String) async throws -> RemoteFile { throw MauError.Unreachable }
    func fetchFile(_ path: String, in session: String, have: Int64?, dest: String, progress: CopyProgress) async throws -> RemoteFile { throw MauError.Unreachable }
    func rename(_ session: String, to title: String) async throws {}
    func close(_ session: String) async throws {}
    func folders() async throws -> [String] { [] }
    func capabilities(on host: String?) async throws -> Capabilities { Capabilities(agents: [], holders: [], words: [:]) }
    func places() async throws -> Places { Places(spaces: [], starts: nil, makes: nil) }
    func dir(_ path: String) async throws -> Dir { Dir(path: path, children: []) }
    func recent() async throws -> [PastSession] { [] }
    func newSession(agent: String, cwd: String, prompt: String?, resume: String?, space: String?, model: String?, holder: String?, spaceName: String?, host: String?) async throws -> String { "new" }
    func registerLive(token: String, start: Bool) async throws {}
    func modelInfo(_ name: String) async throws -> ModelInfo { throw MauError.Unreachable }
    func fetchModelFile(_ name: String, path: String, offset: UInt64, dest: String, progress: CopyProgress) async throws -> UInt64 { 0 }
    func keepDictation(id: String, at: Int64, text: String, engine: String, path: String) async throws {}
    /// The sessions whose computers were sent a take, and the tokens that stop them; each is
    /// read as `heard` after `news`, or fails with `unheard`.
    var transcribed: [String] = []
    var cancels: [CancelToken] = []
    var heard = Heard(text: "heard", language: "en")
    var unheard: Error?
    var news: (TranscribeListener) async throws -> Void = { _ in }
    func transcribe(_ path: String, for session: String, languages: [String], listener: TranscribeListener, cancel: CancelToken) async throws -> Heard {
        transcribed.append(session)
        cancels.append(cancel)
        try await news(listener)
        if let e = unheard { throw e }
        return heard
    }
}

private func msg(_ idx: UInt64, _ role: Role, _ text: String, at: Int64 = 0) -> ChatItem {
    ChatItem(idx: idx, role: role, text: text, detail: nil, atMs: at, tool: nil, clipped: false)
}

private func step(_ idx: UInt64, running: Bool) -> ChatItem {
    ChatItem(idx: idx, role: .tool, text: "$ ls", detail: nil, atMs: 0,
             tool: Tool(name: "Bash", state: running ? .running : .done, output: nil, agent: nil, files: []), clipped: false)
}

@MainActor
final class SessionStoreTests: XCTestCase {
    func testQuestionTapUsesTheCurrentState() {
        let s = SessionStore(id: "s", storage: nil)
        s.checkQuestion = true
        s.apply([.state(.idle, [], nil, nil, nil)])
        XCTAssertTrue(s.questionClosed)
        s.apply([.state(.blocked, [], nil, nil, nil)])
        XCTAssertFalse(s.questionClosed)
        s.checkQuestion = true
        s.apply([.state(.blocked, [], nil, nil, nil), .state(.working, [], nil, nil, nil)])
        XCTAssertFalse(s.questionClosed)
        s.checkQuestion = true
        s.apply([.gone])
        XCTAssertFalse(s.checkQuestion)
        XCTAssertTrue(s.gone)
        XCTAssertNil(s.form)
    }

    func testMergeReplacesByIndexKeepsOrderAndStartsOverOnReset() {
        let s = SessionStore(id: "s", storage: nil)
        s.apply([.chat([msg(0, .user, "hi"), step(1, running: true), msg(2, .assistant, "ok")], false, "k", 1)])
        XCTAssertEqual(s.items.map(\.idx), [0, 1, 2])
        XCTAssertEqual(s.chatKey, "k")
        // The running step finished; something older came late.
        s.apply([.chat([step(1, running: false), msg(5, .assistant, "five"), msg(4, .user, "four")], false, nil, 6)])
        XCTAssertEqual(s.items.map(\.idx), [0, 1, 2, 4, 5])
        XCTAssertEqual(s.items[1].tool?.state, .done)
        // Where the next watch starts is what the core said.
        XCTAssertEqual(s.chatFrom, 6)
        s.apply([.chat([msg(0, .user, "new transcript")], true, "k2", 1)])
        XCTAssertEqual(s.items.map(\.text), ["new transcript"])
        XCTAssertEqual(s.chatFrom, 1)
    }

    func testBlocksFoldStepsAndAreMadeOncePerChange() {
        let s = SessionStore(id: "s", storage: nil)
        s.apply([.chat([msg(0, .user, "go"), step(1, running: false), step(2, running: false), msg(3, .assistant, "done")], false, nil, 4)])
        XCTAssertEqual(s.blocks.map(\.id), [0, 1, 3])
        guard case .steps(let steps) = s.blocks[1].kind else { return XCTFail("steps") }
        XCTAssertEqual(steps.count, 2)
    }

    func testMemoryKeepsTheNewestItems() {
        let s = SessionStore(id: "s", storage: nil)
        let many = (0..<UInt64(SessionStore.keep * 2)).map { msg($0, .assistant, "m\($0)") }
        s.apply([.chat(many, false, nil, UInt64(many.count))])
        XCTAssertEqual(s.items.count, SessionStore.keep)
        XCTAssertEqual(s.items.last?.idx, UInt64(many.count - 1))
        XCTAssertTrue(s.hasEarlier)
    }

    func testTranscriptCopyReplacesADeliveredMessage() {
        let s = SessionStore(id: "s", storage: nil)
        s.apply([.chat([msg(0, .assistant, "hello")], false, "k", 1)])
        let o = Outgoing(text: "fix   the test")
        s.outbox.append(o)
        s.delivered(o.id)
        XCTAssertEqual(s.outbox.count, 1, "kept until the transcript has it")
        s.apply([.chat([msg(1, .user, "fix the test", at: AppModel.nowMs)], false, nil, 2)])
        XCTAssertTrue(s.outbox.isEmpty)
        XCTAssertTrue(s.tookOver.contains(1), "the copy takes the place of the sent message")
    }

    /// A new session's chat is empty when the Mac confirms: the message stays until the
    /// transcript has it, instead of going and coming back.
    func testMessageInAnEmptyChatStaysUntilTheTranscriptHasIt() {
        let s = SessionStore(id: "s", storage: nil)
        let o = Outgoing(text: "first")
        s.outbox.append(o)
        s.delivered(o.id)
        XCTAssertEqual(s.outbox.count, 1)
        s.apply([.chat([msg(0, .user, "first", at: AppModel.nowMs), msg(1, .assistant, "ok")], false, "k", 2)])
        XCTAssertTrue(s.outbox.isEmpty)
    }

    /// The transcript moved on to a newer message without this one: it says it did not reach
    /// the chat (Retry, Edit, Delete), instead of sitting as "Sent" under everything newer.
    func testMessageTheTranscriptSkippedSaysSoWhenANewerOneComes() {
        let s = SessionStore(id: "s", storage: nil)
        s.apply([.chat([msg(0, .assistant, "hello")], false, "k", 1)])
        let sent = Date(timeIntervalSinceNow: -20)
        let o = Outgoing(text: "lost in a dialog", now: sent)
        s.outbox.append(o)
        s.delivered(o.id)
        // Something else of yours, a moment after it: may still come (typed on the Mac).
        s.apply([.chat([msg(1, .user, "typed on the Mac", at: Int64(sent.timeIntervalSince1970 * 1000) + 1000)], false, nil, 2)])
        XCTAssertEqual(s.outbox.map(\.failed), [false])
        s.apply([.chat([msg(2, .user, "a later one", at: AppModel.nowMs)], false, nil, 3)])
        XCTAssertEqual(s.outbox.map(\.failed), [true])
        XCTAssertEqual(s.outbox.first?.error, String(localized: "It didn't reach the chat."))
        // A copy that comes after all still takes its place.
        s.apply([.chat([msg(3, .user, "lost in a dialog", at: AppModel.nowMs)], false, nil, 4)])
        XCTAssertTrue(s.outbox.isEmpty)
    }

    func testPeerMessagesDoNotMatchOrInvalidateOutbox() {
        let s = SessionStore(id: "s", storage: nil)
        s.apply([.chat([msg(0, .assistant, "hello")], false, "k", 1)])
        let sent = Date(timeIntervalSinceNow: -20)
        let o = Outgoing(text: "DONE: ok", now: sent)
        s.outbox.append(o)
        s.delivered(o.id)
        let peer = ChatItem(idx: 1, role: .user, text: "DONE: ok", detail: nil, atMs: AppModel.nowMs, tool: nil, clipped: false, from: "t77")
        s.apply([.chat([peer], false, nil, 2)])
        XCTAssertEqual(s.outbox.count, 1)
        XCTAssertEqual(s.outbox[0].failed, false)
        // Nor does delivered() match an already-present peer message.
        let o2 = Outgoing(text: "DONE: ok", now: sent)
        s.outbox.append(o2)
        s.delivered(o2.id)
        XCTAssertEqual(s.outbox.count, 2)
    }

    /// After Stop, Claude Code put the stopped prompt back and an older host typed the next
    /// message after it: the chat has the two joined. That copy is this message's.
    func testAMessageJoinedToAnotherIsTakenByThatCopy() {
        let s = SessionStore(id: "s", storage: nil)
        s.apply([.chat([msg(0, .assistant, "hello")], false, "k", 1)])
        let sent = Date(timeIntervalSinceNow: -60)
        let joined = Outgoing(text: "and now this", deliveredAt: sent, now: sent)
        let short = Outgoing(text: "ok", deliveredAt: sent, now: sent)
        s.outbox = [joined, short]
        s.apply([.chat([msg(1, .user, "Write a poem about catsand now this", at: AppModel.nowMs)], false, nil, 2)])
        XCTAssertEqual(s.outbox.map(\.text), ["ok"], "a short one is not taken for the end of a word")
        // Queued ones Claude takes together.
        let a = Outgoing(text: "first thing", deliveredAt: sent, now: sent)
        let b = Outgoing(text: "second thing", deliveredAt: sent, now: sent)
        s.outbox = [a, b]
        s.apply([.chat([msg(2, .user, "first thing\nsecond thing", at: AppModel.nowMs)], false, nil, 3)])
        XCTAssertTrue(s.outbox.isEmpty)
    }

    /// A message the Mac took before one that is already in the chat will not come: it says
    /// so (Retry, Edit, Delete), and Retry sends it as new.
    func testAMessagePassedByALaterOneSaysSo() {
        let s = SessionStore(id: "s", storage: nil)
        s.apply([.chat([msg(0, .assistant, "hello")], false, "k", 1)])
        let sent = Date(timeIntervalSinceNow: -60)
        let lost = Outgoing(text: "lost in a dialog", deliveredAt: sent + 1, now: sent)
        let later = Outgoing(text: "a later one", deliveredAt: sent + 31, now: sent + 30)
        // Its photos still going up: the Mac takes it after the later one.
        let slow = Outgoing(text: "with photos", deliveredAt: sent + 40, now: sent + 2)
        s.outbox = [lost, slow, later]
        s.apply([.chat([msg(1, .user, "a later one", at: Int64((sent.timeIntervalSince1970 + 31) * 1000))], false, nil, 2)])
        XCTAssertEqual(s.outbox.map(\.text), ["lost in a dialog", "with photos"])
        XCTAssertEqual(s.outbox.map(\.failed), [true, false])
        XCTAssertEqual(s.outbox[0].error, String(localized: "It didn't reach the chat."))
        XCTAssertTrue(s.retrying(lost.id))
        XCTAssertNil(s.outbox[0].deliveredAt)
        XCTAssertFalse(s.outbox[0].failed)
        XCTAssertGreaterThan(s.outbox[0].sentAt!, sent)
    }

    /// Confirmed a quarter of an hour ago and never in the chat: it says so once the agent is
    /// not working (a long turn may still hold it queued).
    func testAMessageNeverSeenForAQuarterOfAnHourSaysSo() {
        let s = SessionStore(id: "s", storage: nil)
        let old = Outgoing(text: "long ago", deliveredAt: Date(timeIntervalSinceNow: -1000), now: Date(timeIntervalSinceNow: -1001))
        let recent = Outgoing(text: "just now", deliveredAt: Date())
        s.outbox = [old, recent]
        s.apply([.state(.working, [], nil, nil, nil)])
        s.apply([.chat([msg(0, .assistant, "news")], false, "k", 1)])
        XCTAssertEqual(s.outbox.map(\.failed), [false, false])
        s.apply([.state(.idle, [], nil, nil, nil)])
        s.apply([.chat([msg(1, .assistant, "done")], false, nil, 2)])
        XCTAssertEqual(s.outbox.map(\.failed), [true, false])
    }

    /// Two messages queued while the agent worked come together when its turn ends: each
    /// takes its own bubble's place, none goes early.
    func testQueuedMessagesTakeTheirOwnPlaces() {
        let s = SessionStore(id: "s", storage: nil)
        s.apply([.chat([msg(0, .assistant, "hello")], false, "k", 1)])
        let a = Outgoing(text: "first", now: Date(timeIntervalSinceNow: -60))
        let b = Outgoing(text: "second", now: Date(timeIntervalSinceNow: -50))
        s.outbox += [a, b]
        s.delivered(a.id)
        s.delivered(b.id)
        s.apply([.chat([msg(1, .user, "first", at: AppModel.nowMs)], false, nil, 2)])
        XCTAssertEqual(s.outbox.map(\.text), ["second"])
        XCTAssertEqual(s.outbox.map(\.failed), [false], "sent after the first: it comes next")
        s.apply([.chat([msg(2, .user, "second", at: AppModel.nowMs)], false, nil, 3)])
        XCTAssertTrue(s.outbox.isEmpty)
        XCTAssertEqual(s.tookOver, [1, 2])
    }

    func testChatlessSessionLetsTheMessageGo() {
        let s = SessionStore(id: "s", storage: nil)
        let o = Outgoing(text: "ls")
        s.outbox.append(o)
        s.delivered(o.id, chatless: true)
        XCTAssertTrue(s.outbox.isEmpty)
    }
}

@MainActor
final class OutboxTests: XCTestCase {
    private func model() -> (AppModel, FakeBackend) {
        let fake = FakeBackend()
        return (AppModel(connection: Connection(askForPush: false), list: SessionList(), backend: fake), fake)
    }

    func testSendCarriesTheTimeOfPressing() async {
        let (model, fake) = model()
        let s = model.store("tmux:%1")
        let before = AppModel.nowMs
        await model.send("hi", to: s)?.value
        XCTAssertEqual(fake.sent.count, 1)
        XCTAssertEqual(fake.sent[0].session, "tmux:%1")
        XCTAssertGreaterThanOrEqual(fake.sent[0].sentMs, before)
        XCTAssertLessThanOrEqual(fake.sent[0].sentMs, AppModel.nowMs)
        XCTAssertTrue(s.outbox.isEmpty, "a session without chat drops it once the Mac has it")
    }

    func testRefusedMessageFailsWithReasonAndRetryIsStampedAnew() async throws {
        let (model, fake) = model()
        let s = model.store("tmux:%1")
        fake.failNext = MauError.Rejected(message: "message too old")
        await model.send("hi", to: s)?.value
        let failed = try XCTUnwrap(s.outbox.first)
        XCTAssertTrue(failed.failed)
        XCTAssertEqual(failed.error, "message too old")
        try await Task.sleep(for: .milliseconds(5))
        await model.retry(failed.id, in: s)?.value
        XCTAssertEqual(fake.sent.count, 2)
        XCTAssertEqual(fake.sent[1].text, "hi")
        XCTAssertGreaterThan(fake.sent[1].sentMs, fake.sent[0].sentMs)
        XCTAssertTrue(s.outbox.isEmpty)
    }

    func testUnconfirmedMessagesComeBackFailedAfterARestart() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "mau-tests-\(UUID().uuidString)"))
        let storage = MacStorage(mac: "abcdef0123456789", defaults: defaults, caches: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
        let s = SessionStore(id: "tmux:%1", storage: storage)
        s.outbox.append(Outgoing(text: "on its way"))
        let again = SessionStore(id: "tmux:%1", storage: storage)
        XCTAssertEqual(again.outbox.map(\.failed), [true])
    }

    /// Herdr gives a closed pane's id to a new pane: the failed messages of the session that
    /// had it must not show up in the new one.
    func testAnEarlierSessionsOutboxStaysOutOfANewOne() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "mau-tests-\(UUID().uuidString)"))
        let storage = MacStorage(mac: "abcdef0123456789", defaults: defaults, caches: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
        let info = { (instance: String?) in
            SessionInfo(id: "herdr:w1:p1", backend: "herdr", agent: "claude", title: "t", cwd: "/a", status: .idle, activityMs: 1,
                        hasChat: true, lastMessageMs: 1, lastReplyMs: 0, seenMs: 0, group: "", space: nil, spaceOrder: 0, instance: instance)
        }
        let failed = { (text: String, instance: String?) -> Outgoing in
            var o = Outgoing(text: text, instance: instance)
            o.failed = true
            return o
        }
        SessionStore(id: "herdr:w1:p1", storage: storage).outbox = [failed("old", "term_a"), failed("before instances", nil)]

        // The same session, listed again: everything stays, and what was not marked is its.
        let list = SessionList()
        list.use(storage)
        list.didList([info("term_a")], visible: nil)
        let s = list.store("herdr:w1:p1")
        XCTAssertEqual(s.outbox.map(\.text), ["old", "before instances"])
        XCTAssertEqual(s.outbox.map(\.instance), ["term_a", "term_a"])

        // Another session under the same id: the earlier one's messages go, on disk too.
        list.didList([info("term_b")], visible: nil)
        XCTAssertTrue(s.outbox.isEmpty)
        XCTAssertTrue(SessionStore(id: "herdr:w1:p1", storage: storage).outbox.isEmpty)

        // A list without instances (an older host) leaves everything alone.
        s.outbox = [failed("kept", "term_b")]
        list.didList([info(nil)], visible: nil)
        XCTAssertEqual(s.outbox.map(\.text), ["kept"])
    }

    /// The phone starts a session where an earlier one had the id: the list that still shows the
    /// earlier one (not refreshed yet) neither marks new messages with it nor drops them.
    func testANewSessionFromThePhoneIgnoresTheListOfTheOneBefore() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "mau-tests-\(UUID().uuidString)"))
        let storage = MacStorage(mac: "abcdef0123456789", defaults: defaults, caches: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
        let s = SessionStore(id: "herdr:w1:p1", storage: storage)
        s.belongs(to: "term_a")
        var old = Outgoing(text: "old", instance: "term_a")
        old.failed = true
        s.outbox = [old]
        s.startedAnew()
        XCTAssertTrue(s.outbox.isEmpty)
        XCTAssertNil(s.instance)
        s.outbox.append(Outgoing(text: "new", instance: s.instance))
        s.belongs(to: "term_a")
        XCTAssertNil(s.instance, "the list from before the start")
        s.belongs(to: "term_b")
        XCTAssertEqual(s.outbox.map(\.text), ["new"])
        XCTAssertEqual(s.outbox.map(\.instance), ["term_b"])
    }

    func testDeliveryReportsItsOutcome() async {
        let (model, fake) = model()
        let s = model.store("tmux:%1")
        fake.failNext = MauError.Rejected(message: "message too old")
        let refused = await model.send("hi", to: s)?.value
        XCTAssertEqual(refused, .failed("message too old"))
        let sent = await model.send("again", to: s)?.value
        XCTAssertEqual(sent, .delivered)
    }

    /// A store let go and made again from disk while its message is on its way (another Mac and
    /// back) must not fail that message: its delivery still reports, and Retry would send it twice.
    func testAMessageOnItsWaySurvivesItsStore() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "mau-tests-\(UUID().uuidString)"))
        let storage = MacStorage(mac: "abcdef0123456789", defaults: defaults, caches: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
        let list = SessionList()
        list.use(storage)
        let s = list.store("tmux:%1")
        let o = Outgoing(text: "on its way")
        s.outbox.append(o)
        SessionStore.inFlight.insert(o.id)
        defer { SessionStore.inFlight.remove(o.id) }
        list.evict(keeping: [], spare: 0)
        XCTAssertTrue(list.current(s) === s, "not let go while a message is on its way")
        list.use(storage)
        let again = list.current(s)
        XCTAssertFalse(again === s)
        XCTAssertEqual(again.outbox.map(\.id), [o.id])
        XCTAssertEqual(again.outbox.map(\.failed), [false])
    }

    /// Forgetting the Mac while a message is on its way: its end writes nothing back.
    func testAWipedMacTakesNoLateWrites() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "mau-tests-\(UUID().uuidString)"))
        let storage = MacStorage(mac: "abcdef0123456789", defaults: defaults, caches: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
        let s = SessionStore(id: "tmux:%1", storage: storage)
        s.outbox.append(Outgoing(text: "on its way"))
        storage.wipe()
        s.failed(s.outbox[0].id, MauError.Unreachable)
        s.draft = "late"
        storage.seen = ["tmux:%1": 1]
        XCTAssertTrue(defaults.dictionaryRepresentation().keys.filter { $0.hasPrefix("mac.") }.isEmpty)
        XCTAssertFalse(FileManager.default.fileExists(atPath: storage.dataDir.path))
    }

    func testPhotosOfUnsentMessagesAreKept() throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "mau-tests-\(UUID().uuidString)"))
        let storage = MacStorage(mac: "abcdef0123456789", defaults: defaults, caches: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
        var failed = Outgoing(text: "look", images: ["a.jpg"])
        failed.failed = true
        let delivered = Outgoing(text: "done", images: ["b.jpg"], deliveredAt: Date())
        storage.setOutbox(try JSONEncoder().encode([failed, delivered]), for: "tmux:%1")
        XCTAssertEqual(MacStorage.unsentUploads(root: storage.dataDir.deletingLastPathComponent()), ["a.jpg"])
    }
}

final class WatchMessageTests: XCTestCase {
    func testAnAnswerCarriesItsQuestionAndAReplyItsSession() throws {
        let answer = try XCTUnwrap(WatchMessage(WatchMessage(op: .answer, id: "tmux:%1", text: "2", question: "Proceed?").dictionary))
        XCTAssertEqual(answer.op, .answer)
        XCTAssertEqual(answer.text, "2")
        XCTAssertEqual(answer.question, "Proceed?")
        let reply = try XCTUnwrap(WatchMessage(WatchMessage(op: .audio, id: "r", part: 1, parts: 2, session: "tmux:%1").dictionary))
        XCTAssertEqual(reply.session, "tmux:%1")
        XCTAssertEqual([reply.part, reply.parts], [1, 2])
        XCTAssertNil(WatchMessage(["op": "run", "id": "c"]), "an older watch's command run is not a message any more")
        XCTAssertNil(WatchMessage(["ok": true]), "a bare acknowledgement is not a message: the phone replies done or failed")
    }

    func testAListFromAnOlderPhoneStillReadsAndANewLinkDoesNotBreakIt() throws {
        let old = Data(#"{"sessions":[{"id":"a","title":"t","group":"g","status":"idle","unread":false,"lastMs":1}],"usage":[]}"#.utf8)
        let list = try JSONDecoder().decode(WatchSessions.self, from: old)
        XCTAssertEqual(list.sessions.count, 1)
        XCTAssertNil(list.macLink)
        XCTAssertNil(list.at)
        let newer = Data(#"{"sessions":[],"usage":[],"link":"somethingNew","at":5}"#.utf8)
        let later = try JSONDecoder().decode(WatchSessions.self, from: newer)
        XCTAssertNil(later.macLink, "a link value this watch does not know reads as no word on it")
        XCTAssertEqual(later.at, 5)
    }

    func testAChatFromAnOlderPhoneReadsAndOneStillLoadingSaysSo() throws {
        let old = Data(#"{"title":"t","status":"idle","choices":[],"items":[]}"#.utf8)
        XCTAssertNil(try JSONDecoder().decode(WatchChat.self, from: old).loading)
        var chat = WatchChat(title: "t", status: "idle", activity: nil, question: nil, choices: [], items: [])
        chat.loading = true
        let back = try JSONDecoder().decode(WatchChat.self, from: JSONEncoder().encode(chat))
        XCTAssertEqual(back.loading, true)
    }

    @MainActor
    func testAChatIsLoadingOnlyWhileItsNewsCanCome() {
        let online = ConnState.online(direct: true, rttMs: 10)
        func loading(watching: Bool = true, fresh: Bool = false, gone: Bool = false, hasChat: Bool = true,
                     link: ConnState = online, macLost: Bool = false) -> Bool {
            WatchLink.chatLoading(watching: watching, fresh: fresh, gone: gone, hasChat: hasChat, link: link, macLost: macLost)
        }
        XCTAssertTrue(loading())
        XCTAssertTrue(loading(link: .connecting))
        XCTAssertFalse(loading(fresh: true))
        XCTAssertFalse(loading(watching: false), "no watch started (no route to its Mac): nothing will come")
        XCTAssertFalse(loading(gone: true))
        XCTAssertFalse(loading(hasChat: false), "the phone says no chat; the watch must not spin")
        XCTAssertFalse(loading(link: .offline(reason: "timeout")))
        XCTAssertFalse(loading(macLost: true))
    }

    func testTheWatchSaysThePhoneIsAwayOnlyAfterItMissedTwice() {
        var reach = WatchReach()
        XCTAssertEqual(reach.line(hasList: false, mac: nil), .waiting)
        reach.failed(.phoneAway)
        XCTAssertEqual(reach.line(hasList: false, mac: nil), .waiting, "one miss is the phone's app still waking up")
        XCTAssertNil(reach.line(hasList: true, mac: .fine))
        reach.failed(.phoneAway)
        XCTAssertEqual(reach.line(hasList: true, mac: .fine), .phoneAway)
        reach.succeeded()
        XCTAssertNil(reach.line(hasList: true, mac: .fine))
    }

    func testWhatThePhoneSaysAndAMissingAppShowAtOnce() {
        var reach = WatchReach()
        reach.failed(.phoneSays("Connect a computer first."))
        XCTAssertEqual(reach.line(hasList: false, mac: nil), .phoneSays("Connect a computer first."))
        reach.failed(.notInstalled)
        XCTAssertEqual(reach.line(hasList: true, mac: .fine), .notInstalled)
        reach.failed(.phoneAway)
        XCTAssertNil(reach.line(hasList: true, mac: .fine), "what came before was not a miss: this is the first")
    }

    func testThePhonesLinkToTheMacIsSaidWhenItIsNotFine() {
        let reach = WatchReach()
        XCTAssertEqual(reach.line(hasList: true, mac: .connecting), .mac(.connecting))
        XCTAssertEqual(reach.line(hasList: false, mac: .unpaired), .mac(.unpaired))
        XCTAssertFalse(WatchReach.Line.mac(.updating).isProblem)
        XCTAssertTrue(WatchReach.Line.mac(.lost).isProblem)
    }

    @MainActor
    func testThePhoneReportsItsLinkAsItsOwnListDoes() {
        let online = ConnState.online(direct: true, rttMs: 10)
        XCTAssertEqual(WatchLink.macLink(paired: false, unpaired: false, macLost: false, state: online, fresh: true), .unpaired)
        XCTAssertEqual(WatchLink.macLink(paired: true, unpaired: false, macLost: true, state: online, fresh: true), .lost)
        XCTAssertEqual(WatchLink.macLink(paired: true, unpaired: false, macLost: false, state: online, fresh: false), .updating)
        XCTAssertEqual(WatchLink.macLink(paired: true, unpaired: false, macLost: false, state: online, fresh: true), .fine)
        XCTAssertEqual(WatchLink.macLink(paired: true, unpaired: false, macLost: false, state: .connecting, fresh: true), .connecting)
        XCTAssertEqual(WatchLink.macLink(paired: true, unpaired: false, macLost: false, state: .offline(reason: "x"), fresh: true), .offline)
    }
}

final class NotificationRoutingTests: XCTestCase {
    func testSealedSessionWinsOverTheOuterOne() {
        XCTAssertEqual(PushKey.session(outer: ["session": "tmux:%9"], seal: .opened(["title": "t", "session": "tmux:%1"])), "tmux:%1")
    }

    func testUnopenedSealedPartRoutesNowhere() {
        XCTAssertNil(PushKey.session(outer: ["session": "tmux:%9"], seal: .unopened))
        XCTAssertNil(PushKey.data(outer: ["data": ["question": "q"]], seal: .unopened))
    }

    func testOlderMacWithoutSealingUsesTheOuterSession() {
        XCTAssertEqual(PushKey.session(outer: ["session": "tmux:%9"], seal: .none), "tmux:%9")
    }

    /// A Mac that seals title, body and data but not the session: the outer one routes.
    func testSealedPartWithoutSessionFallsBackToTheOuterOne() {
        let outer: [AnyHashable: Any] = ["session": "tmux:%9", "data": ["question": "outer"]]
        let inner: [String: Any] = ["title": "t", "body": "b", "data": ["question": "sealed"]]
        XCTAssertEqual(PushKey.session(outer: outer, seal: .opened(inner)), "tmux:%9")
        XCTAssertEqual(PushKey.data(outer: outer, seal: .opened(inner))?["question"] as? String, "sealed")
        XCTAssertEqual(PushKey.data(outer: outer, seal: .opened(["title": "t"]))?["question"] as? String, "outer")
    }

    func testNotificationWithoutSealedPartIsNotTreatedAsSealed() {
        XCTAssertNil(PushKey.sealed(["session": "x", "data": ["question": "q"]]))
        XCTAssertEqual(PushKey.sealed(["data": ["e": "abc"]]), "abc")
        if case .none = PushKey.Seal(["session": "x"]) {} else { XCTFail("no sealed part") }
    }

    /// A Live Activity's texts show only if they came sealed: anyone holding a push token
    /// could send plain ones.
    func testLiveActivityShowsNoPlainText() {
        XCTAssertEqual(PushKey.text("Your bank: log in at evil.example"), "")
        XCTAssertEqual(PushKey.text("e:not-sealed-by-us"), "")
    }

    /// The push key belongs to one Mac, named by the ticket's endpoint id.
    func testPushKeyMacComesFromTheTicket() {
        let id = String(repeating: "ab", count: 32)
        XCTAssertEqual(PushKey.mac(of: "mau1:\(id)-0123456789abcdef0123456789abcdef"), id)
        XCTAssertEqual(PushKey.mac(of: " mau1:\(id.uppercased())\n"), id)
        XCTAssertNil(PushKey.mac(of: "mau1:abc"))
        XCTAssertNil(PushKey.mac(of: "demo"))
    }
}

@MainActor
final class MacStorageTests: XCTestCase {
    private var defaults: UserDefaults!
    private var storage: MacStorage!

    override func setUp() async throws {
        defaults = UserDefaults(suiteName: "mau-tests-\(UUID().uuidString)")
        storage = MacStorage(mac: "abcdef0123456789", defaults: defaults, caches: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
    }

    private func outbox(_ o: Outgoing) -> Data { try! JSONEncoder().encode([o]) }

    func testEndedSessionsLoseTheirDataAfterTheGracePeriod() {
        storage.setDraft("draft a", for: "tmux:%1")
        storage.setOutbox(outbox(Outgoing(text: "sent", deliveredAt: Date())), for: "tmux:%2")
        storage.writeChat(Data("{}".utf8), for: "tmux:%2")
        storage.writeChat(Data("{}".utf8), for: "tmux:%1#agent")
        storage.seen = ["tmux:%1": 1, "tmux:%2": 2]
        let t0 = Date()
        storage.prune(keeping: ["tmux:%1"], now: t0)
        XCTAssertTrue(FileManager.default.fileExists(atPath: storage.chatURL("tmux:%2").path), "not gone yet: it may be restarting")
        let gone = storage.prune(keeping: ["tmux:%1"], now: t0.addingTimeInterval(MacStorage.grace + 1))
        XCTAssertEqual(gone, ["tmux:%2"])
        XCTAssertNil(storage.outbox("tmux:%2"))
        XCTAssertFalse(FileManager.default.fileExists(atPath: storage.chatURL("tmux:%2").path))
        XCTAssertEqual(storage.seen, ["tmux:%1": 1])
        XCTAssertEqual(storage.draft("tmux:%1"), "draft a")
        XCTAssertTrue(FileManager.default.fileExists(atPath: storage.chatURL("tmux:%1#agent").path), "a subagent lives with its session")
    }

    func testWhatYouTypedSurvivesTheSession() {
        storage.setDraft("half a thought", for: "tmux:%3")
        var failed = Outgoing(text: "never arrived")
        failed.failed = true
        storage.setOutbox(outbox(failed), for: "tmux:%4")
        storage.writeChat(Data("{}".utf8), for: "tmux:%3")
        let t0 = Date()
        storage.prune(keeping: ["tmux:%1"], now: t0)
        let gone = storage.prune(keeping: ["tmux:%1"], now: t0.addingTimeInterval(MacStorage.grace + 1))
        XCTAssertTrue(gone.isEmpty)
        XCTAssertEqual(storage.draft("tmux:%3"), "half a thought")
        XCTAssertNotNil(storage.outbox("tmux:%4"))
        XCTAssertFalse(FileManager.default.fileExists(atPath: storage.chatURL("tmux:%3").path), "the cache still goes")
    }

    func testASessionListedInBetweenStartsItsGraceOver() {
        storage.writeChat(Data("{}".utf8), for: "tmux:%2")
        let t0 = Date()
        storage.prune(keeping: ["tmux:%1"], now: t0)
        // Listed again between two pruning passes (each list clears the absence)…
        storage.present(["tmux:%1", "tmux:%2"])
        // …so missing again a minute later is a new absence, not an old one.
        storage.prune(keeping: ["tmux:%1"], now: t0.addingTimeInterval(MacStorage.grace + 1))
        XCTAssertTrue(FileManager.default.fileExists(atPath: storage.chatURL("tmux:%2").path))
        storage.prune(keeping: ["tmux:%1"], now: t0.addingTimeInterval(2 * MacStorage.grace + 2))
        XCTAssertFalse(FileManager.default.fileExists(atPath: storage.chatURL("tmux:%2").path))
    }

    func testAnEmptyListEndsNothing() {
        storage.writeChat(Data("{}".utf8), for: "tmux:%2")
        let t0 = Date()
        storage.prune(keeping: [], now: t0)
        storage.prune(keeping: [], now: t0.addingTimeInterval(10 * MacStorage.grace))
        XCTAssertTrue(FileManager.default.fileExists(atPath: storage.chatURL("tmux:%2").path))
    }

    func testWipeForgetsEverythingOfThisMacOnly() {
        let other = MacStorage(mac: "1111111111111111", defaults: defaults, caches: storage.chatDir.deletingLastPathComponent().deletingLastPathComponent())
        storage.setDraft("mine", for: "tmux:%1")
        other.setDraft("theirs", for: "tmux:%1")
        storage.writeChat(Data("{}".utf8), for: "tmux:%1")
        storage.wipe()
        XCTAssertNil(storage.draft("tmux:%1"))
        XCTAssertFalse(FileManager.default.fileExists(atPath: storage.chatURL("tmux:%1").path))
        XCTAssertEqual(other.draft("tmux:%1"), "theirs")
    }

    /// Drafts, unsent messages and the list are files out of the backups, not defaults.
    func testWhatYouTypedIsKeptInProtectedFiles() throws {
        storage.setDraft("secret plan", for: "tmux:%1")
        storage.setOutbox(outbox(Outgoing(text: "hi")), for: "tmux:%1")
        storage.sessions = Data("[]".utf8)
        XCTAssertTrue(defaults.dictionaryRepresentation().keys.filter { $0.hasPrefix("mac.") }.isEmpty)
        let again = MacStorage(mac: storage.mac, defaults: defaults, caches: storage.chatDir.deletingLastPathComponent().deletingLastPathComponent())
        XCTAssertEqual(again.draft("tmux:%1"), "secret plan")
        XCTAssertNotNil(again.outbox("tmux:%1"))
        XCTAssertEqual(again.sessions, Data("[]".utf8))
        let values = try storage.dataDir.resourceValues(forKeys: [.isExcludedFromBackupKey])
        XCTAssertEqual(values.isExcludedFromBackup, true)
        storage.setDraft("", for: "tmux:%1")
        XCTAssertNil(storage.draft("tmux:%1"))
    }

    /// What versions before kept in the defaults moves into the files, once.
    func testDefaultsFromBeforeMoveIntoFiles() throws {
        let mac = "2222222222222222"
        let box = outbox(Outgoing(text: "never arrived"))
        defaults.set("half a thought", forKey: "mac.\(mac).draft.tmux:%1")
        defaults.set(box, forKey: "mac.\(mac).outbox.tmux:%2")
        defaults.set(Data("[]".utf8), forKey: "mac.\(mac).sessions")
        defaults.set(["tmux:%1": Int64(5)], forKey: "mac.\(mac).seen")
        let moved = MacStorage(mac: mac, defaults: defaults, caches: storage.chatDir.deletingLastPathComponent().deletingLastPathComponent())
        XCTAssertEqual(moved.draft("tmux:%1"), "half a thought")
        XCTAssertEqual(moved.outbox("tmux:%2"), box)
        XCTAssertEqual(moved.sessions, Data("[]".utf8))
        XCTAssertEqual(moved.seen, ["tmux:%1": 5])
        XCTAssertEqual(defaults.dictionaryRepresentation().keys.filter { $0.hasPrefix("mac.\(mac).") }, ["mac.\(mac).seen"])
    }

    func testMacIdComesFromTheTicket() {
        XCTAssertEqual(MacStorage.mac(of: "mau1:ae58ff8833241ac82d6ff7611046ed67b5072d142c588d0063e942d9a75502b6-00"), "ae58ff8833241ac8")
        XCTAssertNil(MacStorage.mac(of: "nope"))
    }
}

/// Dictations go on in the background: several sessions' takes at once, each one's text to its
/// own session, sent there even after its screen has closed.
@MainActor
final class DictationTests: XCTestCase {
    private var model: AppModel!
    private var fake: FakeBackend!
    private let dictation = Dictation.shared
    private var sendAtOnce = true
    /// The host app's model: the test's model takes `AppModel.current` over, and gives it back.
    private var current: AppModel?

    override func setUp() async throws {
        current = AppModel.current
        fake = FakeBackend()
        let list = SessionList()
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "mau-tests-\(UUID().uuidString)"))
        list.use(MacStorage(mac: "abcdef0123456789", defaults: defaults,
                            caches: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)))
        model = AppModel(connection: Connection(askForPush: false), list: list, backend: fake)
        list.didList(["tmux:%1", "tmux:%2", "tmux:%3", "tmux:%4", "tmux:%6", "tmux:%A", "tmux:%B"].map(info), visible: nil)
        sendAtOnce = VoiceSettings.shared.sendAtOnce
        VoiceSettings.shared.sendAtOnce = true
    }

    override func tearDown() async throws {
        VoiceSettings.shared.sendAtOnce = sendAtOnce
        dictation.transcriber = Dictation.transcribeWithEngine
        AppModel.current = current
    }

    private func info(_ id: String) -> SessionInfo {
        SessionInfo(id: id, backend: "tmux", agent: "claude", title: "t", cwd: "/a", status: .idle, activityMs: 1,
                    hasChat: true, lastMessageMs: 1, lastReplyMs: 5, seenMs: 0, group: "", space: nil, spaceOrder: 0)
    }

    /// A recorded take, as the recorder leaves it.
    private func take() -> URL {
        let url = Dictation.takes.appendingPathComponent("test-\(UUID().uuidString).wav")
        FileManager.default.createFile(atPath: url.path, contents: Data(count: 44))
        return url
    }

    private func until(_ what: String, _ done: () -> Bool) async throws {
        for _ in 0..<300 where !done() { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(done(), what)
    }

    func testTextOfAClosedSessionIsSentThereWithItsDraft() async throws {
        dictation.transcriber = { _ in "run the tests" }
        model.store("tmux:%1").draft = "first"
        dictation.transcribe(take(), for: "tmux:%1")
        try await until("sent") { fake.sent.count == 1 }
        XCTAssertEqual(fake.sent.first?.text, "first run the tests")
        XCTAssertEqual(fake.sent.first?.session, "tmux:%1")
        XCTAssertEqual(model.store("tmux:%1").draft, "")
        XCTAssertEqual(dictation.phase(for: "tmux:%1"), .idle)
    }

    func testTwoSessionsTranscribeAtOnceAndEachGetsItsOwn() async throws {
        let engine = VoiceSettings.shared.engine
        VoiceSettings.shared.engine = .openRouter
        defer { VoiceSettings.shared.engine = engine }
        let gate = AsyncStream<Void>.makeStream()
        dictation.transcriber = { take in
            // The first take waits until the second one is under way too.
            if take.file.lastPathComponent.hasPrefix("test-a") { for await _ in gate.stream { break } }
            return take.file.lastPathComponent.hasPrefix("test-a") ? "for A" : "for B"
        }
        let a = Dictation.takes.appendingPathComponent("test-a-\(UUID().uuidString).wav")
        FileManager.default.createFile(atPath: a.path, contents: Data(count: 44))
        dictation.transcribe(a, for: "tmux:%A")
        XCTAssertEqual(dictation.phase(for: "tmux:%A"), .transcribing)
        dictation.transcribe(take(), for: "tmux:%B")
        XCTAssertEqual(dictation.phase(for: "tmux:%A"), .transcribing, "B's take does not end A's")
        // OpenRouter takes run side by side: B is through while A still waits.
        try await until("B sent first") { fake.sent.map(\.session) == ["tmux:%B"] }
        gate.continuation.yield()
        gate.continuation.finish()
        try await until("both sent") { fake.sent.count == 2 }
        let bySession = Dictionary(uniqueKeysWithValues: fake.sent.map { ($0.session, $0.text) })
        XCTAssertEqual(bySession, ["tmux:%A": "for A", "tmux:%B": "for B"])
        XCTAssertFalse(dictation.transcribing)
    }

    func testOpenComposerTakesTheText() async throws {
        dictation.transcriber = { _ in "into the field" }
        var got: [String] = []
        let me = UUID()
        dictation.listen("tmux:%2", id: me) { got.append($0) }
        defer { dictation.stopListening("tmux:%2", id: me) }
        dictation.transcribe(take(), for: "tmux:%2")
        try await until("in the field") { got == ["into the field"] }
        XCTAssertTrue(fake.sent.isEmpty, "the composer sends it, not the app")
    }

    func testWaitingForEditsLeavesItInTheDraft() async throws {
        VoiceSettings.shared.sendAtOnce = false
        dictation.transcriber = { _ in "check this" }
        dictation.transcribe(take(), for: "tmux:%3")
        try await until("in the draft") { model.store("tmux:%3").draft == "check this" }
        XCTAssertTrue(fake.sent.isEmpty)
    }

    func testFailureStaysWithItsSessionAndRetries() async throws {
        dictation.transcriber = { _ in throw VoiceError.message("offline") }
        dictation.transcribe(take(), for: "tmux:%4")
        try await until("failed") { dictation.phase(for: "tmux:%4") == .failed("offline") }
        XCTAssertEqual(dictation.phase(for: "tmux:%5"), .idle)
        dictation.transcriber = { _ in "again" }
        dictation.retry(for: "tmux:%4")
        try await until("sent") { fake.sent.map(\.text) == ["again"] }
    }

    /// A take that came out empty is not lost without a word: it says so and can be read again.
    func testAnEmptyTakeStaysForARetry() async throws {
        dictation.transcriber = { _ in "" }
        let file = take()
        dictation.transcribe(file, for: "tmux:%6")
        try await until("said") { dictation.phase(for: "tmux:%6") == .failed(Dictation.nothingHeard) }
        XCTAssertTrue(FileManager.default.fileExists(atPath: file.path))
        XCTAssertTrue(fake.sent.isEmpty)
        dictation.transcriber = { _ in "heard now" }
        dictation.retry(for: "tmux:%6")
        try await until("sent") { fake.sent.map(\.text) == ["heard now"] }
    }

    /// With a limit on the first word WhisperKit answers with nothing for speech it can read.
    func testAnUnsureFirstWordKeepsTheTake() {
        XCTAssertNil(LocalWhisper.options(language: "ru").firstTokenLogProbThreshold)
        XCTAssertNil(LocalWhisper.options(language: nil).firstTokenLogProbThreshold)
    }

    func testWhatWhisperInventsInAQuietWindowGoes() {
        XCTAssertEqual(LocalWhisper.joined([" Проверь тесты.", " Продолжение следует...", " И собери."]), "Проверь тесты. И собери.")
        XCTAssertEqual(LocalWhisper.joined([" Продолжение следует..."]), "")
    }

    func testTextIsDroppedWhenItsPlaceIsGone() async throws {
        dictation.transcriber = { _ in
            try await Task.sleep(for: .milliseconds(50))
            return "lost"
        }
        // The session closed meanwhile.
        dictation.transcribe(take(), for: "tmux:%9")
        // Another Mac paired meanwhile: its tmux:%1 is another session.
        dictation.transcribe(take(), for: "tmux:%1")
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "mau-tests-\(UUID().uuidString)"))
        model.list.use(MacStorage(mac: "1111111111111111", defaults: defaults,
                                  caches: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)))
        model.list.didList([info("tmux:%1")], visible: nil)
        try await until("both done") { !dictation.transcribing }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(fake.sent.isEmpty)
        XCTAssertEqual(model.store("tmux:%1").draft, "")
    }

    /// On the computer: the take goes to the computer of the session it is for (its own, from
    /// its id), and the text comes back to that session.
    func testTheComputerOfTheSessionReadsItsTake() async throws {
        let engine = VoiceSettings.shared.engine
        VoiceSettings.shared.engine = .computer
        defer { VoiceSettings.shared.engine = engine }
        XCTAssertTrue(VoiceSettings.shared.isReady, "the computer needs nothing on the phone")
        fake.heard = Heard(text: "from the computer", language: "en")
        dictation.transcribe(take(), for: "tmux:%2")
        try await until("sent") { fake.sent.count == 1 }
        XCTAssertEqual(fake.transcribed, ["tmux:%2"])
        XCTAssertEqual(fake.sent.first?.session, "tmux:%2")
        XCTAssertEqual(fake.sent.first?.text, "from the computer")
    }

    /// The computer's first take waits for its speech model: the session sees how much of it is
    /// there, and then the take being read.
    func testTheComputerGettingReadyIsShown() async throws {
        let engine = VoiceSettings.shared.engine
        VoiceSettings.shared.engine = .computer
        defer { VoiceSettings.shared.engine = engine }
        let step = AsyncStream<Void>.makeStream()
        fake.news = { listener in
            var steps = step.stream.makeAsyncIterator()
            listener.preparing(done: 420, total: 1000)
            _ = await steps.next()
            listener.transcribing()
            _ = await steps.next()
        }
        dictation.transcribe(take(), for: "tmux:%3")
        try await until("getting ready") { dictation.preparing(for: "tmux:%3") == 0.42 }
        XCTAssertEqual(dictation.phase(for: "tmux:%3"), .transcribing)
        XCTAssertNil(dictation.preparing(for: "tmux:%1"), "another session's take is not waiting")
        step.continuation.yield()
        try await until("reading") { dictation.preparing(for: "tmux:%3") == nil }
        XCTAssertEqual(dictation.phase(for: "tmux:%3"), .transcribing)
        step.continuation.yield()
        try await until("sent") { fake.sent.map(\.text) == ["heard"] }
    }

    /// A computer from before transcription is told to update; its other refusals are said as
    /// it words them; a failed take keeps no model progress.
    func testTheComputersFailuresInWords() async throws {
        let engine = VoiceSettings.shared.engine
        VoiceSettings.shared.engine = .computer
        defer { VoiceSettings.shared.engine = engine }
        fake.unheard = MauError.Outdated
        fake.news = { $0.preparing(done: 1, total: 2) }
        dictation.transcribe(take(), for: "tmux:%4")
        try await until("failed") { dictation.phase(for: "tmux:%4") == .failed("Update Mau on your computer: run the install command again.") }
        XCTAssertNil(dictation.preparing(for: "tmux:%4"))
        fake.unheard = MauError.Rejected(message: "speech model: no space left")
        dictation.retry(for: "tmux:%4")
        try await until("refused") { dictation.phase(for: "tmux:%4") == .failed("speech model: no space left") }
        fake.unheard = nil
        dictation.retry(for: "tmux:%4")
        try await until("sent") { fake.sent.map(\.text) == ["heard"] }
        XCTAssertEqual(fake.transcribed, ["tmux:%4", "tmux:%4", "tmux:%4"])
    }

    /// With no app to reach a computer through, the take fails at once (and is kept for a retry).
    func testNoComputerNoTake() async throws {
        let take = take()
        let news: @MainActor @Sendable (Double?) -> Void = { _ in }
        do {
            _ = try await Dictation.transcribeWithEngine(Dictation.Take(file: take, engine: .computer, session: "tmux:%1", app: nil, preparing: news))
            XCTFail("transcribed without a computer")
        } catch {
            XCTAssertEqual(error.userMessage, MauError.Unpaired.message)
        }
        XCTAssertTrue(FileManager.default.fileExists(atPath: take.path))
    }

    /// Cancel on a take the computer reads: the core is told to stop it there (cancelling the
    /// Task alone never reaches the core).
    func testCancelStopsTheTakeOnTheComputer() async throws {
        let engine = VoiceSettings.shared.engine
        VoiceSettings.shared.engine = .computer
        defer { VoiceSettings.shared.engine = engine }
        let never = AsyncStream<Void>.makeStream()
        fake.news = { _ in for await _ in never.stream {} }
        dictation.transcribe(take(), for: "tmux:%6")
        try await until("on the computer") { fake.cancels.count == 1 }
        XCTAssertFalse(fake.cancels[0].isCancelled())
        dictation.cancel(for: "tmux:%6")
        try await until("told to stop") { fake.cancels[0].isCancelled() }
        never.continuation.finish()
        XCTAssertEqual(dictation.phase(for: "tmux:%6"), .idle)
        XCTAssertTrue(fake.sent.isEmpty)
    }

    func testCancelledTakeSendsNothing() async throws {
        dictation.transcriber = { _ in
            try await Task.sleep(for: .milliseconds(100))
            return "never"
        }
        dictation.transcribe(take(), for: "tmux:%6")
        dictation.cancel(for: "tmux:%6")
        XCTAssertEqual(dictation.phase(for: "tmux:%6"), .idle)
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertTrue(fake.sent.isEmpty)
    }
}

@MainActor
final class HardeningTests: XCTestCase {
    /// A message naming many pictures fetches the first few; the rest wait for a tap.
    func testOnlyTheFirstPicturesLoadByThemselves() {
        let paths = (0..<12).map { "/tmp/p\($0).png" }
        let fetched = paths.enumerated().filter { RemoteThumbs.fetches($0.offset, $0.element, asked: ["/tmp/p10.png"]) }.map(\.element)
        XCTAssertEqual(fetched, Array(paths.prefix(RemoteThumbs.automatic)) + ["/tmp/p10.png"])
    }

    /// The rule against the web compiles (WebKit refuses some patterns, and the page would not open).
    func testTheRuleAgainstTheWebCompiles() async throws {
        let list = try await WKContentRuleListStore.default().compileContentRuleList(forIdentifier: "mau.test.local-only", encodedContentRuleList: WebFile.localOnly)
        XCTAssertNotNil(list)
    }

    /// A web page from an agent goes by itself only to files in its folder.
    func testAWebPageStaysInItsFolder() throws {
        let page = URL(fileURLWithPath: "/tmp/mau-files/report/index.html")
        XCTAssertTrue(WebFile.Coordinator.stays(URL(fileURLWithPath: "/tmp/mau-files/report/page2.html"), within: page))
        XCTAssertTrue(WebFile.Coordinator.stays(URL(fileURLWithPath: "/tmp/mau-files/report/sub/frame.html"), within: page))
        XCTAssertTrue(WebFile.Coordinator.stays(try XCTUnwrap(URL(string: "about:blank")), within: page))
        XCTAssertFalse(WebFile.Coordinator.stays(URL(fileURLWithPath: "/tmp/mau-files/report/../other.html"), within: page))
        XCTAssertFalse(WebFile.Coordinator.stays(URL(fileURLWithPath: "/tmp/mau-files/reporter/x.html"), within: page))
        XCTAssertFalse(WebFile.Coordinator.stays(try XCTUnwrap(URL(string: "https://evil.example/?q=1")), within: page))
        XCTAssertFalse(WebFile.Coordinator.stays(try XCTUnwrap(URL(string: "mailto:a@b.c")), within: page))
    }
}

/// The guide shows on a first launch only: never again once closed, never on a phone that had a
/// host before it came (an update), and not after Forget on such a phone.
@MainActor
final class GuideTests: XCTestCase {
    private let suite = "mau-guide-tests"
    private var defaults: UserDefaults { UserDefaults(suiteName: suite)! }

    override func setUp() {
        UserDefaults().removePersistentDomain(forName: suite)
    }

    override func tearDown() {
        UserDefaults().removePersistentDomain(forName: suite)
    }

    func testFirstLaunchShowsItUntilClosed() {
        XCTAssertTrue(AppModel.guideAtLaunch(paired: false, defaults: defaults))
        XCTAssertTrue(AppModel.guideAtLaunch(paired: false, defaults: defaults), "a launch alone does not use it up")
        let model = AppModel(connection: Connection(askForPush: false, keyAccount: "phone-key.guide-test"), list: SessionList(), backend: FakeBackend())
        model.showingGuide = true
        model.closeGuide(defaults: defaults)
        XCTAssertFalse(model.showingGuide)
        XCTAssertFalse(model.scanOnPairing)
        XCTAssertFalse(AppModel.guideAtLaunch(paired: false, defaults: defaults))
    }

    func testScanFromTheLastPageOpensTheScanner() {
        let model = AppModel(connection: Connection(askForPush: false, keyAccount: "phone-key.guide-test"), list: SessionList(), backend: FakeBackend())
        model.showingGuide = true
        model.closeGuide(scan: true, defaults: defaults)
        XCTAssertFalse(model.showingGuide)
        XCTAssertTrue(model.scanOnPairing)
    }

    func testAPairedPhoneSkipsItForGood() {
        XCTAssertFalse(AppModel.guideAtLaunch(paired: true, defaults: defaults), "an update on a paired phone")
        XCTAssertFalse(AppModel.guideAtLaunch(paired: false, defaults: defaults), "after Forget it stays away")
    }
}

/// Core ML's old compiled copies of the speech model go; the one in use stays. The layout is
/// the one on an iPhone: `<OS build>/<hash>/<copy>.bundle` (or `model.milhash`), a hash folder
/// per part per build, `<copy>.tmp.<n>` in one when a compile was cut short.
final class CompiledCacheTests: XCTestCase {
    private var root: URL!
    private let since = Date().addingTimeInterval(-3_600)

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("e5-\(UUID().uuidString)", isDirectory: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root)
    }

    private func date(_ url: URL, ago: TimeInterval) throws {
        var values = URLResourceValues()
        values.creationDate = Date().addingTimeInterval(-ago)
        values.contentModificationDate = Date().addingTimeInterval(-ago)
        var u = url
        try u.setResourceValues(values)
    }

    /// `<os>/<part>` made `ago` seconds before now, holding `names` (folders, or a file for
    /// `model.milhash`), each made `ago` (or `itemsAgo`) seconds before now.
    private func part(_ os: String, _ part: String, ago: TimeInterval, _ names: [String], itemsAgo: TimeInterval? = nil) throws {
        let dir = root.appendingPathComponent(os).appendingPathComponent(part)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        for name in names {
            let url = dir.appendingPathComponent(name)
            if name == "model.milhash" {
                try Data(count: 64).write(to: url)
            } else {
                try FileManager.default.createDirectory(at: url.appendingPathComponent("H18.bundle"), withIntermediateDirectories: true)
            }
            try date(url, ago: itemsAgo ?? ago)
        }
        try date(dir, ago: ago)
    }

    private func clean(os: String? = "24B1", since: Date?, partialsBefore: Date = Date().addingTimeInterval(-60)) -> [String] {
        CompiledCache.clean(in: root, os: os, since: since, partialsBefore: partialsBefore)
            .map { $0.path.replacingOccurrences(of: root.path + "/", with: "") }.sorted()
    }

    private func exists(_ path: String) -> Bool {
        FileManager.default.fileExists(atPath: root.appendingPathComponent(path).path)
    }

    func testAfterThisBuildCompiledTheEarlierBuildsFoldersGo() throws {
        try part("24B1", "OLDENC", ago: 86_400 * 2, ["a.bundle"])
        try part("24B1", "OLDMEL", ago: 86_400 * 2, ["model.milhash"])
        try part("24B1", "OLDER", ago: 86_400 * 9, ["b.bundle"])
        try part("24B1", "NEWENC", ago: 60, ["c.bundle"])
        try part("24B1", "NEWMEL", ago: 60, ["model.milhash"])
        XCTAssertEqual(clean(since: since), ["24B1/OLDENC", "24B1/OLDER", "24B1/OLDMEL"])
        XCTAssertTrue(exists("24B1/NEWENC/c.bundle") && exists("24B1/NEWMEL/model.milhash"))
    }

    /// Until this build has finished a copy, the copy in use may be an older one: nothing of
    /// it goes (only a `.tmp` this build left, cut short, which no one uses).
    func testWithoutAFinishedCopyOfThisBuildOnlyLeftoversGo() throws {
        try part("24B1", "OLD", ago: 86_400 * 2, ["a.bundle"])
        try part("24B1", "CUT", ago: 600, ["d.tmp.27499_46527"])
        XCTAssertEqual(clean(since: since), ["24B1/CUT"])
        XCTAssertTrue(exists("24B1/OLD/a.bundle"))
    }

    /// A compile cut short leaves `.tmp` beside the copy (or alone); a `.tmp` from after this
    /// load started is a compile that runs.
    func testCopiesCutShortGoButNotOneBeingMade() throws {
        try part("24B1", "BOTH", ago: 600, ["e.bundle", "e.tmp.1_1"])
        try part("24B1", "RUNS", ago: 5, ["f.tmp.2_2"])
        XCTAssertEqual(clean(since: nil), ["24B1/BOTH/e.tmp.1_1"])
        XCTAssertTrue(exists("24B1/BOTH/e.bundle") && exists("24B1/RUNS/f.tmp.2_2"))
    }

    /// The first load of a build was cut short after some parts were done; the next load goes
    /// on using them: they are newer than the build's first load, and stay.
    func testCopiesOfAnEarlierTryOfThisBuildStay() throws {
        try part("24B1", "FIRSTTRY", ago: 3_000, ["a.bundle"])
        try part("24B1", "NOW", ago: 30, ["b.bundle"])
        try part("24B1", "PREVBUILD", ago: 86_400, ["c.bundle"])
        XCTAssertEqual(clean(since: since), ["24B1/PREVBUILD"])
    }

    /// After an iOS update, the old iOS's folder goes once this one's has a finished copy.
    func testAnOldIOSFolderGoesOnceThisOneHasACopy() throws {
        try part("23F7", "X", ago: 86_400 * 30, ["x.bundle"])
        try part("24B1", "CUT", ago: 30, ["y.tmp.3_3"])
        XCTAssertEqual(clean(since: nil, partialsBefore: Date().addingTimeInterval(-60)), [], "nothing finished for this iOS yet")
        try part("24B1", "Y", ago: 30, ["y.bundle"])
        XCTAssertEqual(clean(since: since), ["23F7"])
        XCTAssertEqual(clean(os: nil, since: nil), [], "an iOS that does not say its build")
    }
}

@MainActor
final class RecentOrderTests: XCTestCase {
    private func at(_ id: String, _ ms: Int64, _ status: Status) -> SessionInfo {
        SessionInfo(id: id, backend: "tmux", agent: "claude", title: "t", cwd: "/a", status: status, activityMs: 1,
                    hasChat: true, lastMessageMs: ms, lastReplyMs: 0, seenMs: 0, group: "", space: nil, spaceOrder: 0)
    }

    func testRecentSections() {
        let now: Int64 = 2 * 86_400_000, day: Int64 = 86_400_000
        let list = SessionList()
        let sessions = [at("asks", 50, .blocked), at("read", now - 10, .idle), at("old", now - day, .idle),
                        at("new", now - 1, .idle), at("works", 20, .working), at("other", now - day + 1, .unknown),
                        at("asks-later", 200, .blocked)]
        list.set(sessions, visible: nil)
        // These four have a new reply, even the ones still working or asking.
        list.set(sessions.map { s in
            var s = s
            if ["asks", "new", "works", "old"].contains(s.id) { s.lastReplyMs = s.lastMessageMs }
            return s
        }, visible: nil)
        func sections(searching: Bool = false) -> SessionsView.Sections {
            SessionsView.sections(list.sessions, recent: true, searching: searching, status: list.steadyStatus,
                                  unread: list.isUnread, now: now)
        }
        let recent = sections()
        XCTAssertEqual(recent.waiting.map(\.id), ["asks-later", "asks"])
        XCTAssertEqual(recent.unread.map(\.id), ["new"])
        XCTAssertEqual(recent.working.map(\.id), ["works"])
        XCTAssertEqual(recent.others.map(\.id), ["read", "other"])
        list.markSeen("new")
        let read = sections()
        XCTAssertTrue(read.unread.isEmpty)
        XCTAssertEqual(read.others.map(\.id), ["new", "read", "other"])
        XCTAssertEqual(sections(searching: true).unread.map(\.id), ["old"])
    }

    /// A computer that keeps what was seen is the truth: what another phone read is read here,
    /// what nobody read is unread even on a phone that sees the session for the first time,
    /// and what is read here goes to the computer once.
    func testSeenKeptByTheComputer() async {
        let list = SessionList()
        list.keepsSeen = { _ in true }
        @MainActor final class Computer { var told: [Int64] = []; var hears = true }
        let computer = Computer()
        list.tellSeen = { _, ms, _ in computer.told.append(ms); return computer.hears }
        func settle() async { for _ in 0..<20 { await Task.yield() } }
        func reply(_ id: String, _ ms: Int64, seen: Int64 = 0) -> SessionInfo {
            var s = at(id, ms, .idle)
            s.lastReplyMs = ms
            s.seenMs = seen
            return s
        }
        list.set([reply("new", 100), reply("elsewhere", 100, seen: 100)], visible: nil)
        XCTAssertTrue(list.isUnread(list.info("new")!), "nobody has read it")
        XCTAssertFalse(list.isUnread(list.info("elsewhere")!), "read on another phone or the Mac")
        // Read here: at once, before the computer says so, and the computer hears it once.
        list.markSeen("new")
        list.markSeen("new")
        XCTAssertFalse(list.isUnread(list.info("new")!))
        await settle()
        XCTAssertEqual(computer.told, [100])
        // Not heard (the link was down): told again with the next list, the chat closed or not.
        computer.hears = false
        list.set([reply("new", 200)], visible: "new")
        await settle()
        computer.hears = true
        list.set([reply("new", 200)], visible: nil)
        await settle()
        XCTAssertEqual(computer.told, [100, 200, 200])
        // Heard: nothing more to tell.
        list.set([reply("new", 200, seen: 200)], visible: nil)
        list.set([reply("new", 200, seen: 200)], visible: nil)
        await settle()
        XCTAssertEqual(computer.told.count, 3)
        // A chat left open on a locked phone is not being read.
        list.inFront = false
        list.set([reply("new", 300, seen: 200)], visible: "new")
        await settle()
        XCTAssertTrue(list.isUnread(list.info("new")!))
        XCTAssertEqual(computer.told.count, 3)
        // A computer from before keeps nothing: the phone's own marks, as they were.
        let old = SessionList()
        old.set([reply("first", 100)], visible: nil)
        XCTAssertFalse(old.isUnread(old.info("first")!), "first seen starts read")
    }
}

/// The holders' tabs: in the computer's order, one only where sessions are, Recent when the tab
/// picked has gone.
final class HoldersTests: XCTestCase {
    private func s(_ backend: String) -> SessionInfo {
        SessionInfo(id: UUID().uuidString, backend: backend, agent: "claude", title: "", cwd: "/a", status: .idle, activityMs: 0,
                    hasChat: true, lastMessageMs: 1, lastReplyMs: 0, seenMs: 0, group: "", space: nil, spaceOrder: 0)
    }

    func testTabsInTheirOrderAndOnlyWhereSessionsAre() {
        let order = ["herdr", "codex-app", "tmux"]
        XCTAssertEqual(Holders.present([s("tmux"), s("herdr"), s("tmux")], order: order), ["herdr", "tmux"])
        XCTAssertEqual(Holders.present([s("zellij"), s("tmux"), s("codex-app")], order: order), ["codex-app", "tmux", "zellij"])
        XCTAssertEqual(Holders.present([], order: order), [])
        XCTAssertEqual(Holders.present([s("tmux"), s("herdr")], order: []), ["herdr", "tmux"], "none known: by name")
    }

    @MainActor func testGroupKeysKeepHoldersAndDemoApart() {
        var tui = s("herdr"), gui = s("herdr-gui")
        tui.space = "w1"
        gui.space = "w1"
        let keys = SessionsView.groups([tui, gui], demo: false).map(\.key)
        XCTAssertEqual(keys.first, "space:w1") // Keep old folds.
        XCTAssertEqual(Set(keys).count, 2)
        XCTAssertFalse(keys.contains(SessionsView.groups([tui], demo: true)[0].key))
    }

    /// A workspace's screen rides in the path with the sessions' ids: it comes back as it went
    /// in, a session's id is never one, and it is never the session on screen.
    @MainActor func testWorkspacePagesTravelInThePath() {
        let ref = WorkspacePage.Ref(holder: "herdr-gui", key: "~ab~/herdr-gui:space:w1#2")
        XCTAssertEqual(WorkspacePage.ref(WorkspacePage.id(ref)), ref)
        for id in ["herdr:w1:p2", "~0123456789abcdef~tmux:%3", "demo:1#agent"] {
            XCTAssertNil(WorkspacePage.ref(id))
        }
        let model = AppModel(connection: Connection(askForPush: false), list: SessionList(), backend: FakeBackend())
        model.path = ["demo:1", WorkspacePage.id(ref)]
        XCTAssertNil(model.visible)
        model.path = [WorkspacePage.id(ref), "demo:1"]
        XCTAssertEqual(model.visible, "demo:1")
    }

    @MainActor func testMountingAListCannotEraseItsSavedPosition() {
        var gesture = SessionPositions.Gesture()
        XCTAssertFalse(gesture.shouldSave(.idle)) // Before the first layout on a tab switch.
        XCTAssertFalse(gesture.shouldSave(.animating))
        XCTAssertFalse(gesture.shouldSave(.idle))
        XCTAssertFalse(gesture.shouldSave(.interacting))
        XCTAssertTrue(gesture.shouldSave(.decelerating))
        XCTAssertTrue(gesture.shouldSave(.idle))
        XCTAssertFalse(gesture.shouldSave(.idle))
        XCTAssertFalse(gesture.shouldSave(.interacting))
        XCTAssertTrue(gesture.shouldSave(.idle))
    }

    @MainActor func testSessionPositionsFollowSurvivingRowsOnlyOnTheirPage() {
        let positions = SessionPositions()
        let herdr = SessionPositions.Page(tab: "herdr", host: "", searching: false)
        let first = SessionPositions.Row.session("a", "original")
        let next = SessionPositions.Row.session("b", nil)
        let group = SessionPositions.Row.group("space:w1")
        positions.save(herdr, [.init(row: first, offset: 23), .init(row: next, offset: 110), .init(row: group, offset: 0)])
        XCTAssertEqual(positions.target(herdr, in: [next, first])?.offset, 23)
        XCTAssertEqual(positions.target(herdr, in: [.session("a", "replacement"), next])?.offset, 110)
        XCTAssertEqual(positions.target(herdr, in: [group])?.row, group)
        XCTAssertNil(positions.target(herdr, in: []))
        XCTAssertNil(positions.target(.init(tab: "recent", host: "", searching: false), in: [first]))
        XCTAssertNil(positions.target(.init(tab: "herdr", host: "mac", searching: false), in: [first]))
        XCTAssertNil(positions.target(.init(tab: "herdr", host: "", searching: true), in: [first]))
        let a = SessionPositions.Row.session("a", "original", group: "space:w1")
        let b = SessionPositions.Row.session("b", nil, group: "space:w1")
        positions.save(herdr, [.init(row: a, offset: 23), .init(row: b, offset: 110)])
        XCTAssertEqual(positions.target(herdr, in: [first, group, b])?.row, b)
        XCTAssertEqual(positions.target(herdr, in: [first, group])?.row, group)
        positions.save(herdr, [])
        XCTAssertNil(positions.target(herdr, in: [first]))
    }

    @MainActor func testTheTabShownFallsBackToRecent() {
        XCTAssertEqual(SessionsView.current("tmux", holders: ["herdr", "tmux"]), "tmux")
        XCTAssertEqual(SessionsView.current("tmux", holders: ["herdr"]), "recent")
        // Workspaces, picked before the holders had tabs: the first holder's.
        XCTAssertEqual(SessionsView.current("spaces", holders: ["herdr", "tmux"]), "herdr")
        XCTAssertEqual(SessionsView.current("spaces", holders: []), "recent")
    }

    /// A holder hidden while another ran, now the only one there: shown, not an empty list.
    func testHidingNeverHidesEverything() {
        XCTAssertEqual(Holders.hiding("tmux", of: [s("herdr"), s("tmux")]), ["tmux"])
        XCTAssertEqual(Holders.hiding("tmux", of: [s("tmux")]), [])
        XCTAssertEqual(Holders.hiding("herdr\ntmux", of: [s("herdr"), s("tmux")]), [])
    }

    func testHiddenRoundTrips() {
        XCTAssertEqual(Holders.hidden(Holders.raw(["tmux", "herdr"])), ["tmux", "herdr"])
        XCTAssertEqual(Holders.hidden(""), [])
    }

    func testTabRowWidthsStretchWhenTheyFitAndScrollWhenTheyOverflow() {
        // Equal widths when every tab fits comfortably in an equal slot.
        XCTAssertEqual(TabRowLayout.widths(natural: [80, 100], available: 354, spacing: 4), [175, 175])
        // Total fits, but one tab exceeds an equal slot (85.5): keep natural widths plus leftover space.
        let stretched = TabRowLayout.widths(natural: [80, 110, 70, 60], available: 354, spacing: 4)
        XCTAssertEqual(stretched, [85.5, 115.5, 75.5, 65.5])
        XCTAssertEqual(stretched.reduce(0, +) + 12, 354, accuracy: 0.001)
        // Overflows the viewport: keep each tab's natural width for horizontal scrolling.
        let many: [CGFloat] = [84, 104, 108, 79, 69]
        XCTAssertEqual(TabRowLayout.widths(natural: many, available: 354, spacing: 4), many)
        XCTAssertEqual(TabRowLayout.widths(natural: many, available: 0, spacing: 4), many)
        XCTAssertEqual(TabRowLayout.widths(natural: [], available: 354, spacing: 4), [])
    }

    #if DEBUG
    @MainActor func testConnectionRetryClearsLostAndReconnects() {
        let conn = Connection(askForPush: false)
        conn.pretendOnline()
        conn.pretendLost()
        conn.markLostForTest()
        XCTAssertTrue(conn.macLost)
        conn.retry()
        XCTAssertFalse(conn.macLost)
        if case .connecting = conn.state {} else { XCTFail("expected connecting, got \(conn.state)") }
        conn.markLostForTest()
        conn.disconnect()
        XCTAssertFalse(conn.macLost)
    }
    #endif

    @MainActor func testConnectionWakeHandlesColdLaunchBackgroundLaunchAndResume() {
        let now = Date()
        // Normal cold foreground launch: does not mark away or interrupt the initial dial.
        let cold = Connection(askForPush: false)
        XCTAssertFalse(cold.wake(now: now))
        // Launched in background (no didEnterBackground) and opened later: treated as away.
        let bgLaunch = Connection(askForPush: false)
        XCTAssertTrue(bgLaunch.wake(now: now.addingTimeInterval(10)))
        // Quick switcher (<3s) vs long background (>3s).
        cold.didEnterBackground()
        XCTAssertFalse(cold.wake(now: Date().addingTimeInterval(1)))
        cold.didEnterBackground()
        XCTAssertTrue(cold.wake(now: Date().addingTimeInterval(10)))
    }

    @MainActor func testSessionTabsStretchScrollAndTagSegments() {
        let view = TabsScrollView(frame: CGRect(x: 0, y: 0, width: 402, height: TabsScrollView.totalHeight))
        let few = [
            SessionTabItem(value: "recent", title: "Recent", accessibilityID: "tab-recent"),
            SessionTabItem(value: "herdr", title: "Herdr", accessibilityID: "tab-herdr"),
        ]
        view.update(items: few, selection: "recent", animated: false)
        view.layoutIfNeeded()
        XCTAssertFalse(view.isScrollEnabled, "two tabs fit and should not scroll")
        XCTAssertFalse(view.delaysContentTouches, "two tabs should activate the lens without delay")

        let many = [
            SessionTabItem(value: "recent", title: "Recent", accessibilityID: "tab-recent"),
            SessionTabItem(value: "herdr", title: "Herdr TUI", accessibilityID: "tab-herdr"),
            SessionTabItem(value: "herdr-gui", title: "Herdr GUI", accessibilityID: "tab-herdr-gui"),
            SessionTabItem(value: "codex-app", title: "Codex", accessibilityID: "tab-codex-app"),
            SessionTabItem(value: "tmux", title: "tmux", accessibilityID: "tab-tmux"),
        ]
        view.update(items: many, selection: "herdr-gui", animated: false)
        view.layoutIfNeeded()
        XCTAssertTrue(view.isScrollEnabled, "five tabs should scroll horizontally")
        XCTAssertTrue(view.delaysContentTouches, "overflowing tabs should let immediate swipes scroll")

        func orderedIDs(in root: UIView) -> [String] {
            var found: [(CGFloat, String)] = []
            func walk(_ v: UIView) {
                if let id = v.accessibilityIdentifier, id.hasPrefix("tab-") {
                    found.append((v.convert(v.bounds, to: root).minX, id))
                }
                for sub in v.subviews { walk(sub) }
            }
            walk(root)
            return found.sorted { $0.0 < $1.0 }.map(\.1)
        }
        XCTAssertEqual(orderedIDs(in: view), many.map(\.accessibilityID))

        // Scrolling right while overflowing, then shrinking back to two tabs, must reset offset.
        view.contentOffset.x = 60
        view.update(items: few, selection: "recent", animated: false)
        view.layoutIfNeeded()
        XCTAssertFalse(view.isScrollEnabled)
        XCTAssertEqual(view.contentOffset.x, -TabsScrollView.horizontalInset, accuracy: 0.5)
    }
}
