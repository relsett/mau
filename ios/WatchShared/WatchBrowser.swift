import Foundation
import Observation

/// The sessions and chats on the watch, through the phone: the list the phone left and its
/// answers, a line about how the phone and its Mac stand, and the answers you pick. Knows the
/// phone only as `WatchPhone`, so tests and the demo can stand in for it.
@Observable @MainActor
final class WatchBrowser {
    @ObservationIgnored private let phone: WatchPhone
    /// How a picked answer felt: true, it went through.
    @ObservationIgnored private let feel: @MainActor (Bool) -> Void
    /// Between looks for a question to go, once it is answered.
    @ObservationIgnored private let pause: Duration

    /// A look at the list or a chat; an answer, which may need the phone to wake and reach the
    /// Mac first.
    static let lookLimit: Duration = .seconds(12)
    static let answerLimit: Duration = .seconds(30)

    init(phone: WatchPhone, feel: @escaping @MainActor (Bool) -> Void = { _ in }, pause: Duration = .seconds(1)) {
        self.phone = phone
        self.feel = feel
        self.pause = pause
    }

    /// The last list: from the phone's last answer, or the one the phone left for the watch
    /// (its application context), which is there the moment the app opens.
    private(set) var sessions: WatchSessions?
    /// When `sessions` was made on the phone.
    private(set) var updated: Date?
    private(set) var chats: [String: WatchChat] = [:]
    /// Whether the phone answers, and what it says.
    private(set) var reach = WatchReach()
    /// Bumped when it is worth asking again at once (WatchConnectivity is up, the phone came
    /// back in reach): the screens' polling starts over.
    private(set) var pokes = 0

    /// The one line about the phone and the Mac, if there is something to say.
    var line: WatchReach.Line? { reach.line(hasList: sessions != nil, mac: sessions?.macLink) }
    /// Only whether the phone answers: a chat is asked for on its own, so the list's word on the
    /// Mac and its age say nothing about it.
    var phoneLine: WatchReach.Line? { reach.line(hasList: true, mac: nil) }

    func loadSessions() async {
        guard let reply = await look(WatchMessage(op: .sessions, id: "list")) else { return }
        if let s = reply.decode(WatchSessions.self) { show(s) }
    }

    func loadChat(_ id: String) async {
        guard let reply = await look(WatchMessage(op: .chat, id: id)) else { return }
        guard let c = reply.decode(WatchChat.self) else { return }
        chats[id] = c
        // A failed answer is about its question only.
        if let f = answerFailed[id], f.question != c.question || c.status != "blocked" { answerFailed[id] = nil }
    }

    /// Asks the phone, and keeps `reach` in step with how it went. nil: no answer, or the phone
    /// said it could not (its words are in `reach`).
    private func look(_ m: WatchMessage) async -> WatchMessage? {
        // At launch WatchConnectivity is not up yet: wait for it, rather than call it a miss.
        guard await phone.activated() else {
            reach.failed(.phoneAway)
            return nil
        }
        do {
            let reply = try await phone.ask(m, within: Self.lookLimit)
            // Superseded (the screen asked again at once): the newer ask speaks for the phone.
            if Task.isCancelled { return nil }
            if reply?.op == .failed {
                reach.failed(.phoneSays(reply?.text ?? String(localized: "Something went wrong.")))
                return nil
            }
            reach.succeeded()
            return reply
        } catch {
            if !Task.isCancelled { reach.failed(error is PhoneAppMissing ? .notInstalled : .phoneAway) }
            return nil
        }
    }

    /// A newer list than the one shown (the phone's answer and its context can cross).
    private func show(_ s: WatchSessions) {
        if let at = s.at, let shown = sessions?.at, at < shown { return }
        sessions = s
        updated = s.at.map(Date.init(timeIntervalSince1970:)) ?? Date()
    }

    /// The list the phone left: at launch, and whenever it changes while the app is open.
    func received(context: [String: Any]) {
        guard let m = WatchMessage(context), m.op == .sessions, let s = m.decode(WatchSessions.self) else { return }
        show(s)
    }

    func poke() {
        pokes += 1
    }

    // MARK: Answers

    /// A choice being sent: its session and key. The choices wait for it.
    private(set) var choosing: (session: String, key: String)?
    /// Why the last answer in a session did not go through, and the question it was for.
    private(set) var answerFailed: [String: (question: String?, text: String)] = [:]

    /// Only while the phone answers: queued, it could land on a later question. The phone
    /// replies `done` once the Mac has the answer, `failed` if not. Returns the work under way
    /// (nil: another answer is), for tests to wait on.
    @discardableResult
    func answer(_ key: String, in session: String) -> Task<Void, Never>? {
        guard choosing == nil else { return nil }
        choosing = (session, key)
        answerFailed[session] = nil
        let question = chats[session]?.question
        let m = WatchMessage(op: .answer, id: session, text: key, question: question)
        return Task {
            var reply: WatchMessage?
            do {
                reply = await phone.activated() ? try await phone.ask(m, within: Self.answerLimit) : nil
            } catch {
                reply = nil
            }
            // No word back is not a no: the phone may still have got it through. The chat says.
            var ok = reply?.op == .done
            if !ok, reply?.op != .failed {
                await loadChat(session)
                ok = !asks(session, question)
            }
            feel(ok)
            if ok {
                // The choices stay locked until the chat shows the question gone (the Mac's
                // news reaches the phone a moment after the answer), a few looks at most.
                for _ in 0..<5 where asks(session, question) {
                    try? await Task.sleep(for: pause)
                    await loadChat(session)
                }
            } else {
                answerFailed[session] = (question, reply?.text ?? String(localized: "iPhone did not answer. Try again."))
            }
            choosing = nil
        }
    }

    /// The session still waits on this question.
    private func asks(_ session: String, _ question: String?) -> Bool {
        guard let c = chats[session] else { return true }
        return c.status == "blocked" && c.question == question
    }
}
