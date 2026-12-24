import AVFoundation
import SwiftUI
import Foundation
import Observation
import WhisperKit

// MARK: - Settings

enum VoiceEngine: String, CaseIterable, Identifiable {
    /// Whisper large-v3 turbo on the phone (WhisperKit, Core ML).
    case local
    /// Whisper on the computer of the session dictated into: the take goes there over the Mau
    /// link and its host reads it.
    case computer
    /// A Gemini model through OpenRouter, with the user's own key.
    case openRouter

    var id: String { rawValue }
}

@Observable @MainActor
final class VoiceSettings {
    static let shared = VoiceSettings()
    static let defaultModel = "~google/gemini-flash-latest"

    var engine: VoiceEngine {
        didSet { UserDefaults.standard.set(engine.rawValue, forKey: "voice.engine") }
    }
    var model: String {
        didSet { UserDefaults.standard.set(model, forKey: "voice.model") }
    }
    var apiKey: String {
        didSet { Keychain.write(apiKey, for: "openrouter") }
    }
    /// A finished dictation goes to the agent at once; off, it waits in the field for edits.
    var sendAtOnce: Bool {
        didSet { UserDefaults.standard.set(sendAtOnce, forKey: "voice.sendAtOnce") }
    }
    /// Each dictation and its text go to the Mac, for training speech models.
    var keepRecordings: Bool {
        didSet { UserDefaults.standard.set(keepRecordings, forKey: "voice.keepRecordings") }
    }
    /// The person has agreed that takes go to OpenRouter and the model's provider: asked the
    /// first time they choose it. A key is entered only after that (or, before the question
    /// existed, by choosing OpenRouter), so the watch's fallback to it, which needs a key, is
    /// covered too.
    var openRouterAgreed: Bool {
        didSet { UserDefaults.standard.set(openRouterAgreed, forKey: "voice.openRouterAgreed") }
    }

    private init() {
        var fresh = false
        #if DEBUG
        // MAU_VOICE_FRESH=1 (UI tests): OpenRouter never chosen nor agreed to, a key or not.
        if ProcessInfo.processInfo.environment["MAU_VOICE_FRESH"] == "1" {
            for k in ["voice.engine", "voice.openRouterAgreed"] { UserDefaults.standard.removeObject(forKey: k) }
            fresh = true
        }
        #endif
        let key = ((try? Keychain.read("openrouter")) ?? nil) ?? ""
        let hasKey = !key.isEmpty && !fresh
        apiKey = key
        sendAtOnce = UserDefaults.standard.object(forKey: "voice.sendAtOnce") as? Bool ?? true
        keepRecordings = UserDefaults.standard.bool(forKey: "voice.keepRecordings")
        model = UserDefaults.standard.string(forKey: "voice.model") ?? Self.defaultModel
        let chosen = UserDefaults.standard.string(forKey: "voice.engine").flatMap(VoiceEngine.init)
            ?? (hasKey ? .openRouter : .local)
        engine = chosen
        openRouterAgreed = UserDefaults.standard.bool(forKey: "voice.openRouterAgreed") || chosen == .openRouter || hasKey
    }

    /// Ready to transcribe without asking anything first.
    var isReady: Bool {
        #if DEBUG
        if Dictation.fake != nil { return true }
        #endif
        return switch engine {
        case .local: LocalWhisper.shared.isDownloaded
        case .computer: true
        case .openRouter: !apiKey.trimmingCharacters(in: .whitespaces).isEmpty
        }
    }
}

// MARK: - Dictation: record, then transcribe with the chosen engine

@Observable @MainActor
final class Dictation {
    enum Phase: Equatable {
        case idle
        case recording
        case transcribing
        /// Kept with the recording so a retry needs no new take.
        case failed(String)
    }

    static let shared = Dictation()
    static let nothingHeard = String(localized: "Nothing heard.")

    /// Takes live here until their text is out: one left behind (the app was closed or
    /// updated mid-way) can still be transcribed on the next launch.
    static let takes: URL = PrivateFolder.prepare(
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("takes"))

    /// A take on its way to text, or failed on the way, and the session it is for.
    struct Job {
        let id = UUID()
        let take: URL
        var phase: Phase
        /// The app the text goes to if the session's screen is closed by then: the one on
        /// screen when the take was done, with the Mac it was paired with.
        weak var app: AppModel?
        var mac: MacStorage? = nil
        /// The transcription, stopped by Cancel.
        var run: Task<Void, Never>?
        /// Its computer is getting the speech model ready: how much of it is there (0…1).
        var preparing: Double?
    }

    /// A take for an engine: the file, and for the computer, whose it is and where to say how
    /// it gets on.
    struct Take {
        let file: URL
        let engine: VoiceEngine
        /// The session it is for: its computer reads it.
        let session: String
        /// The app whose links reach that computer.
        let app: AppModel?
        /// The computer is getting its speech model ready (how much is there), or reads the take (nil).
        let preparing: @MainActor @Sendable (Double?) -> Void
    }

    /// The session recording now. There is one microphone, so one recording at a time; once
    /// it is done its take becomes that session's job and the microphone is free for the next.
    private(set) var owner: String?
    /// The recorder is running (`owner`'s).
    private(set) var recording = false
    /// Takes transcribing or failed, one per session. They go on when their session's screen
    /// closes: the text goes to the session all the same (`deliver`).
    private(set) var jobs: [String: Job] = [:]
    /// A take from an earlier run whose text never came out.
    private(set) var leftover: URL?

    /// The composers on screen, by session: one takes the text into its field.
    @ObservationIgnored private var listeners: [String: (id: UUID, take: (String) -> Void)] = [:]
    /// Speech to text with the engine chosen when the take was done, unless a test says otherwise.
    @ObservationIgnored var transcriber: (Take) async throws -> String = Dictation.transcribeWithEngine
    /// Whisper on the phone runs one take at a time: the next waits for this one.
    @ObservationIgnored private var lastLocal: Task<Void, Never>?

    private init() {
        let fm = FileManager.default
        let files = (try? fm.contentsOfDirectory(at: Self.takes, includingPropertiesForKeys: [.contentModificationDateKey])) ?? []
        let dated = files.compactMap { u -> (URL, Date)? in
            guard let d = try? u.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate else { return nil }
            return (u, d)
        }
        // A day later it is no longer what you meant to say.
        for (u, d) in dated where Date().timeIntervalSince(d) > 86_400 { try? fm.removeItem(at: u) }
        leftover = dated.filter { Date().timeIntervalSince($0.1) <= 86_400 && ((try? fm.attributesOfItem(atPath: $0.0.path)[.size] as? Int) ?? 0) > 8_000 }
            .max { $0.1 < $1.1 }?.0
    }

