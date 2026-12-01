import AVFoundation
import Observation
import WatchConnectivity
import WatchKit

/// A spoken reply from the wrist: record, hand the recording to the phone, which transcribes it
/// and sends it to the session. The sessions and chats are `browser`'s.
@Observable @MainActor
final class WatchModel: NSObject {
    static let shared = WatchModel()

    enum Stage: Equatable {
        case idle
        case recording
        /// The recording is on its way to the phone, or the phone transcribes and sends it.
        case sending
        case failed(String)
    }

    private(set) var stage: Stage = .idle {
        didSet { if stage != oldValue { armWatchdog() } }
    }
    /// The loudness of the last moments, 0…1, newest last.
    private(set) var levels: [Float] = Array(repeating: 0, count: 16)
    private(set) var started = Date()

    private var id = UUID().uuidString
    private var recorder: AVAudioRecorder?
    private var meter: Timer?
    private var take: URL?
    /// Speech was heard in this take, and when it last was: a pause after it ends the take.
    private var spoke = false
    private var lastLoud = Date()
    /// Between asking for the microphone and recording: a second start (the app opening and the
    /// intent at once) waits out.
    private var starting = false

    /// Longest take; a pause this long after speech ends it.
    private static let maxTake: TimeInterval = 45
    private static let pause: TimeInterval = 1.8

    func activate() {
        guard WCSession.isSupported() else { return }
        #if DEBUG
        // The demo phone stands in for the paired one: nothing of the real one mixes in.
        if ProcessInfo.processInfo.environment["MAU_DEMO_PHONE"] != nil { return }
        #endif
        WCSession.default.delegate = self
        WCSession.default.activate()
    }

    /// The sessions and chats, through the phone.
    let browser = WatchBrowser(phone: WatchModel.phone(), feel: { WKInterfaceDevice.current().play($0 ? .click : .failure) })

    /// WatchConnectivity; in the simulator's demo and the UI tests, `MAU_DEMO_PHONE=<scene>`.
    private static func phone() -> WatchPhone {
        #if DEBUG
        if let scene = ProcessInfo.processInfo.environment["MAU_DEMO_PHONE"].flatMap(DemoPhone.Scene.init) {
            return DemoPhone(scene: scene)
        }
        #endif
        return ConnectivityPhone()
    }

    // MARK: Recording

    /// The session the reply under way goes to.
    private(set) var target: String?

