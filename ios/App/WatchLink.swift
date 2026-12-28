import AVFoundation
import UIKit
import WatchConnectivity

/// The watch, through the phone: its sessions and chats, the answers it picks, and its spoken
/// replies (the watch records, the phone transcribes and sends). A message from the watch wakes
/// the app in the background.
@MainActor
final class WatchLink: NSObject {
    static let shared = WatchLink()

    /// Recordings coming in parts, by their id, with when the last part came.
    private var incoming: [String: (at: Date, parts: [Int: Data])] = [:]
    /// Replies the watch dropped, and when: what is still on its way for them is ignored.
    private var cancelled: [String: Date] = [:]
    /// Replies already handled, and when: the same take again (the watch sends it as a file
    /// when a message seemed to fail) is not handled twice.
    private var handled: [String: Date] = [:]
    /// What `incoming`, `cancelled` and `handled` keep: far longer than a take takes to arrive.
    private static let remembered: TimeInterval = 30 * 60

    /// Background time held for the watch, by a key of its own, with the reply it serves.
    private var background: [UUID: (task: UIBackgroundTaskIdentifier, id: String)] = [:]
    private var wokeAt = Date.distantPast
    /// The last `watch_used` for looking at sessions and chats: the watch asks every few
    /// seconds, so one per half hour.
    private var browsedAt = Date.distantPast

    var isActivated: Bool { WCSession.isSupported() && WCSession.default.activationState == .activated }

    /// A watch with Mau on it is paired (known once WatchConnectivity has activated).
    var isPaired: Bool {
        let s = WCSession.default
        return WCSession.isSupported() && s.activationState == .activated && s.isPaired && s.isWatchAppInstalled
    }

    private func used(_ action: Telemetry.WatchAction) {
        Telemetry.shared.track(.watchUsed(action))
    }

    func activate() {
        guard WCSession.isSupported() else { return }
        WCSession.default.delegate = self
        WCSession.default.activate()
    }

    private func send(_ m: WatchMessage) {
        Self.deliver(m.dictionary)
    }

    /// At once while the watch app is open, else queued for when it is (`transferUserInfo`).
    /// Off the main actor: WatchConnectivity calls back on its own queue.
    nonisolated private static func deliver(_ d: [String: Any]) {
        let s = WCSession.default
        guard s.activationState == .activated else { return }
        nonisolated(unsafe) let message = d
        guard s.isReachable else {
            s.transferUserInfo(message)
            return
        }
        s.sendMessage(message, replyHandler: nil) { error in
            AppModel.log.notice("watch: send failed, queued: \(String(describing: error), privacy: .private)")
            s.transferUserInfo(message)
        }
    }

    fileprivate func received(_ m: WatchMessage) {
        forgetOld()
        switch m.op {
        case .audio:
            guard cancelled[m.id] == nil else { return }
            // Parts come in order: a first part starts the take over (a take that failed half
            // way comes again whole, as a file).
            var got = m.part == 0 ? [:] : incoming[m.id]?.parts ?? [:]
            if let d = m.data { got[m.part] = d }
            guard got.count == m.parts else { incoming[m.id] = (Date(), got); return }
            incoming[m.id] = nil
            let audio = (0..<m.parts).compactMap { got[$0] }.reduce(Data(), +)
            guard handled[m.id] == nil else { return }
            handled[m.id] = Date()
            // A take with no session was a spoken command for the Mac, which Mau no longer
            // has (an older watch app may still send one).
            guard let session = m.session else {
                return send(WatchMessage(op: .failed, id: m.id, text: String(localized: "Update Mau on Apple Watch.")))
            }
            used(.reply)
            Task { await reply(audio, to: session, id: m.id) }
        case .cancel:
            cancelled[m.id] = Date()
            incoming[m.id] = nil
        case .sessions, .chat, .answer:
            Task { _ = await respond(m) }
        case .done, .failed:
            break
        }
    }

    /// Lets go of parts, drops and takes from long ago (a take that never completed, a watch
    /// that dropped many replies).
    private func forgetOld() {
        let old = Date().addingTimeInterval(-Self.remembered)
        incoming = incoming.filter { $0.value.at > old }
        cancelled = cancelled.filter { $0.value > old }
        handled = handled.filter { $0.value > old }
    }

