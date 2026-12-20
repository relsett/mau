import XCTest
@testable import Mau

/// The phone as the watch sees it: answers each ask with `answer`, and records what it was
/// asked.
@MainActor
final class FakePhone: WatchPhone {
    var up = true
    var answer: (WatchMessage) async throws -> WatchMessage? = { _ in nil }
    private(set) var asked: [WatchMessage] = []
    /// An ask held until `release()`.
    private var held: CheckedContinuation<Void, Never>?
    var holding: Bool { held != nil }

    func activated() async -> Bool { up }

    func ask(_ m: WatchMessage, within limit: Duration) async throws -> WatchMessage? {
        asked.append(m)
        return try await answer(m)
    }

    /// For `answer`: waits until released.
    func hold() async {
        await withCheckedContinuation { held = $0 }
    }

    func release() {
        held?.resume()
        held = nil
    }
}

private func listReply(at: Double, link: MacLink = .fine, titles: [String] = ["a"]) -> WatchMessage {
    let sessions = titles.map { WatchSessions.Session(id: $0, title: $0, group: "", status: "idle", unread: false, lastMs: 0) }
    let list = WatchSessions(sessions: sessions, usage: [], link: link.rawValue, at: at)
    return WatchMessage(op: .sessions, id: "list", payload: try? JSONEncoder().encode(list))
}

private func chatReply(_ id: String, status: String = "idle", question: String? = nil, loading: Bool? = nil) -> WatchMessage {
    var chat = WatchChat(title: "t", status: status, activity: nil, question: question,
                         choices: question == nil ? [] : [.init(key: "1", label: "Yes"), .init(key: "2", label: "No")],
                         items: [.init(id: 0, role: "assistant", text: "hi")])
    chat.loading = loading
    return WatchMessage(op: .chat, id: id, payload: try? JSONEncoder().encode(chat))
}

@MainActor
final class WatchBrowserTests: XCTestCase {
    private var phone: FakePhone!
    private var felt: [Bool] = []
    private var browser: WatchBrowser!

    override func setUp() async throws {
        phone = FakePhone()
        felt = []
        browser = WatchBrowser(phone: phone, feel: { [unowned self] in felt.append($0) }, pause: .milliseconds(1))
    }

    func testTheListThePhoneLeftShowsAtOnceWithItsTime() {
        XCTAssertEqual(browser.line, .waiting, "nothing yet: a spinner")
        browser.received(context: listReply(at: 1_000).dictionary)
        XCTAssertEqual(browser.sessions?.sessions.map(\.id), ["a"])
        XCTAssertEqual(browser.updated, Date(timeIntervalSince1970: 1_000))
        XCTAssertNil(browser.line)
        XCTAssertTrue(phone.asked.isEmpty, "shown without asking the phone")
    }

    func testAnOlderListDoesNotReplaceANewerOne() async {
        browser.received(context: listReply(at: 20, titles: ["new"]).dictionary)
        phone.answer = { _ in listReply(at: 10, titles: ["old"]) }
        await browser.loadSessions()
        XCTAssertEqual(browser.sessions?.sessions.map(\.id), ["new"])
    }

    func testThePhoneIsAwayOnlyAfterTwoMissesAndBackOnAnAnswer() async {
        phone.answer = { _ in throw PhoneTimedOut() }
        await browser.loadSessions()
        XCTAssertEqual(browser.line, .waiting, "one miss is the phone's app still waking up")
        await browser.loadSessions()
        XCTAssertEqual(browser.line, .phoneAway)
        phone.answer = { _ in listReply(at: 1) }
        await browser.loadSessions()
        XCTAssertNil(browser.line)
    }

    func testWatchConnectivityNotUpCountsAsAMissWithoutAsking() async {
        phone.up = false
        await browser.loadSessions()
        await browser.loadSessions()
        XCTAssertEqual(browser.line, .phoneAway)
        XCTAssertTrue(phone.asked.isEmpty)
    }

    func testWhatThePhoneSaysAndAMissingAppShowAtOnce() async {
        phone.answer = { m in WatchMessage(op: .failed, id: m.id, text: "Pair with your Mac first.") }
        await browser.loadSessions()
        XCTAssertEqual(browser.line, .phoneSays("Pair with your Mac first."))
        phone.answer = { _ in throw PhoneAppMissing() }
        await browser.loadSessions()
        XCTAssertEqual(browser.line, .notInstalled)
    }

    func testTheMacsLinkShowsOnTheListButNotOnAChat() async {
        phone.answer = { m in m.op == .sessions ? listReply(at: 1, link: .lost) : chatReply(m.id) }
        await browser.loadSessions()
        await browser.loadChat("a")
        XCTAssertEqual(browser.line, .mac(.lost))
        XCTAssertNil(browser.phoneLine, "the chat answered: the list's word on the Mac says nothing about it")
    }