    /// A spoken reply that goes to `session` as is.
    func record(to session: String) async {
        guard stage != .recording, !starting else { return }
        starting = true
        defer { starting = false }
        id = UUID().uuidString
        target = session
        guard await AVAudioApplication.requestRecordPermission() else {
            return fail(String(localized: "Allow the microphone in the Watch app on iPhone."))
        }
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.record, mode: .default)
            try session.setActive(true)
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("take-\(UUID().uuidString).m4a")
            let settings: [String: Any] = [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 16_000,
                                           AVNumberOfChannelsKey: 1, AVEncoderBitRateKey: 24_000]
            let r = try AVAudioRecorder(url: url, settings: settings)
            r.isMeteringEnabled = true
            guard r.record() else { return fail(String(localized: "Couldn't record.")) }
            recorder = r
            take = url
            started = Date()
            spoke = false
            lastLoud = Date()
            levels = Array(repeating: 0, count: levels.count)
            stage = .recording
            WKInterfaceDevice.current().play(.start)
            #if DEBUG
            // Simulators: the take ends by itself after MAU_DEMO_TAKE seconds.
            if let s = ProcessInfo.processInfo.environment["MAU_DEMO_TAKE"].flatMap(Double.init) {
                Task { try? await Task.sleep(for: .seconds(s)); await finish() }
            }
            #endif
            let t = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated { self?.sample() }
            }
            RunLoop.main.add(t, forMode: .common)
            meter = t
        } catch {
            fail(error.localizedDescription)
        }
    }

    private func sample() {
        guard let r = recorder else { return }
        r.updateMeters()
        let level = max(0, min(1, (r.averagePower(forChannel: 0) + 50) / 50))
        levels.removeFirst()
        levels.append(level)
        let now = Date()
        if level > 0.45 {
            spoke = true
            lastLoud = now
        }
        if (spoke && now.timeIntervalSince(lastLoud) > Self.pause) || now.timeIntervalSince(started) > Self.maxTake {
            Task { await finish() }
        }
    }

    private func stopRecorder() {
        meter?.invalidate()
        meter = nil
        recorder?.stop()
        recorder = nil
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    /// Ends the take and sends it to the phone.
    func finish() async {
        guard stage == .recording, let take else { return }
        stopRecorder()
        self.take = nil
        WKInterfaceDevice.current().play(.stop)
        defer { try? FileManager.default.removeItem(at: take) }
        guard let audio = try? Data(contentsOf: take), audio.count > 2_000 else { return fail(String(localized: "Nothing heard.")) }
        stage = .sending
        queued = false
        guard await ConnectivityPhone.activated() else { return fail(String(localized: "iPhone unreachable.")) }
        let id = id
        var reachable = { WCSession.default.isReachable }
        #if DEBUG
        // Simulators: MAU_DEMO_FILE sends the take the way an unreachable phone gets it.
        if ProcessInfo.processInfo.environment["MAU_DEMO_FILE"] != nil { reachable = { false } }
        #endif
        let delivery = TakeDelivery(reachable: reachable, send: { [weak self] m in try await self?.deliver(m) }, backup: Self.backup)
        delivering = id
        backupFailed = nil
        let outcome = await delivery.run(audio, id: id, session: target,
                                         waiting: { [weak self] in if self?.id == id { self?.queued = true } },
                                         wanted: { [weak self] in self?.id == id && self?.stage == .sending },
                                         callOff: { [weak self] in self?.callOffBackup = $0 })
        guard self.id == id else { return }
        delivering = nil
        switch outcome {
        case .direct:
            sentDirect = id
            callOffBackup = nil
            queued = false
            // The phone has it now: its time to answer starts now, not when the take ended.
            armWatchdog()
        case .file:
            // The file failed meanwhile: neither way is left.
            if let failed = backupFailed { fail(failed) }
        case .lost:
            fail(String(localized: "iPhone unreachable."))
        case .dropped:
            break
        }
    }

    /// The take as a file the system hands to the phone whenever it can, waking its app. nil:
    /// no file could be made.
    private static func backup(_ audio: Data, _ meta: WatchMessage) -> (() -> Void)? {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("send-\(UUID().uuidString).m4a")
        guard (try? audio.write(to: file)) != nil else { return nil }
        let transfer = WCSession.default.transferFile(file, metadata: meta.dictionary)
        return {
            transfer.cancel()
            try? FileManager.default.removeItem(at: file)
        }
    }

    /// The take the phone got straight away: its file, called off, is no failure.
    private var sentDirect: String?
    /// The take being tried straight away now, and why its file failed meanwhile.
    private var delivering: String?
    private var backupFailed: String?
    /// Calls the take's file off: when it is dropped on the watch.
    private var callOffBackup: (() -> Void)?

    /// Not through straight away for a while: it waits for the phone (the file is on its way).
    private(set) var queued = false

    /// The phone drops the reply, and whatever it still sends about this id is ignored here:
    /// the sheet does not come back.
    func cancel() {
        if stage == .recording { stopRecorder() }
        // A dropped take must not reach the session later, as a file.
        callOffBackup?()
        callOffBackup = nil
        if let take { try? FileManager.default.removeItem(at: take) }
        take = nil
        if stage != .recording { send(WatchMessage(op: .cancel, id: id)) }
        id = UUID().uuidString
        stage = .idle
        target = nil
    }

    /// Sending, with no word from the phone for this long: say so rather than wait forever (the
    /// phone's app may have been stopped in the background). A take queued as a file waits for
    /// the phone as long as it takes.
    private var watchdog: Task<Void, Never>?

    private func armWatchdog() {
        watchdog?.cancel()
        guard stage == .sending else { return }
        let (stage, id) = (stage, id)
        watchdog = Task {
            try? await Task.sleep(for: .seconds(90))
            guard !Task.isCancelled, self.stage == stage, self.id == id, !queued else { return }
            // The phone may still get to it: it is told to drop it.
            send(WatchMessage(op: .cancel, id: id))
            fail(String(localized: "iPhone did not answer."))
        }
    }

    /// The file did not get through. Called off (the take went straight away) or for an
    /// earlier take: nothing to say.
    fileprivate func transferFailed(_ message: String, id takeID: String?) {
        guard stage == .sending, takeID == id, sentDirect != id else { return }
        // Still tried straight away: that may yet get through.
        if delivering == id { return backupFailed = message }
        fail(message)
    }

    private func fail(_ message: String) {
        stopRecorder()
        stage = .failed(message)
        WKInterfaceDevice.current().play(.failure)
    }

    // MARK: The phone

    private struct Unreachable: LocalizedError {
        var errorDescription: String? { String(localized: "iPhone unreachable.") }
    }

    /// Sends and waits for the phone to take it.
    private func deliver(_ m: WatchMessage) async throws {
        guard WCSession.default.activationState == .activated else { throw Unreachable() }
        try await Self.deliver(m.dictionary)
    }

    /// Off the main actor: WatchConnectivity answers on its own queue.
    nonisolated private static func deliver(_ d: [String: Any]) async throws {
        nonisolated(unsafe) let message = d
        try await withCheckedThrowingContinuation { (c: CheckedContinuation<Void, Error>) in
            WCSession.default.sendMessage(message, replyHandler: { _ in c.resume() }, errorHandler: { c.resume(throwing: $0) })
        }
    }

    private func send(_ m: WatchMessage) {
        Self.post(m.dictionary)
    }

    nonisolated private static func post(_ d: [String: Any]) {
        let s = WCSession.default
        guard s.activationState == .activated else { return }
        guard s.isReachable else { return queue(d) }
        s.sendMessage(d, replyHandler: nil, errorHandler: nil)
    }

    /// Delivered by the system when it can, waking the phone's app.
    nonisolated private static func queue(_ d: [String: Any]) {
        guard WCSession.default.activationState == .activated else { return }
        WCSession.default.transferUserInfo(d)
    }

    fileprivate func received(_ m: WatchMessage) {
        guard m.id == id else { return }
        switch m.op {
        case .done:
            WKInterfaceDevice.current().play(.success)
            // Back to its chat, which shows it.
            let session = m.session ?? target
            stage = .idle
            target = nil
            if let session { Task { await browser.loadChat(session) } }
        case .failed:
            fail(m.text ?? String(localized: "Something went wrong."))
        case .audio, .cancel, .sessions, .chat, .answer:
            break
        }
    }
}