    /// What the watch asks and gets in the reply: the sessions, a chat, an answer picked.
    func respond(_ m: WatchMessage) async -> [String: Any] {
        guard let model = AppModel.current else {
            return WatchMessage(op: .failed, id: m.id, text: String(localized: "Connect a computer first.")).dictionary
        }
        wake(model)
        if m.op == .sessions || m.op == .chat, Date().timeIntervalSince(browsedAt) > 30 * 60 {
            browsedAt = Date()
            used(.browse)
        }
        switch m.op {
        case .sessions:
            var list = Self.list(model)
            list.at = Date().timeIntervalSince1970
            return WatchMessage(op: .sessions, id: m.id, payload: try? JSONEncoder().encode(list)).dictionary
        case .chat:
            let s = model.peek(m.id)
            model.list.markSeen(m.id)
            let info = model.info(m.id)
            let link = model.link(of: m.id)
            let loading = {
                Self.chatLoading(watching: s.watcher != nil, fresh: s.fresh, gone: s.gone, hasChat: info?.hasChat ?? true,
                                 link: link.state, macLost: link.macLost)
            }
            // A session not open on the phone starts loading only now: its first news, a moment
            // later, beats an empty chat and another ask. Only while it can come.
            let until = Date().addingTimeInterval(3)
            while loading(), Date() < until {
                try? await Task.sleep(for: .milliseconds(100))
            }
            var chat = WatchChat(title: Format.title(info?.title ?? ""), status: Self.status(s.status ?? info?.status ?? .unknown), activity: s.activity,
                                 question: s.question, choices: s.choices.map { WatchChat.Choice(key: $0.key, label: $0.label) }, items: [])
            chat.loading = loading()
            let newest = s.items.reversed().filter { $0.role == .user || $0.role == .assistant }.prefix(20)
                .map {
                    if let from = $0.from {
                        WatchChat.Item(id: $0.idx, role: "assistant", text: "\(from): \($0.text)")
                    } else {
                        WatchChat.Item(id: $0.idx, role: $0.role == .user ? "user" : "assistant", text: $0.text)
                    }
                }
            return WatchMessage(op: .chat, id: m.id, payload: Self.fit(chat, newestFirst: Array(newest))).dictionary
        case .answer:
            // Straight to the Mac with the key and the question the watch showed: the phone may
            // have just been launched by this message, with nothing of the session loaded.
            guard let key = m.text else { return WatchMessage(op: .failed, id: m.id).dictionary }
            used(.answer)
            let held = BackgroundTime(name: "watch answer")
            defer { held.end() }
            let s = model.store(m.id)
            do {
                try await model.answer(key: key, question: m.question ?? s.question, in: s, from: .watch)
                return WatchMessage(op: .done, id: m.id).dictionary
            } catch {
                return WatchMessage(op: .failed, id: m.id, text: error.userMessage).dictionary
            }
        default:
            return WatchMessage(op: .done, id: m.id).dictionary
        }
    }

    /// What a chat for the watch carries at most, encoded: a WatchConnectivity message holds
    /// about 64 KB, with room for the rest of the message.
    static let chatBudget = 56_000

    /// The chat encoded with each message whole, the newest that fit in `limit`. Only a newest
    /// message too long on its own is cut, on a character, with "…".
    static func fit(_ chat: WatchChat, newestFirst items: [WatchChat.Item], limit: Int = chatBudget) -> Data? {
        let encoder = JSONEncoder()
        func encoded(_ c: WatchChat) -> Data? { try? encoder.encode(c) }
        var out = chat
        for item in items {
            var tried = out
            tried.items.insert(item, at: 0)
            if let d = encoded(tried), d.count <= limit {
                out = tried
                continue
            }
            guard out.items.isEmpty else { break }
            // The newest alone is too long: as much of it as fits, cut on a character.
            var lo = 0, hi = item.text.count
            while lo < hi {
                let mid = (lo + hi + 1) / 2
                var cut = item
                cut.text = String(item.text.prefix(mid)) + "…"
                tried.items = [cut]
                if let d = encoded(tried), d.count <= limit { lo = mid } else { hi = mid - 1 }
            }
            var cut = item
            cut.text = String(item.text.prefix(lo)) + "…"
            out.items = [cut]
            break
        }
        return encoded(out)
    }