    func testAnAskTheScreenSupersededIsNotAMiss() async {
        phone.answer = { [phone] _ in
            await phone!.hold()
            throw PhoneTimedOut()
        }
        let first = Task { await browser.loadSessions() }
        while !phone.holding { await Task.yield() }
        first.cancel()
        phone.release()
        await first.value
        phone.answer = { _ in throw PhoneTimedOut() }
        await browser.loadSessions()
        XCTAssertEqual(browser.line, .waiting, "the superseded ask did not count: this is the first miss")
    }

    func testAnAnswerLocksTheChoicesUntilTheQuestionIsGone() async {
        phone.answer = { m in chatReply(m.id, status: "blocked", question: "Proceed?") }
        await browser.loadChat("s")
        var chatLooks = 0
        phone.answer = { m in
            if m.op == .answer {
                XCTAssertEqual(m.text, "1")
                XCTAssertEqual(m.question, "Proceed?")
                return WatchMessage(op: .done, id: m.id)
            }
            chatLooks += 1
            // The Mac's news reaches the phone a moment after the answer.
            return chatLooks < 3 ? chatReply(m.id, status: "blocked", question: "Proceed?") : chatReply(m.id, status: "working")
        }
        let task = browser.answer("1", in: "s")
        XCTAssertEqual(browser.choosing?.key, "1")
        XCTAssertNil(browser.answer("2", in: "s"), "a second tap while one is on its way is not sent")
        await task?.value
        XCTAssertNil(browser.choosing)
        XCTAssertEqual(chatLooks, 3)
        XCTAssertEqual(browser.chats["s"]?.status, "working")
        XCTAssertEqual(felt, [true])
        XCTAssertEqual(phone.asked.filter { $0.op == .answer }.count, 1)
    }

    func testAnAnswerWithNoWordBackThatLandedIsNotAFailure() async {
        phone.answer = { m in chatReply(m.id, status: "blocked", question: "Proceed?") }
        await browser.loadChat("s")
        phone.answer = { m in
            if m.op == .answer { throw PhoneTimedOut() }
            return chatReply(m.id, status: "working")
        }
        await browser.answer("1", in: "s")?.value
        XCTAssertNil(browser.answerFailed["s"])
        XCTAssertEqual(felt, [true])
    }

    func testAFailedAnswerShowsUnderItsQuestionOnly() async {
        phone.answer = { m in chatReply(m.id, status: "blocked", question: "Proceed?") }
        await browser.loadChat("s")
        phone.answer = { m in
            m.op == .answer ? WatchMessage(op: .failed, id: m.id, text: "The Mac did not take it.") : chatReply(m.id, status: "blocked", question: "Proceed?")
        }
        await browser.answer("1", in: "s")?.value
        XCTAssertEqual(browser.answerFailed["s"]?.text, "The Mac did not take it.")
        XCTAssertEqual(felt, [false])
        XCTAssertNil(browser.choosing, "unlocked: it can be tried again")
        phone.answer = { m in chatReply(m.id, status: "blocked", question: "Delete it?") }
        await browser.loadChat("s")
        XCTAssertNil(browser.answerFailed["s"], "a new question: the old failure is not about it")
    }

    func testAPokeIsCounted() {
        browser.poke()
        browser.poke()
        XCTAssertEqual(browser.pokes, 2)
    }
}

/// The phone's side: what it answers the watch, with a Mac that is not there.
@MainActor
final class WatchEngineTests: XCTestCase {
    /// A watch's take goes to the computer whenever it is chosen, in the background too and
    /// with an OpenRouter key; otherwise as before.
    func testTheComputerReadsTheWatchsTakes() {
        for background in [false, true] {
            for key in [false, true] {
                XCTAssertEqual(WatchLink.engine(.computer, background: background, key: key, downloaded: false), .computer)
                XCTAssertEqual(WatchLink.engine(.computer, background: background, key: key, downloaded: true), .computer)
            }
        }
        XCTAssertEqual(WatchLink.engine(.local, background: false, key: true, downloaded: true), .local)
        XCTAssertEqual(WatchLink.engine(.local, background: true, key: true, downloaded: true), .openRouter)
        XCTAssertEqual(WatchLink.engine(.local, background: false, key: false, downloaded: false), .openRouter)
        XCTAssertEqual(WatchLink.engine(.openRouter, background: false, key: true, downloaded: true), .openRouter)
    }
}

@MainActor
final class WatchLinkTests: XCTestCase {
    /// The host app's model: a test's model takes `AppModel.current` over, and gives it back.
    private var current: AppModel?

    override func setUp() async throws {
        current = AppModel.current
    }