    /// The phase as `session` sees it: its recording, or its take on the way to text.
    func phase(for session: String) -> Phase {
        if recording && owner == session { return .recording }
        return jobs[session]?.phase ?? .idle
    }

    /// How much of the speech model `session`'s computer has while its take waits for it.
    func preparing(for session: String) -> Double? {
        guard let job = jobs[session], job.phase == .transcribing else { return nil }
        return job.preparing
    }

    /// Some take is being transcribed.
    var transcribing: Bool { jobs.values.contains { $0.phase == .transcribing } }

    /// The composer of `session` is on screen and takes its text; `id` tells one composer from
    /// another of the same session (the new one may appear before the old one goes).
    func listen(_ session: String, id: UUID, take: @escaping (String) -> Void) {
        listeners[session] = (id, take)
    }

    func stopListening(_ session: String, id: UUID) {
        if listeners[session]?.id == id { listeners[session] = nil }
    }

    /// Transcribes the leftover take for `session`, as if it had just been recorded there.
    func recover(for session: String) {
        guard let l = leftover, jobs[session]?.phase != .transcribing else { return }
        leftover = nil
        transcribe(l, for: session)
    }

    /// Forgets the leftover take.
    func discardLeftover() {
        if let l = leftover { try? FileManager.default.removeItem(at: l) }
        leftover = nil
    }
    private(set) var started = Date()
    /// Recent levels, newest last. Not observed: the bars redraw every frame on their own
    /// (see `RecordingBar`), so a sample does not make SwiftUI recompute anything.
    @ObservationIgnored private(set) var levels: [Float] = Array(repeating: 0, count: 24)
    /// When the newest level came in: the bars glide between samples.
    @ObservationIgnored private(set) var sampledAt = Date()

    private var recorder: AVAudioRecorder?
    private var meter: Timer?
    /// The take being recorded.
    private var take: URL?
    /// Bumped when a recording is cancelled: a start still asking for the microphone does not
    /// record.
    private var generation = 0
    /// Between the tap and recording (the microphone permission is asked meanwhile): a second
    /// tap then does nothing, so there is one recorder and one meter.
    private var starting = false

    func start(for session: String) async {
        guard !recording, !starting, jobs[session]?.phase != .transcribing else { return }
        starting = true
        defer { starting = false }
        let mine = generation
        owner = session
        // A failed take of this session gives way to the new one.
        if let old = jobs.removeValue(forKey: session) { try? FileManager.default.removeItem(at: old.take) }
        #if DEBUG
        if Self.fake != nil {
            startFake()
            return
        }
        #endif
        guard await AVAudioApplication.requestRecordPermission() else {
            guard mine == generation else { return }
            owner = nil
            jobs[session] = Job(take: Self.takes.appendingPathComponent("none.wav"),
                                phase: .failed(String(localized: "Allow the microphone in Settings.")))
            Telemetry.shared.track(.dictationFailed(engine: VoiceSettings.shared.engine, seconds: nil, from: .app, reason: .microphone))
            return
        }
        // Cancelled (the screen closed) while the permission was asked.
        guard mine == generation else { return }
        do {
            let audio = AVAudioSession.sharedInstance()
            try audio.setCategory(.playAndRecord, mode: .spokenAudio, options: [.defaultToSpeaker, .allowBluetoothHFP])
            try audio.setActive(true)
            discardLeftover()
            let url = Self.takes.appendingPathComponent("dictation-\(UUID().uuidString).wav")
            let settings: [String: Any] = [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16_000,
                                           AVNumberOfChannelsKey: 1, AVLinearPCMBitDepthKey: 16,
                                           AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false]
            let r = try AVAudioRecorder(url: url, settings: settings)
            r.isMeteringEnabled = true
            guard r.record() else { throw VoiceError.message(String(localized: "Couldn't record.")) }
            recorder = r
            take = url
            began()
            LocalWhisper.shared.preload()
        } catch {
            AppModel.log.notice("dictation: recording failed: \(String(describing: error), privacy: .public)")
            owner = nil
            jobs[session] = Job(take: Self.takes.appendingPathComponent("none.wav"), phase: .failed(error.localizedDescription))
        }
    }