    /// The sessions as the watch shows them, those that need you first, with how the link to the
    /// Mac stands. `at` is left to the caller.
    static func list(_ model: AppModel) -> WatchSessions {
        let rank: (String) -> Int = { $0 == "blocked" ? 0 : $0 == "working" ? 1 : 2 }
        let list = model.sessions.map { s in
            WatchSessions.Session(id: s.id, title: Format.title(s.title), group: s.group, status: Self.status(model.steadyStatus(s)),
                                  unread: model.isUnread(s), lastMs: s.lastMessageMs)
        }
        .sorted { (rank($0.status), -$0.lastMs) < (rank($1.status), -$1.lastMs) }
        // A line of the watch has no room for the limits of a part of an account.
        let usage = model.usage.flatMap { u in u.limits.filter { $0.scope == nil }.map { WatchSessions.Usage(agent: Format.agent(u.agent), label: $0.label, used: $0.usedPct) } }
        let c = model.connection
        let link = macLink(paired: model.ticket != nil, unpaired: c.unpaired, macLost: c.macLost, state: c.state, fresh: model.sessionsFresh)
        return WatchSessions(sessions: Array(list.prefix(40)), usage: usage, link: link.rawValue)
    }

    /// The primary Mac's link, as the phone's own list shows it (`LinkWatch`), and whether the
    /// phone is paired at all.
    static func macLink(paired: Bool, unpaired: Bool, macLost: Bool, state: ConnState, fresh: Bool) -> MacLink {
        if !paired || unpaired { return .unpaired }
        if macLost { return .lost }
        return switch state {
        case .online: fresh ? .fine : .updating
        case .connecting: .connecting
        case .offline: .offline
        case .unpaired: .unpaired
        }
    }

    // MARK: The list, left for the watch

    /// The list last left as the application context, without its time: the same list is not
    /// sent again.
    private var published: WatchSessions?
    private var publishedAt = Date.distantPast
    private var publishing: Task<Void, Never>?
    /// Changes come in bursts (a session working): the list goes out once they settle.
    private static let settle: Duration = .milliseconds(1500)
    /// The same list again after this long, so the watch can tell how old what it shows is.
    private static let restate: TimeInterval = 5 * 60