    override func tearDown() async throws {
        AppModel.current = current
    }

    private func info(_ id: String, _ status: Status, last: Int64) -> SessionInfo {
        SessionInfo(id: id, backend: "tmux", agent: "claude", title: id, cwd: "/a", status: status, activityMs: last,
                    hasChat: true, lastMessageMs: last, lastReplyMs: 0, seenMs: 0, group: "", space: nil, spaceOrder: 0)
    }

    private func model() -> AppModel {
        AppModel(connection: Connection(askForPush: false), list: SessionList(), backend: FakeBackend())
    }

    func testTheListPutsTheSessionsThatNeedYouFirstAndSaysThePhoneIsNotPaired() async throws {
        let model = model()
        model.list.didList([info("idle-new", .idle, last: 30), info("working", .working, last: 10), info("blocked", .blocked, last: 5)], visible: nil)
        let answered = await WatchLink.shared.respond(WatchMessage(op: .sessions, id: "list"))
        let reply = try XCTUnwrap(WatchMessage(answered))
        let list = try XCTUnwrap(reply.decode(WatchSessions.self))
        XCTAssertEqual(list.sessions.map(\.id), ["blocked", "working", "idle-new"])
        XCTAssertEqual(list.macLink, .unpaired, "no ticket: the watch says to pair, not 'no sessions'")
        XCTAssertNotNil(list.at)
        withExtendedLifetime(model) {}
    }

    func testAChatCarriesLongMessagesWholeAndOnlyTheNewestFit() async throws {
        let model = model()
        model.list.didList([info("s", .idle, last: 1)], visible: nil)
        let long = String(repeating: "word ", count: 2_000) + "the end."
        let items = (0..<12).map { ChatItem(idx: UInt64($0), role: .assistant, text: long, detail: nil, atMs: 0, tool: nil, clipped: false) }
        model.store("s").apply([.chat(items, false, "k", 1)])
        let answered = await WatchLink.shared.respond(WatchMessage(op: .chat, id: "s"))
        let chat = try XCTUnwrap(WatchMessage(answered)?.decode(WatchChat.self))
        XCTAssertTrue(chat.items.allSatisfy { $0.text == long }, "no message cut short")
        XCTAssertEqual(chat.items.last?.id, 11, "the newest")
        XCTAssertLessThanOrEqual(try XCTUnwrap(WatchMessage(answered)?.payload).count, WatchLink.chatBudget)
        withExtendedLifetime(model) {}
    }

    func testANewestMessageTooLongAloneIsCutOnACharacterAndStillShows() throws {
        let chat = WatchChat(title: "t", status: "idle", activity: nil, question: nil, choices: [], items: [])
        let russian = String(repeating: "текст \"в кавычках\"\n/путь/к/файлу ", count: 3_000)
        let older = WatchChat.Item(id: 1, role: "user", text: "short")
        let newest = WatchChat.Item(id: 2, role: "assistant", text: russian)
        let data = try XCTUnwrap(WatchLink.fit(chat, newestFirst: [newest, older]))
        XCTAssertLessThanOrEqual(data.count, WatchLink.chatBudget, "escaping counted: it fits a WatchConnectivity message")
        let back = try JSONDecoder().decode(WatchChat.self, from: data)
        XCTAssertEqual(back.items.map(\.id), [2], "the newest shows, cut; not an empty chat")
        let text = try XCTUnwrap(back.items.first?.text)
        XCTAssertTrue(text.hasSuffix("…"))
        XCTAssertFalse(text.contains("\u{FFFD}"), "cut on a character, not inside one")
        XCTAssertTrue(russian.hasPrefix(String(text.dropLast())))
    }

    func testAChatThatCannotLoadIsAnsweredAtOnceAndNotAsLoading() async throws {
        let model = model()
        model.list.didList([info("s", .idle, last: 1)], visible: nil)
        model.store("s").apply([.chat([ChatItem(idx: 0, role: .assistant, text: "kept", detail: nil, atMs: 0, tool: nil, clipped: false)], false, "k", 1)])
        model.store("s").fresh = false
        let start = Date()
        let answered = await WatchLink.shared.respond(WatchMessage(op: .chat, id: "s"))
        let reply = try XCTUnwrap(WatchMessage(answered))
        let chat = try XCTUnwrap(reply.decode(WatchChat.self))
        XCTAssertLessThan(Date().timeIntervalSince(start), 1, "no watch on the Mac can start (no route): no waiting for news")
        XCTAssertEqual(chat.loading, false)
        XCTAssertEqual(chat.items.map(\.text), ["kept"])
        withExtendedLifetime(model) {}
    }