    /// The recorder runs: the bars start from silence and the meter ticks.
    private func began() {
        started = Date()
        levels = Array(repeating: 0, count: levels.count)
        recording = true
        // Common modes: it keeps ticking while a finger is on the screen.
        meter?.invalidate()
        let t = Timer(timeInterval: Self.sampleEvery, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.sample() }
        }
        RunLoop.main.add(t, forMode: .common)
        meter = t
    }

    private func sample() {
        #if DEBUG
        // A fake dictation has no microphone: bars like a voice, for the screenshots.
        if recorder == nil, Self.fake != nil {
            let t = Date().timeIntervalSince(started)
            levels.removeFirst()
            levels.append(Float(0.15 + 0.7 * abs(sin(t * 5.3) * sin(t * 1.9 + 0.4))))
            sampledAt = Date()
            return
        }
        #endif
        guard let r = recorder else { return }
        r.updateMeters()
        let db = r.averagePower(forChannel: 0)
        let now = max(0, min(1, (db + 50) / 50))
        levels.removeFirst()
        levels.append(now)
        sampledAt = Date()
    }

    static let sampleEvery: TimeInterval = 0.05

    /// Stops recording and sends the take off to be transcribed; the text comes to the session
    /// later, wherever you are by then.
    func finish(for session: String) {
        guard recording, owner == session, let t = take else { return }
        stopRecorder()
        take = nil
        owner = nil
        transcribe(t, for: session)
    }

    func retry(for session: String) {
        guard let job = jobs[session], case .failed = job.phase else { return }
        // Nothing was recorded (the microphone was refused): back to the microphone button.
        guard FileManager.default.fileExists(atPath: job.take.path) else {
            jobs[session] = nil
            return
        }
        transcribe(job.take, for: session)
    }

    #if DEBUG
    /// Demo screenshots: MAU_DEMO_DICTATION=recording | transcribing | compiling.
    func demo(_ name: String, for session: String) {
        started = Date().addingTimeInterval(-7)
        levels = (0..<levels.count).map { i in Float(0.15 + 0.7 * abs(sin(Double(i) * 0.7))) }
        if name == "recording" {
            owner = session
            recording = true
        } else {
            jobs[session] = Job(take: Self.takes.appendingPathComponent("demo.wav"), phase: .transcribing)
        }
        // "compiling": the first take after an install, the model still compiling.
        if name == "compiling" {
            VoiceSettings.shared.engine = .local
            LocalWhisper.shared.demoCompiling()
        }
    }

    /// UI tests: MAU_FAKE_DICTATION="<text>|<seconds>[|<ready>]" records nothing (no
    /// microphone) and "transcribes" every take to the text after that many seconds. On the
    /// computer the demo's computer first gets its speech model ready for `ready` seconds; a real
    /// computer is sent the text spoken by the phone's voice.
    static let fake: (text: String, seconds: Double, ready: Double)? = {
        guard let v = ProcessInfo.processInfo.environment["MAU_FAKE_DICTATION"] else { return nil }
        let parts = v.split(separator: "|", maxSplits: 2).map(String.init)
        return (parts[0], parts.count > 1 ? Double(parts[1]) ?? 3 : 3, parts.count > 2 ? Double(parts[2]) ?? 0 : 0)
    }()

    private func startFake() {
        guard let fake = Self.fake else { return }
        let url = Self.takes.appendingPathComponent("dictation-\(UUID().uuidString).wav")
        FileManager.default.createFile(atPath: url.path, contents: Data(count: 44))
        take = url
        began()
        transcriber = { take in
            guard take.engine == .computer else {
                try await Task.sleep(for: .seconds(fake.seconds))
                return fake.text
            }
            // The computer's own way: the demo's plays it, a real one hears the text spoken.
            if take.app?.isDemo == false { try await FakeSpeech.say(fake.text, into: take.file) }
            return try await Dictation.transcribeWithEngine(take)
        }
    }
    #endif

    /// Throws away the recording, if it is `session`'s (its screen closed or its Cancel), and
    /// a start still asking for the microphone. Its takes already on the way to text go on.
    func cancelRecording(for session: String) {
        guard owner == session else { return }
        generation += 1
        stopRecorder()
        if let take { try? FileManager.default.removeItem(at: take) }
        take = nil
        owner = nil
    }

    /// Cancel on `session`'s screen: its recording, or its take on the way to text, is dropped.
    func cancel(for session: String) {
        if owner == session {
            cancelRecording(for: session)
        } else if let job = jobs.removeValue(forKey: session) {
            job.run?.cancel()
            try? FileManager.default.removeItem(at: job.take)
        }
    }

    private func stopRecorder() {
        meter?.invalidate()
        meter = nil
        recorder?.stop()
        recorder = nil
        recording = false
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    /// Transcribes `take` for `session` in the background. The text goes to the session's
    /// composer if it is on screen, otherwise to the app (`AppModel.dictated`); a failure stays
    /// with the session for a retry. A take whose job was cancelled or replaced meanwhile is
    /// dropped.
    func transcribe(_ take: URL, for session: String) {
        let app = AppModel.current
        let job = Job(take: take, phase: .transcribing, app: app, mac: app?.list.storage)
        jobs[session] = job
        let engine = VoiceSettings.shared.engine
        let transcriber = transcriber
        // Whisper on the phone: after the take before it. The computer (it reads its own in
        // turn) and OpenRouter: at once.
        let after = engine == .local ? lastLocal : nil
        let run = Task { @MainActor [weak self] in
            _ = await after?.value
            guard let self, self.jobs[session]?.id == job.id else { return }
            do {
                let text = try await transcriber(Take(file: take, engine: engine, session: session, app: app, preparing: { [weak self] ready in
                    self?.getting(ready, for: session, job: job.id)
                }))
                guard self.jobs[session]?.id == job.id else { return }
                Self.report(engine: engine, take: take, from: .app, text: text)
                guard !text.isEmpty else {
                    AppModel.log.notice("dictation: nothing heard")
                    // What you said is still in the take: it stays for a retry, never gone unsaid.
                    self.jobs[session]?.phase = .failed(Self.nothingHeard)
                    self.jobs[session]?.preparing = nil
                    return
                }
                self.jobs[session] = nil
                KeptDictations.keep(take, text: text, engine: engine)
                self.deliver(text, to: session, job: job)
            } catch {
                AppModel.log.notice("dictation: transcription failed: \(String(describing: error), privacy: .private)")
                guard self.jobs[session]?.id == job.id else { return }
                self.jobs[session]?.phase = .failed(error.userMessage)
                self.jobs[session]?.preparing = nil
                Self.report(engine: engine, take: take, from: .app, error: error)
            }
        }
        jobs[session]?.run = run
        if engine == .local { lastLocal = run }
    }

    /// What the computer says of `job` while it waits: heard only while the job is still that one.
    private func getting(_ ready: Double?, for session: String, job: UUID) {
        guard let j = jobs[session], j.id == job, j.phase == .transcribing, j.preparing != ready else { return }
        jobs[session]?.preparing = ready
    }

    /// The text of a take: into the session's field when its composer is on screen, otherwise
    /// to the app, which sends it there. Dropped when that is no longer the same place: the app
    /// was replaced (the demo opened), the Mac paired anew (its session ids may mean other
    /// sessions now), or the session is gone.
    private func deliver(_ text: String, to session: String, job: Job) {
        if let l = listeners[session] {
            l.take(text)
        } else if let app = job.app, app === AppModel.current, app.list.storage === job.mac, app.info(session) != nil {
            app.dictated(text, into: session)
        } else {
            AppModel.log.notice("dictation: its session is gone, the text is dropped")
        }
    }

    /// The engine the take was done with.
    static func transcribeWithEngine(_ take: Take) async throws -> String {
        let settings = VoiceSettings.shared
        switch take.engine {
        case .local: return try await LocalWhisper.shared.transcribe(fileURL: take.file)
        case .computer:
            guard let app = take.app else { throw MauError.Unpaired }
            return try await app.transcribe(take.file, for: take.session, preparing: take.preparing)
        case .openRouter: return try await OpenRouter.transcribe(fileURL: take.file, key: settings.apiKey, model: settings.model)
        }
    }

    /// `dictation_completed` or `dictation_failed`: the engine, how long the take was (from the
    /// size of its 16 kHz 16-bit mono WAV), from the app or the watch. Never the text.
    static func report(engine: VoiceEngine, take: URL, from: Telemetry.SpeechSource, text: String? = nil, error: Error? = nil) {
        let bytes = (try? FileManager.default.attributesOfItem(atPath: take.path)[.size] as? Int) ?? 0
        let seconds = Telemetry.SpeechLength(seconds: Double(max(0, bytes - 44)) / 32_000)
        if let error {
            Telemetry.shared.track(.dictationFailed(engine: engine, seconds: seconds, from: from, reason: .error(Telemetry.Reason(error))))
        } else if (text ?? "").isEmpty {
            Telemetry.shared.track(.dictationFailed(engine: engine, seconds: seconds, from: from, reason: .empty))
        } else {
            Telemetry.shared.track(.dictationCompleted(engine: engine, seconds: seconds, from: from))
        }
    }

    /// What is in the field with what was said after it.
    static func append(_ spoken: String, to text: String) -> String {
        text.isEmpty ? spoken : text + (text.hasSuffix(" ") || text.hasSuffix("\n") ? "" : " ") + spoken
    }
}