    /// Keeps the watch's copy of the list current while the app runs: the system holds the last
    /// one and hands it to the watch app the moment it opens, the phone asleep or not.
    fileprivate func startPublishing() {
        guard publishing == nil else { return }
        publishing = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                // No watch with Mau: nothing to keep, nothing to watch for.
                guard WCSession.default.isPaired, WCSession.default.isWatchAppInstalled else {
                    try? await Task.sleep(for: .seconds(60))
                    continue
                }
                self.publish()
                await self.nextChange(within: .seconds(30))
                try? await Task.sleep(for: Self.settle)
            }
        }
    }

    fileprivate func forgetPublished() {
        published = nil
    }

    private func publish() {
        let s = WCSession.default
        guard s.activationState == .activated, s.isPaired, s.isWatchAppInstalled, let model = AppModel.current else { return }
        let list = Self.list(model)
        guard list != published || Date().timeIntervalSince(publishedAt) > Self.restate else { return }
        var stamped = list
        stamped.at = Date().timeIntervalSince1970
        guard let payload = try? JSONEncoder().encode(stamped) else { return }
        do {
            try s.updateApplicationContext(WatchMessage(op: .sessions, id: "list", payload: payload).dictionary)
            published = list
            publishedAt = Date()
        } catch {
            AppModel.log.notice("watch: context not sent: \(String(describing: error), privacy: .private)")
        }
    }

    /// Returns when anything the list is made of changes, or after `limit`.
    private func nextChange(within limit: Duration) async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let once = Once(c)
            withObservationTracking {
                if let model = AppModel.current { _ = Self.list(model) }
            } onChange: {
                Task { @MainActor in once.resume() }
            }
            once.timeout = Task { @MainActor in
                try? await Task.sleep(for: limit)
                if !Task.isCancelled { once.resume() }
            }
        }
    }

    /// A continuation resumed by whichever comes first.
    @MainActor private final class Once {
        private var c: CheckedContinuation<Void, Never>?
        var timeout: Task<Void, Never>?
        init(_ c: CheckedContinuation<Void, Never>) { self.c = c }
        func resume() {
            timeout?.cancel()
            timeout = nil
            c?.resume()
            c = nil
        }
    }

    /// The session's chat is on its way, as the phone's own chat says it (`ChatView`): watched,
    /// keeping a chat, not gone, no news yet, and its Mac in reach or being reached.
    static func chatLoading(watching: Bool, fresh: Bool, gone: Bool, hasChat: Bool, link: ConnState, macLost: Bool) -> Bool {
        guard watching, hasChat, !gone, !fresh, !macLost else { return false }
        return switch link {
        case .online, .connecting: true
        case .offline, .unpaired: false
        }
    }

    /// The watch asks every few seconds, and a wake forces a ping to the Mac: only now and then.
    private func wake(_ model: AppModel) {
        guard Date().timeIntervalSince(wokeAt) > 15 else { return }
        wokeAt = Date()
        model.connection.mau?.wake()
    }

    /// Runs `work` with background time. If iOS ends that time first, the watch hears so
    /// rather than wait on a phone that was stopped.
    private func withBackgroundTime(_ name: String, id: String, _ work: () async -> Void) async {
        let key = UUID()
        let task = UIApplication.shared.beginBackgroundTask(withName: name) {
            MainActor.assumeIsolated { WatchLink.shared.expired(key) }
        }
        background[key] = (task, id)
        await work()
        if let held = background.removeValue(forKey: key) { UIApplication.shared.endBackgroundTask(held.task) }
    }

    private func expired(_ key: UUID) {
        guard let held = background.removeValue(forKey: key) else { return }
        send(WatchMessage(op: .failed, id: held.id, text: String(localized: "Open Mau on iPhone and try again.")))
        // The watch was told it failed: a text that comes later (a computer that was getting its
        // speech model ready) is not sent behind its back.
        cancelled[held.id] = Date()
        UIApplication.shared.endBackgroundTask(held.task)
    }

    private static func status(_ s: Status) -> String {
        switch s {
        case .working: "working"
        case .blocked: "blocked"
        default: "idle"
        }
    }

    /// A spoken reply from the watch's chat: straight into the session, as typed.
    private func reply(_ audio: Data, to session: String, id: String) async {
        await withBackgroundTime("watch reply", id: id) {
            AppModel.current?.connection.mau?.wake()
            do {
                let text = try await Self.transcribe(audio, for: session)
                guard !text.isEmpty else { return send(WatchMessage(op: .failed, id: id, text: String(localized: "Nothing heard."))) }
                guard let model = AppModel.current else { throw VoiceError.message(String(localized: "Connect a computer first.")) }
                // Dropped on the watch while it was being transcribed: not sent.
                guard cancelled[id] == nil else { return }
                if case .failed(let reason)? = await model.send(text, to: model.store(session), input: .voice, from: .watch)?.value {
                    throw VoiceError.message(reason)
                }
                send(WatchMessage(op: .done, id: id, text: text, session: session))
            } catch {
                send(WatchMessage(op: .failed, id: id, text: error.userMessage))
            }
        }
    }

    /// The watch's AAC as text, for `session`. In the background the phone may not run Whisper
    /// (memory, the Neural Engine): OpenRouter then, when there is a key. The computer reads it
    /// as well in the background.
    private static func transcribe(_ audio: Data, for session: String) async throws -> String {
        #if DEBUG
        // Simulators: what the watch "said" (MAU_DEMO_HEARD), with no speech engine.
        if let heard = ProcessInfo.processInfo.environment["MAU_DEMO_HEARD"] { return heard }
        #endif
        let dir = FileManager.default.temporaryDirectory
        let m4a = dir.appendingPathComponent("watch-\(UUID().uuidString).m4a")
        let wav = m4a.deletingPathExtension().appendingPathExtension("wav")
        defer { try? FileManager.default.removeItem(at: m4a); try? FileManager.default.removeItem(at: wav) }
        try audio.write(to: m4a)
        try toWav(m4a, wav)
        let settings = VoiceSettings.shared
        let background = UIApplication.shared.applicationState != .active
        let key = settings.apiKey.trimmingCharacters(in: .whitespaces)
        let engine = Self.engine(settings.engine, background: background, key: !key.isEmpty, downloaded: LocalWhisper.shared.isDownloaded)
        do {
            // Loading the 630 MB model in the background would get the app stopped by iOS (its
            // memory, the Neural Engine) before it is done: say so at once instead.
            if engine == .local, background, LocalWhisper.shared.state != .ready {
                throw VoiceError.message(String(localized: "Open Mau on iPhone to transcribe."))
            }
            let text: String
            switch engine {
            case .computer:
                guard let model = AppModel.current else { throw MauError.Unpaired }
                text = try await model.transcribe(wav, for: session) { _ in }
            case .openRouter:
                guard !key.isEmpty else { throw VoiceError.message(String(localized: "Add an OpenRouter key on iPhone.")) }
                text = try await OpenRouter.transcribe(fileURL: wav, key: key, model: settings.model)
            case .local:
                text = try await LocalWhisper.shared.transcribe(fileURL: wav)
            }
            Dictation.report(engine: engine, take: wav, from: .watch, text: text)
            return text
        } catch {
            Dictation.report(engine: engine, take: wav, from: .watch, error: error)
            throw error
        }
    }

    /// The engine a watch's take goes to: the computer whenever it is chosen (the phone only
    /// passes the take on, also in the background); otherwise Whisper on the phone, or OpenRouter
    /// when it is chosen, when the phone has no model, or in the background with a key.
    static func engine(_ chosen: VoiceEngine, background: Bool, key: Bool, downloaded: Bool) -> VoiceEngine {
        if chosen == .computer { return .computer }
        return chosen == .openRouter || (background && key) || !downloaded ? .openRouter : .local
    }

    /// 16 kHz mono 16-bit WAV, what every engine takes.
    static func toWav(_ from: URL, _ to: URL) throws {
        let input = try AVAudioFile(forReading: from)
        let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false)!
        let settings: [String: Any] = [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16_000, AVNumberOfChannelsKey: 1,
                                       AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false]
        let output = try AVAudioFile(forWriting: to, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
        guard let converter = AVAudioConverter(from: input.processingFormat, to: format) else { throw VoiceError.message("audio") }
        let inBuf = AVAudioPCMBuffer(pcmFormat: input.processingFormat, frameCapacity: 8192)!
        var done = false
        while true {
            let outBuf = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 8192)!
            var error: NSError?
            let status = converter.convert(to: outBuf, error: &error) { _, outStatus in
                if done { outStatus.pointee = .endOfStream; return nil }
                do {
                    try input.read(into: inBuf)
                } catch {
                    done = true
                    outStatus.pointee = .endOfStream
                    return nil
                }
                if inBuf.frameLength == 0 { done = true; outStatus.pointee = .endOfStream; return nil }
                outStatus.pointee = .haveData
                return inBuf
            }
            if let error { throw error }
            if outBuf.frameLength > 0 { try output.write(from: outBuf) }
            if status == .endOfStream || status == .error { break }
        }
    }
}