extension WatchModel: WCSessionDelegate {
    nonisolated func session(_ session: WCSession, activationDidCompleteWith state: WCSessionActivationState, error: Error?) {
        guard state == .activated else { return }
        nonisolated(unsafe) let context = session.receivedApplicationContext
        Task { @MainActor in
            WatchModel.shared.browser.received(context: context)
            WatchModel.shared.browser.poke()
        }
    }

    nonisolated func session(_ session: WCSession, didReceiveApplicationContext applicationContext: [String: Any]) {
        nonisolated(unsafe) let context = applicationContext
        Task { @MainActor in WatchModel.shared.browser.received(context: context) }
    }

    /// The phone came back in reach: ask now rather than at the next turn of the polling.
    nonisolated func sessionReachabilityDidChange(_ session: WCSession) {
        guard session.isReachable else { return }
        Task { @MainActor in WatchModel.shared.browser.poke() }
    }

    nonisolated func session(_ session: WCSession, didReceiveMessage message: [String: Any]) {
        guard let m = WatchMessage(message) else { return }
        Task { @MainActor in WatchModel.shared.received(m) }
    }

    nonisolated func session(_ session: WCSession, didReceiveMessage message: [String: Any], replyHandler: @escaping ([String: Any]) -> Void) {
        replyHandler(["ok": true])
        guard let m = WatchMessage(message) else { return }
        Task { @MainActor in WatchModel.shared.received(m) }
    }

    nonisolated func session(_ session: WCSession, didFinish fileTransfer: WCSessionFileTransfer, error: Error?) {
        try? FileManager.default.removeItem(at: fileTransfer.file.fileURL)
        guard let error else { return }
        let message = error.localizedDescription
        let id = fileTransfer.file.metadata.flatMap(WatchMessage.init)?.id
        Task { @MainActor in WatchModel.shared.transferFailed(message, id: id) }
    }

    /// What the phone queued while the app was not open.
    nonisolated func session(_ session: WCSession, didReceiveUserInfo userInfo: [String: Any] = [:]) {
        guard let m = WatchMessage(userInfo) else { return }
        Task { @MainActor in WatchModel.shared.received(m) }
    }
}