// MARK: - Kept for training

/// Dictations with their text, waiting here until the Mac has them
/// (~/.config/mau/dictations there).
@MainActor
enum KeptDictations {
    struct Meta: Codable {
        var at: Int64
        var text: String
        var engine: String
    }

    static let dir: URL = PrivateFolder.prepare(
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("kept"))

    /// At most this many wait for the Mac (a minute of speech is about 2 MB); the oldest go
    /// first.
    static let backlog = 100

    weak static var app: AppModel?
    private static var flushing = false

    /// Keeps a transcribed take if the setting is on, otherwise deletes it.
    static func keep(_ take: URL, text: String, engine: VoiceEngine) {
        let fm = FileManager.default
        guard VoiceSettings.shared.keepRecordings, !text.isEmpty else {
            try? fm.removeItem(at: take)
            return
        }
        let recorded = (try? take.resourceValues(forKeys: [.creationDateKey]).creationDate) ?? Date()
        let id = UUID().uuidString
        let meta = Meta(at: Int64(recorded.timeIntervalSince1970 * 1000), text: text, engine: engine.rawValue)
        do {
            try fm.moveItem(at: take, to: dir.appendingPathComponent("\(id).wav"))
            try JSONEncoder().encode(meta).write(to: dir.appendingPathComponent("\(id).json"),
                                                 options: [.atomic, .completeFileProtectionUnlessOpen])
        } catch {
            AppModel.log.notice("dictation: not kept: \(String(describing: error), privacy: .private)")
            try? fm.removeItem(at: take)
        }
        trim()
        flush()
    }

    /// What waits, oldest first, by id.
    private static func waiting() -> [(id: String, meta: Meta)] {
        let fm = FileManager.default
        let metas = ((try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)) ?? [])
            .filter { $0.pathExtension == "json" }
        return metas.compactMap { url -> (String, Meta)? in
            // Unreadable (the phone is locked): it waits. Unreadable once read: it goes.
            guard let data = try? Data(contentsOf: url) else { return nil }
            guard let m = try? JSONDecoder().decode(Meta.self, from: data) else {
                drop(url.deletingPathExtension().lastPathComponent)
                return nil
            }
            return (url.deletingPathExtension().lastPathComponent, m)
        }
        .sorted { $0.1.at < $1.1.at }
    }

    private static func drop(_ id: String) {
        try? FileManager.default.removeItem(at: dir.appendingPathComponent("\(id).wav"))
        try? FileManager.default.removeItem(at: dir.appendingPathComponent("\(id).json"))
    }

    /// Lets the oldest go beyond `backlog` (a Mac that has been away for long).
    private static func trim() {
        let all = waiting()
        for (id, _) in all.prefix(max(0, all.count - backlog)) { drop(id) }
    }

    /// Hands what is waiting to the Mac, oldest first. One the Mac refuses goes (it would be
    /// refused every time and hold up the rest); when the Mac is not reached, all of them wait
    /// for the next time.
    static func flush() {
        // Locked: the files cannot be read.
        guard !flushing, let app, UIApplication.shared.isProtectedDataAvailable else { return }
        let pending = waiting()
        guard !pending.isEmpty else { return }
        flushing = true
        Task {
            defer { flushing = false }
            for (id, m) in pending {
                let wav = dir.appendingPathComponent("\(id).wav")
                guard FileManager.default.fileExists(atPath: wav.path) else {
                    drop(id)
                    continue
                }
                do {
                    try await app.keepDictation(id: id, at: m.at, text: m.text, engine: m.engine, path: wav.path)
                } catch MauError.Rejected(let message) {
                    AppModel.log.notice("dictation: the host refused a kept one, dropped: \(message, privacy: .private)")
                } catch MauError.Failed(let message) {
                    // Something about this one (the file, the Mac's disk): the next is tried, and
                    // it is again next time.
                    AppModel.log.notice("dictation: a kept one failed: \(message, privacy: .private)")
                    continue
                } catch {
                    AppModel.log.notice("dictation: kept ones wait: \(String(describing: error), privacy: .private)")
                    return
                }
                drop(id)
            }
        }
    }
}

enum VoiceError: LocalizedError {
    case message(String)
    var errorDescription: String? { if case .message(let m) = self { m } else { nil } }
}

// MARK: - OpenRouter

enum OpenRouter {
    static let prompt = """
    Transcribe this dictation from a software developer to a coding agent. Write exactly what \
    was said, in the language it was said: often Russian with English technical terms, which \
    stay in Latin script as they are normally written (pull request, tmux, API, Claude). Add \
    punctuation. Output only the transcript. If there is no speech, output nothing.
    """

    static func transcribe(fileURL: URL, key: String, model: String) async throws -> String {
        let audio = try Data(contentsOf: fileURL).base64EncodedString()
        let body: [String: Any] = [
            "model": model,
            "temperature": 0,
            "messages": [
                ["role": "system", "content": prompt],
                ["role": "user", "content": [["type": "input_audio", "input_audio": ["data": audio, "format": "wav"]]]],
            ],
        ]
        var req = URLRequest(url: URL(string: "https://openrouter.ai/api/v1/chat/completions")!)
        req.httpMethod = "POST"
        req.timeoutInterval = 60
        req.setValue("Bearer \(key.trimmingCharacters(in: .whitespaces))", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("Mau", forHTTPHeaderField: "X-Title")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: req)
        let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        if let status = (response as? HTTPURLResponse)?.statusCode, status >= 300 {
            let message = (json?["error"] as? [String: Any])?["message"] as? String ?? "HTTP \(status)"
            throw VoiceError.message("OpenRouter: \(message)")
        }
        let choices = json?["choices"] as? [[String: Any]]
        let text = (choices?.first?["message"] as? [String: Any])?["content"] as? String ?? ""
        return LocalWhisper.clean(text)
    }
}

// MARK: - Whisper on the phone