    func testPeerMessageIsSentWithSenderPrefix() async throws {
        let model = model()
        model.list.didList([info("s", .idle, last: 1)], visible: nil)
        let peer = ChatItem(idx: 0, role: .user, text: "DONE: ok", detail: nil, atMs: 0, tool: nil, clipped: false, from: "t77")
        model.store("s").apply([.chat([peer], false, "k", 1)])
        let answered = await WatchLink.shared.respond(WatchMessage(op: .chat, id: "s"))
        let chat = try XCTUnwrap(WatchMessage(answered)?.decode(WatchChat.self))
        XCTAssertEqual(chat.items.map(\.role), ["assistant"])
        XCTAssertEqual(chat.items.map(\.text), ["t77: DONE: ok"])
        withExtendedLifetime(model) {}
    }
}

/// A spoken reply on its way to the phone: straight away and as a file at once.
@MainActor
final class TakeDeliveryTests: XCTestCase {
    private var sent: [WatchMessage] = []
    private var backups = 0
    private var calledOff = 0
    private var waited = 0

    private func delivery(reachable: @escaping () -> Bool, file: Bool = true, send: @escaping (WatchMessage) async throws -> Void) -> TakeDelivery {
        TakeDelivery(reachable: reachable, send: { [unowned self] m in
            try await send(m)
            sent.append(m)
        }, backup: { [unowned self] _, _ in
            guard file else { return nil }
            backups += 1
            return { [unowned self] in calledOff += 1 }
        }, retry: .milliseconds(1), patience: .milliseconds(40), limit: .milliseconds(120))
    }

    private func run(_ d: TakeDelivery, _ audio: Data = Data(count: 100_000)) async -> TakeDelivery.Outcome {
        await d.run(audio, id: "t", session: "s", waiting: { [unowned self] in waited += 1 }, wanted: { true })
    }

    func testThroughStraightAwayCallsTheFileOffAndSaysNothingOfWaiting() async {
        let outcome = await run(delivery(reachable: { true }, send: { _ in }))
        XCTAssertEqual(outcome, .direct)
        XCTAssertEqual(backups, 1, "the file goes at once, as a backup")
        XCTAssertEqual(calledOff, 1)
        XCTAssertEqual(waited, 0)
        XCTAssertEqual(sent.map(\.part), [0, 1, 2], "in parts a message holds")
        XCTAssertTrue(sent.allSatisfy { $0.session == "s" && $0.parts == 3 })
    }

    func testAMissedTryIsTriedAgainNotLeftToTheFile() async {
        var tries = 0
        let outcome = await run(delivery(reachable: { true }, send: { m in
            if m.part == 0 { tries += 1 }
            if tries < 3 { throw PhoneTimedOut() }
        }))
        XCTAssertEqual(outcome, .direct, "the phone took it on the third try")
        XCTAssertEqual(calledOff, 1)
        XCTAssertEqual(waited, 0, "a few missed tries are no reason to send you to the phone")
    }

    func testThePhoneBackInReachTakesItStraightAway() async {
        let clock = ContinuousClock()
        let start = clock.now
        let outcome = await run(delivery(reachable: { clock.now - start > .milliseconds(20) }, send: { _ in }))
        XCTAssertEqual(outcome, .direct)
        XCTAssertEqual(calledOff, 1)
    }

    func testAPhoneAwayForLongIsSaidOnceAndLeftToTheFile() async {
        let outcome = await run(delivery(reachable: { false }, send: { _ in throw PhoneTimedOut() }))
        XCTAssertEqual(outcome, .file)
        XCTAssertEqual(waited, 1)
        XCTAssertEqual(calledOff, 0, "the file is all there is: it stays")
        XCTAssertTrue(sent.isEmpty)
    }

    func testOutOfReachIsStillTriedNowAndThen() async {
        var tried = 0
        let outcome = await run(delivery(reachable: { false }, send: { _ in
            tried += 1
            if tried < 2 { throw PhoneTimedOut() }
        }))
        XCTAssertEqual(outcome, .direct, "reachability lags: a message sent anyway got through")
    }

    func testNoFileAndNoPhoneIsLostNotWaiting() async {
        let outcome = await run(delivery(reachable: { false }, file: false, send: { _ in throw PhoneTimedOut() }))
        XCTAssertEqual(outcome, .lost)
        XCTAssertEqual(waited, 0, "nothing waits for the phone: not said to")
    }

    func testADroppedTakeStopsTrying() async {
        let d = delivery(reachable: { false }, send: { _ in })
        let outcome = await d.run(Data(count: 10), id: "t", session: "s", waiting: { [unowned self] in waited += 1 }, wanted: { false })
        XCTAssertEqual(outcome, .dropped)
        XCTAssertEqual(waited, 0)
        XCTAssertEqual(calledOff, 1, "a dropped take's file must not reach the session later")
    }
}