extension WatchLink: WCSessionDelegate {
    nonisolated func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {
        guard state == .activated else { return }
        Task { @MainActor in
            // Maybe another watch now: it gets the list even if nothing in it changed.
            WatchLink.shared.forgetPublished()
            WatchLink.shared.startPublishing()
        }
    }

    nonisolated func sessionWatchStateDidChange(_ session: WCSession) {
        Task { @MainActor in WatchLink.shared.forgetPublished() }
    }
    nonisolated func sessionDidBecomeInactive(_ session: WCSession) {}
    nonisolated func sessionDidDeactivate(_ session: WCSession) { session.activate() }

    nonisolated func session(_ session: WCSession, didReceiveMessage message: [String: Any]) {
        guard let m = WatchMessage(message) else { return }
        Task { @MainActor in WatchLink.shared.received(m) }
    }

    nonisolated func session(_ session: WCSession, didReceiveMessage message: [String: Any], replyHandler: @escaping ([String: Any]) -> Void) {
        guard let m = WatchMessage(message) else { return replyHandler([:]) }
        switch m.op {
        case .sessions, .chat, .answer:
            nonisolated(unsafe) let reply = replyHandler
            Task { @MainActor in reply(await WatchLink.shared.respond(m)) }
        default:
            replyHandler(WatchMessage(op: .done, id: m.id).dictionary)
            Task { @MainActor in WatchLink.shared.received(m) }
        }
    }

    /// What the watch queued (a cancel) when it could not reach the app at once.
    nonisolated func session(_ session: WCSession, didReceiveUserInfo userInfo: [String: Any] = [:]) {
        guard let m = WatchMessage(userInfo) else { return }
        Task { @MainActor in WatchLink.shared.received(m) }
    }

    /// A recording sent as a file. Read now: the file is gone once this returns.
    nonisolated func session(_ session: WCSession, didReceive file: WCSessionFile) {
        guard var m = file.metadata.flatMap(WatchMessage.init), let data = try? Data(contentsOf: file.fileURL) else { return }
        m.data = data
        m.part = 0
        m.parts = 1
        Task { @MainActor in WatchLink.shared.received(m) }
    }
}