/// Whisper large-v3 turbo through WhisperKit. The model (about 630 MB) is downloaded once;
/// the first load compiles it for the Neural Engine, which takes a while and is cached.
@Observable @MainActor
final class LocalWhisper {
    enum State: Equatable {
        case notDownloaded
        /// On the phone, not loaded (it loads when dictation is near: see `preload`).
        case downloaded
        /// The Mac is fetching the model from Hugging Face: bytes it has of the total.
        case macFetching(UInt64, UInt64)
        /// The phone is copying it from the Mac.
        case copying(UInt64, UInt64)
        /// Loading; the first time also compiling it for this iPhone's Neural Engine.
        case preparing
        case ready
        case failed(String)
    }

    /// Fetches through the Mac: the Mac's network reaches Hugging Face when the phone's may
    /// not, and the copy over our link resumes where it stopped.
    weak var app: AppModel?
    /// Where the Mac gets the model, for the settings screen.
    private(set) var source = "huggingface.co/argmaxinc/whisperkit-coreml"
    /// For the copy speed.
    private(set) var copyStarted: (Date, UInt64)?
    static let size: UInt64 = 626_718_238

    static let shared = LocalWhisper()
    static let model = "large-v3-v20240930_626MB"
    private static let folderKey = "voice.modelFolder"

    private(set) var state: State = .notDownloaded
    /// When the load under way began, and whether it compiles the model (the first load of a
    /// build or a copy). Core ML tells nothing of a compile's progress: the bar is time against
    /// how long the last compile took on this phone (`expectedLoad`).
    private(set) var loadStarted: Date?
    private(set) var compiling = false
    private static let compileSecondsKey = "voice.compileSeconds"
    var expectedLoad: TimeInterval {
        let last = UserDefaults.standard.double(forKey: Self.compileSecondsKey)
        return compiling ? (last > 5 ? last : 80) : 3
    }
    private var pipe: WhisperKit?
    /// How long the last load and transcription took (for the log).
    private(set) var timings = ""
    private var preparation: Task<Void, Never>?
    private let directory = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("Models", isDirectory: true)

    private init() {
        if modelFolder != nil { state = .downloaded }
    }

    var isDownloaded: Bool { modelFolder != nil }

    /// The copied model, once complete. The key only says the copy finished: the folder is
    /// found by name, since the app's own path changes with every install.
    private var modelFolder: URL? {
        guard UserDefaults.standard.object(forKey: Self.folderKey) != nil else { return nil }
        return FileManager.default.fileExists(atPath: folder.path) ? folder : nil
    }

    private var folder: URL { directory.appendingPathComponent(Self.variant, isDirectory: true) }

    /// Loads a downloaded model when dictation is near (the field is focused, the mic pressed):
    /// loading takes a couple of seconds, and a minute after an update or when iOS cleared its
    /// compiled copy. It holds about 630 MB, so it is not loaded before then.
    func preload() {
        guard VoiceSettings.shared.engine == .local, isDownloaded else { return }
        prepare()
    }

    /// The first load after an update compiles the model for this phone: 80 s measured on an
    /// iPhone 17 Pro Max, against 1.7 s after that. Done at the first launch of a new build, not
    /// when you first speak; only while the app is on screen: in the background (a launch for a
    /// notification's reply or the watch) iOS would stop the app long before it is done.
    func warmAfterUpdate() {
        guard UIApplication.shared.applicationState == .active,
              UserDefaults.standard.string(forKey: Self.compiledKey) != Self.build else { return }
        AppModel.log.notice("whisper: compiling for build \(Self.build, privacy: .public)")
        preload()
    }

    private static let compiledKey = "voice.compiledFor"
    /// The build whose first load `firstLoadKey` holds the start of (unix seconds).
    private static let firstLoadBuildKey = "voice.firstLoadFor"
    private static let firstLoadKey = "voice.firstLoadAt"
    /// This install: iOS drops the compiled model with every new binary, even one with the same
    /// build number (installs from Xcode), so the binary's date counts too.
    private static var build: String {
        let number = Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? ""
        let date = Bundle.main.executableURL.flatMap { try? $0.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate }
        return "\(number)-\(Int(date?.timeIntervalSince1970 ?? 0))"
    }

    /// Lets go of the loaded model (the app went to the background, memory is short), unless
    /// a transcription is using it. A load under way cannot be stopped: what it loads goes when
    /// it is done. A copy from the Mac carries on with the time iOS gives it, and later resumes
    /// where it stopped.
    func unload() {
        guard pipe != nil else {
            if preparation != nil { releaseWhenLoaded = true }
            return
        }
        guard !inUse else { return }
        pipe = nil
        if isDownloaded { state = .downloaded }
        AppModel.log.notice("whisper: unloaded")
    }

    /// A transcription runs or waits for the model.
    private var inUse: Bool { waiting > 0 || Dictation.shared.transcribing }

    #if DEBUG
    func demoCompiling() {
        state = .preparing
        compiling = true
        loadStarted = Date().addingTimeInterval(-30)
        preparation = Task {}
    }
    #endif

    /// Still loading: dictation waits for it.
    var loading: Bool {
        pipe == nil && (state == .preparing || preparation != nil)
    }

    /// Downloads the model if needed and loads it. Safe to call repeatedly: there is only ever
    /// one preparation (a second copy or load of 630 MB alongside would be too much for the
    /// phone), and only it lets go of its handle when it ends.
    func prepare() {
        releaseWhenLoaded = false
        guard preparation == nil, pipe == nil else { return }
        // Set at once: callers waiting on the state must not see "not downloaded" meanwhile.
        state = modelFolder == nil ? .macFetching(0, Self.size) : .preparing
        preparation = Task { [weak self] in
            await self?.runPreparation()
            self?.prepared()
        }
    }

    /// The preparation has ended: what was asked of it meanwhile happens now.
    private func prepared() {
        preparation = nil
        if removeWhenPrepared {
            removeWhenPrepared = false
            remove()
        } else if releaseWhenLoaded {
            releaseWhenLoaded = false
            unload()
        }
    }

    /// Asked while the preparation ran: let go of the model once it is loaded, or delete it.
    private var releaseWhenLoaded = false
    private var removeWhenPrepared = false
    /// Transcriptions waiting for the model (it is not let go under them).
    private var waiting = 0

    func remove() {
        guard preparation == nil else {
            // Files are being written, or loaded: they go once that has stopped.
            preparation?.cancel()
            removeWhenPrepared = true
            return
        }
        pipe = nil
        // Also a copy that stopped half way.
        try? FileManager.default.removeItem(at: folder)
        UserDefaults.standard.removeObject(forKey: Self.folderKey)
        state = .notDownloaded
    }

    private func runPreparation() async {
        /// The model is being copied from the Mac (`local_model_download` says how that ended).
        var fetching = false
        do {
            let folder: URL
            if let existing = modelFolder {
                folder = existing
            } else {
                fetching = true
                // Going to the background does not stop the copy: it carries on while iOS gives
                // it time; stopped, the next one resumes the files where they end.
                let held = BackgroundTime(name: "speech model copy")
                defer { held.end() }
                folder = try await fetchThroughMac()
                fetching = false
                UserDefaults.standard.set(true, forKey: Self.folderKey)
                Telemetry.shared.track(.localModelDownload(.done))
            }
            compiling = UserDefaults.standard.string(forKey: Self.compiledKey) != Self.build
            let loadStarted = Date()
            self.loadStarted = loadStarted
            // When this build's loads began: a load cut short (the app closed mid-compile)
            // leaves copies the next one goes on using, so they count from the first try.
            if compiling, UserDefaults.standard.string(forKey: Self.firstLoadBuildKey) != Self.build {
                UserDefaults.standard.set(Self.build, forKey: Self.firstLoadBuildKey)
                UserDefaults.standard.set(loadStarted.timeIntervalSince1970, forKey: Self.firstLoadKey)
            }
            state = .preparing
            // No compile runs before ours starts: what one cut short left goes now, also when
            // this load is cut short in turn.
            await Task.detached(priority: .utility) { CompiledCache.clean(since: nil, partialsBefore: loadStarted) }.value
            let config = WhisperKitConfig(model: Self.model, downloadBase: directory, modelFolder: folder.path,
                                          verbose: false, logLevel: .error, prewarm: true, load: true, download: false)
            // The first load after a copy compiles the model for this phone and can fail once
            // (memory, a busy Neural Engine): try again before giving up.
            do {
                pipe = try await WhisperKit(config)
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                AppModel.log.notice("whisper: first load failed, retrying: \(String(describing: error), privacy: .public)")
                try await Task.sleep(for: .seconds(1))
                pipe = try await WhisperKit(config)
            }
            let took = Date().timeIntervalSince(loadStarted)
            timings += String(format: "load %.1f s\n", took)
            if compiling { UserDefaults.standard.set(took, forKey: Self.compileSecondsKey) }
            UserDefaults.standard.set(Self.build, forKey: Self.compiledKey)
            AppModel.log.notice("whisper: loaded in \(took, format: .fixed(precision: 1)) s")
            state = .ready
            let mark = UserDefaults.standard.double(forKey: Self.firstLoadKey)
            let since = mark > 0 ? Date(timeIntervalSince1970: mark) : nil
            Task.detached(priority: .utility) { CompiledCache.clean(since: since, partialsBefore: loadStarted) }
        } catch is CancellationError {
            AppModel.log.notice("whisper: cancelled")
            if fetching { Telemetry.shared.track(.localModelDownload(.cancelled)) }
            state = modelFolder == nil ? .notDownloaded : .downloaded
        } catch {
            // Never delete 626 MB over a failed load: the copy resumes and checks sizes anyway.
            AppModel.log.notice("whisper: \(String(describing: error), privacy: .private)")
            if fetching {
                Telemetry.shared.track(.localModelDownload(.failed(Telemetry.Reason(error))))
            }
            state = .failed(error.userMessage)
        }
    }

    private static let variant = "openai_whisper-large-v3-v20240930_626MB"

    private func fetchThroughMac() async throws -> URL {
        guard let app else { throw VoiceError.message(String(localized: "Connect a computer first.")) }
        let folder = self.folder
        // Too big for iCloud backups; it comes back from the Mac.
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        var excluded = folder
        try? excluded.setResourceValues(values)
        // 1. The Mac gets the files (or already has them).
        var info = try await app.modelInfo(Self.variant)
        while !info.ready {
            source = info.source
            if let e = info.error { throw VoiceError.message(String(localized: "Host: \(e)")) }
            state = .macFetching(info.done, max(info.total, Self.size))
            try await Task.sleep(for: .seconds(1))
            info = try await app.modelInfo(Self.variant)
        }
        source = info.source
        // 2. Copy them here, resuming partial files.
        let total = info.total
        var base: UInt64 = 0
        let fm = FileManager.default
        func size(_ url: URL) -> UInt64 { ((try? fm.attributesOfItem(atPath: url.path))?[.size] as? UInt64) ?? 0 }
        let start = info.files.reduce(UInt64(0)) { $0 + min(size(folder.appendingPathComponent($1.path)), $1.size) }
        copyStarted = (Date(), start)
        state = .copying(start, total)
        for f in info.files {
            let dest = folder.appendingPathComponent(f.path)
            var have = size(dest)
            if have > f.size {
                try fm.removeItem(at: dest)
                have = 0
            }
            if have < f.size {
                try fm.createDirectory(at: dest.deletingLastPathComponent(), withIntermediateDirectories: true)
                if !fm.fileExists(atPath: dest.path) { fm.createFile(atPath: dest.path, contents: nil) }
                let done = base
                let progress = CopyProgress { [weak self] now in
                    Task { @MainActor in self?.state = .copying(done + now, total) }
                }
                let got = try await app.fetchModelFile(Self.variant, path: f.path, offset: have, dest: dest.path, progress: progress)
                guard got == f.size else { throw VoiceError.message(String(localized: "\(f.path) arrived incomplete.")) }
            }
            base += f.size
            state = .copying(base, total)
        }
        copyStarted = nil
        return folder
    }

    func transcribe(fileURL: URL) async throws -> String {
        let path = fileURL.path
        let audio = try await Task.detached(priority: .userInitiated) {
            Self.padded(try AudioProcessor.loadAudioAsFloatArray(fromPath: path))
        }.value
        do {
            return try await run(try await loaded(), audio)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            // After a long sleep iOS may have taken back what the loaded model held on the
            // Neural Engine: load it afresh and try once more.
            AppModel.log.notice("whisper: transcription failed, reloading: \(String(describing: error), privacy: .public)")
            pipe = nil
            return try await run(try await loaded(), audio)
        }
    }

    /// The loaded model, loading it if needed. A load in progress is waited for (the first one
    /// compiles the model); a failed load gets one more go before the error reaches you.
    private func loaded() async throws -> WhisperKit {
        waiting += 1
        defer { waiting -= 1 }
        prepare()
        var retried = false
        while pipe == nil {
            switch state {
            case .failed(let m):
                if retried { throw VoiceError.message(m) }
                if preparation != nil {
                    // The failed load is still winding down.
                    try await Task.sleep(for: .milliseconds(200))
                } else {
                    retried = true
                    prepare()
                }
            case .notDownloaded: throw VoiceError.message(String(localized: "Download the speech model first."))
            default:
                if preparation == nil { prepare() }
                try await Task.sleep(for: .milliseconds(200))
            }
        }
        guard let pipe else { throw VoiceError.message(String(localized: "Download the speech model first.")) }
        return pipe
    }

    private func run(_ pipe: WhisperKit, _ audio: [Float]) async throws -> String {
        let started = Date()
        defer {
            let took = Date().timeIntervalSince(started)
            timings += String(format: "decode %.1f s of audio in %.1f s\n", Double(audio.count) / 16_000, took)
            AppModel.log.notice("whisper: \(Double(audio.count) / 16_000, format: .fixed(precision: 1)) s of audio in \(took, format: .fixed(precision: 1)) s")
        }
        let text = try await read(pipe, audio, sureOfFirstWord: false)
        // Nothing at all: with the limit on the first word an unsure "it ends here" is tried anew.
        return text.isEmpty ? try await read(pipe, audio, sureOfFirstWord: true) : text
    }

    private func read(_ pipe: WhisperKit, _ audio: [Float], sureOfFirstWord: Bool) async throws -> String {
        let languages = Self.languages()
        var results = try await pipe.transcribe(audioArray: audio, decodeOptions:
            Self.options(language: languages.count == 1 ? languages[0] : nil, sureOfFirstWord: sureOfFirstWord))
        if languages.count > 1, let detected = results.first?.language, !languages.contains(detected) {
            results = try await pipe.transcribe(audioArray: audio, decodeOptions: Self.options(language: languages[0], sureOfFirstWord: sureOfFirstWord))
        }
        return Self.joined(results.flatMap(\.segments).map(\.text))
    }

    /// The windows of a take as one text, without what Whisper invents in a quiet one.
    nonisolated static func joined(_ windows: [String]) -> String {
        windows.map(clean).filter { !$0.isEmpty }.joined(separator: " ")
    }

    /// WhisperKit leaves the last second undecoded; trailing silence makes room for short takes.
    nonisolated static func padded(_ audio: [Float], minimumSeconds: Double = 2) -> [Float] {
        let minimum = Int(Double(WhisperKit.sampleRate) * minimumSeconds)
        guard audio.count < minimum else { return audio }
        return audio + [Float](repeating: 0, count: minimum - audio.count)
    }

    static func options(language: String?, sureOfFirstWord: Bool = false) -> DecodingOptions {
        var options = DecodingOptions(task: .transcribe, language: language, temperature: 0,
                                      usePrefillPrompt: true, detectLanguage: language == nil,
                                      skipSpecialTokens: true, withoutTimestamps: true)
        // Unsure of the first word, WhisperKit throws the whole take away and answers with
        // nothing. A doubtful word can be mended; a take that is gone has to be said again.
        if !sureOfFirstWord { options.firstTokenLogProbThreshold = nil }
        return options
    }

    /// The phone's preferred languages as Whisper codes, most preferred first.
    static func languages(preferred: [String] = Locale.preferredLanguages) -> [String] {
        var seen: [String] = []
        for identifier in preferred {
            guard let code = Locale(identifier: identifier).language.languageCode?.identifier,
                  !seen.contains(code) else { continue }
            seen.append(code)
        }
        return seen.isEmpty ? ["en"] : seen
    }

    /// Whisper invents these on silence or noise; they are never what was said.
    nonisolated static let hallucinations: Set<String> = [
        "продолжение следует", "субтитры сделал dimatorzok", "субтитры создавал dimatorzok",
        "спасибо за просмотр", "редактор субтитров а синецкая корректор а егорова",
        "thank you for watching", "thanks for watching", "you", "sigh", "music", "музыка",
    ]

    nonisolated static func clean(_ text: String) -> String {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let key = trimmed.lowercased()
            .replacingOccurrences(of: #"[^\p{L}\p{N}\s]"#, with: "", options: .regularExpression)
            .replacingOccurrences(of: #"\s+"#, with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespaces)
        return hallucinations.contains(key) ? "" : trimmed
    }
}

#if DEBUG
extension LocalWhisper {
    /// MAU_TRANSCRIBE_FILE=<wav> (relative to Documents): transcribe it twice with the local
    /// model and write the timings to Documents/transcribe.txt (read it with devicectl).
    static func debugTranscribe() {
        guard let name = ProcessInfo.processInfo.environment["MAU_TRANSCRIBE_FILE"] else { return }
        let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let url = name.hasPrefix("/") ? URL(fileURLWithPath: name) : docs.appendingPathComponent(name)
        Task { @MainActor in
            var report = ""
            for run in 1...2 {
                let started = Date()
                do {
                    let text = try await shared.transcribe(fileURL: url)
                    report += "run \(run): \(String(format: "%.1f", Date().timeIntervalSince(started))) s: \(text)\n"
                } catch {
                    report += "run \(run) failed: \(error)\n"
                }
            }
            report += shared.timings
            AppModel.log.notice("\(report, privacy: .public)")
            try? report.write(to: docs.appendingPathComponent("transcribe.txt"), atomically: true, encoding: .utf8)
        }
    }
}
#endif

#if DEBUG
/// MAU_FAKE_DICTATION with a real computer (the phone tour): the text in the phone's own voice,
/// as the take, so the computer has speech to read.
@MainActor
enum FakeSpeech {
    private static let synthesizer = AVSpeechSynthesizer()

    /// The buffers as they come, off the main thread.
    private final class Sink: @unchecked Sendable {
        var file: AVAudioFile?
        var done = false
    }

    static func say(_ text: String, into take: URL) async throws {
        let raw = take.deletingPathExtension().appendingPathExtension("caf")
        defer { try? FileManager.default.removeItem(at: raw) }
        let utterance = AVSpeechUtterance(string: text)
        utterance.voice = AVSpeechSynthesisVoice(language: text.range(of: "\\p{Cyrillic}", options: .regularExpression) != nil ? "ru-RU" : "en-US")
        try await withCheckedThrowingContinuation { (c: CheckedContinuation<Void, Error>) in
            synthesizer.write(utterance, toBufferCallback: writer(raw, c))
        }
        try WatchLink.toWav(raw, take)
    }

    /// Writes the buffers into `raw` as they come, off the main actor (the synthesizer calls it
    /// on a queue of its own), and says when the last one is in.
    nonisolated private static func writer(_ raw: URL, _ c: CheckedContinuation<Void, Error>) -> AVSpeechSynthesizer.BufferCallback {
        let sink = Sink()
        return { buffer in
            guard !sink.done, let pcm = buffer as? AVAudioPCMBuffer else { return }
            do {
                if pcm.frameLength == 0 {
                    sink.file = nil
                    sink.done = true
                    return c.resume()
                }
                if sink.file == nil {
                    sink.file = try AVAudioFile(forWriting: raw, settings: pcm.format.settings,
                                                commonFormat: pcm.format.commonFormat, interleaved: pcm.format.isInterleaved)
                }
                try sink.file?.write(from: pcm)
            } catch {
                sink.file = nil
                sink.done = true
                c.resume(throwing: error)
            }
        }
    }
}
#endif

/// Hands the core's copy progress to Swift.
final class CopyProgress: Progress, @unchecked Sendable {
    private let update: @Sendable (UInt64) -> Void
    init(_ update: @escaping @Sendable (UInt64) -> Void) { self.update = update }
    func bytes(have: UInt64) { update(have) }
}

/// What the computer says of a take while it reads it, handed on to the app.
final class TakeNews: TranscribeListener {
    private let said: @Sendable (Double?) -> Void
    init(_ said: @escaping @Sendable (Double?) -> Void) { self.said = said }
    func preparing(done: UInt64, total: UInt64) { said(total > 0 ? min(1, Double(done) / Double(total)) : 0) }
    func transcribing() { said(nil) }
}

/// The speech model compiling for this phone: a bar of time against how long it took last time
/// (Core ML gives no progress of its own), and what is left.
struct SpeechModelProgress: View {
    /// In the composer: the bar is the capsule itself, filling up under one short line.
    var compact = false
    private let whisper = LocalWhisper.shared

    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.5)) { ctx in
            let elapsed = ctx.date.timeIntervalSince(whisper.loadStarted ?? ctx.date)
            let expected = whisper.expectedLoad
            let done = min(0.97, elapsed / expected)
            let left = Int((expected - elapsed).rounded(.up))
            if compact {
                HStack(spacing: 8) {
                    Text("Preparing speech model").foregroundStyle(.primary).lineLimit(1).minimumScaleFactor(0.8)
                    Spacer(minLength: 4)
                    (left > 1 ? Text("~\(left) s") : Text(verbatim: "…"))
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                .font(.subheadline)
                .padding(.horizontal, 16)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(alignment: .leading) {
                    GeometryReader { g in
                        Rectangle().fill(Palette.accent.opacity(0.25)).frame(width: g.size.width * done)
                    }
                }
                .clipShape(Capsule())
                .glass(in: Capsule())
                .animation(.linear(duration: 0.5), value: done)
                .accessibilityElement(children: .combine)
                .accessibilityValue(Text("\(Int(done * 100))%"))
                .accessibilityIdentifier("speech-model-progress")
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    ProgressView(value: done)
                    HStack {
                        Text("Preparing speech model")
                        Spacer(minLength: 8)
                        (left > 1 ? Text("~\(left) s") : Text("Almost done…")).monospacedDigit()
                    }
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                }
                .accessibilityIdentifier("speech-model-progress")
            }
        }
    }
}

/// Core ML's compiled copies of the speech model: `Library/Caches/<bundle id>/
/// com.apple.e5rt.e5bundlecache/<OS build>/<hash>/<copy>.bundle`, one hash folder per part of
/// the model per install of the app (seen on an iPhone: every install made new folders for
/// every part, none taken over; an install of the same build again leaves the older ones
/// until the next build). Old ones were never removed (half a gigabyte to 2.4 GB a build), and a
/// compile cut short leaves `<copy>.tmp.<n>` in its folder. iOS empties Caches only when the
/// disk is full, so they piled up by the gigabyte with each update.
enum CompiledCache {
    static var folder: URL? {
        guard let id = Bundle.main.bundleIdentifier else { return nil }
        return FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
            .appendingPathComponent(id, isDirectory: true)
            .appendingPathComponent("com.apple.e5rt.e5bundlecache", isDirectory: true)
    }

    /// This iOS's build ("23A341"), as the cache names its folder.
    static var osBuild: String? {
        let s = ProcessInfo.processInfo.operatingSystemVersionString
        guard let r = s.range(of: "Build ") else { return nil }
        return String(s[r.upperBound...].prefix { $0.isLetter || $0.isNumber })
    }

    /// What can go once no compile runs (`partialsBefore`: the start of this load, before it
    /// compiles, or its end).
    /// - Copies cut short (`.tmp`) from before then.
    /// - With `since` (when this build's first load began): the folders of earlier builds, once
    ///   this build has finished a copy of its own; copies from an earlier try of this build
    ///   (a load cut short) are newer than `since` and stay, as the next load goes on using them.
    /// - Another iOS's folder, once this one's has a finished copy.
    static func stale(in folder: URL, os: String?, since: Date?, partialsBefore: Date) -> [URL] {
        var out: [URL] = []
        let builds = children(of: folder)
        let current = builds.first { $0.lastPathComponent == os }
        let finished = { (part: URL) in children(of: part).contains { !isPartial($0) } }
        let currentHasCopy = current.map { children(of: $0).contains(where: finished) } ?? false
        let ours = since.map { since in
            builds.contains { children(of: $0).contains { (made($0) ?? .distantPast) >= since && finished($0) } }
        } ?? false
        for build in builds {
            if build != current, os != nil, currentHasCopy {
                out.append(build)
                continue
            }
            for part in children(of: build) {
                if ours, let since, (made(part) ?? .distantFuture) < since {
                    out.append(part)
                    continue
                }
                let entries = children(of: part)
                let partials = entries.filter { isPartial($0) && (made($0) ?? .distantFuture) < partialsBefore }
                // A folder with nothing but such leftovers goes whole.
                out += !partials.isEmpty && partials.count == entries.count ? [part] : partials
            }
        }
        return out
    }

    @discardableResult
    static func clean(in folder: URL? = folder, os: String? = osBuild, since: Date?, partialsBefore: Date) -> [URL] {
        guard let folder else { return [] }
        let gone = stale(in: folder, os: os, since: since, partialsBefore: partialsBefore)
        for url in gone { try? FileManager.default.removeItem(at: url) }
        if !gone.isEmpty { AppModel.log.notice("whisper: removed \(gone.count) old compiled copies") }
        return gone
    }

    /// A compile that has not finished (or never will).
    static func isPartial(_ url: URL) -> Bool { url.lastPathComponent.contains(".tmp") }

    private static func children(of url: URL) -> [URL] {
        (try? FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: nil)) ?? []
    }

    private static func made(_ url: URL) -> Date? {
        let v = try? url.resourceValues(forKeys: [.creationDateKey, .contentModificationDateKey])
        return v?.creationDate ?? v?.contentModificationDate
    }
}
