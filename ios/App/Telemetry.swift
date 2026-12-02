import Foundation
import UIKit

/// Anonymous usage counts, sent in batches to Aptabase (EU). The same client as VoiceFN's.
///
/// Only event names and small enumerated or bucketed properties ever leave the phone: never a
/// message, a transcript, a session's title, a path, the Mac's name or a key. That is checked by
/// type: what can be counted is `Event`, whose cases carry only flags and the enums below, each
/// a closed list of words. There is no user or device identifier; a session is a random number
/// that changes after an hour of inactivity, as in Aptabase's SDK. Off when the person turns it
/// off (the menu), and in tests and the demo: a launch with any `MAU_…` variable (UI tests,
/// `scripts/phone-test`) or as the unit tests host sends nothing.
@MainActor
final class Telemetry {
    static let shared = Telemetry()
    static let enabledKey = "shareUsageStatistics"
    /// Aptabase's App Key for Mau (eu.aptabase.com). Not a secret: every copy of the app has it.
    static let appKey = "A-EU-1872137933"
    private static let installDateKey = "telemetryInstallDate"
    private static let lastActiveDayKey = "telemetryLastActiveDay"

    /// A property's value as sent: a word from one of the enums below, or a flag.
    enum Value: Encodable, Equatable, Sendable {
        case string(String), bool(Bool)

        static func of<T: RawRepresentable>(_ word: T) -> Value where T.RawValue == String { .string(word.rawValue) }

        func encode(to encoder: Encoder) throws {
            var container = encoder.singleValueContainer()
            switch self {
            case .string(let value): try container.encode(value)
            case .bool(let value): try container.encode(value)
            }
        }
    }

    /// One event as Aptabase takes it.
    struct Record: Encodable, Equatable, Sendable {
        struct System: Encodable, Equatable, Sendable {
            var isDebug: Bool
            var locale: String
            var osName = "iOS"
            var osVersion: String
            var appVersion: String
            var appBuildNumber: String
            var sdkVersion = "mau-telemetry@1"
            var deviceModel: String
        }

        var timestamp: Date
        var sessionId: String
        var eventName: String
        var systemProps: System
        var props: [String: Value]
    }

    static let batchSize = 25
    static let queueLimit = 500
    private static let sessionTimeout: TimeInterval = 60 * 60

    private(set) var endpoint: URL?
    /// The demo is on screen: what happens in it is nobody's use of Mau, so nothing is counted.
    var paused = false
    private var key = ""
    private(set) var queue: [Record] = []
    private var sending = false
    private var timer: Timer?
    private var sessionId = Telemetry.newSessionId()
    private var lastEvent = Date()
    private let defaults: UserDefaults
    private let send: @Sendable (URLRequest) async throws -> Int

    init(defaults: UserDefaults = .standard,
         send: @escaping @Sendable (URLRequest) async throws -> Int = { request in
             let (_, response) = try await URLSession.shared.data(for: request)
             return (response as? HTTPURLResponse)?.statusCode ?? 0
         }) {
        self.defaults = defaults
        self.send = send
    }

    var isEnabled: Bool {
        get { defaults.object(forKey: Self.enabledKey) as? Bool ?? true }
        set {
            defaults.set(newValue, forKey: Self.enabledKey)
            if !newValue { queue.removeAll() }
        }
    }

    /// Starts sending, unless this launch is a test's (see the type's note).
    func start(environment: [String: String] = ProcessInfo.processInfo.environment) {
        guard !environment.keys.contains(where: { $0.hasPrefix("MAU_") && $0 != "MAU_TRACE" }),
              environment["XCTestConfigurationFilePath"] == nil else { return }
        recordInstallDate()
        configure(appKey: Self.appKey, host: nil)
        timer?.invalidate()
        let timer = Timer(timeInterval: 60, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.flush() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    func configure(appKey: String, host: String?) {
        endpoint = Self.endpoint(appKey: appKey, host: host)
        key = endpoint == nil ? "" : appKey
    }

    static func endpoint(appKey: String, host: String?) -> URL? {
        let parts = appKey.split(separator: "-")
        guard parts.count == 3, parts[0] == "A" else { return nil }
        let base: String?
        switch parts[1] {
        case "EU": base = "https://eu.aptabase.com"
        case "US": base = "https://us.aptabase.com"
        case "SH": base = host?.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
        default: base = nil
        }
        guard let base, !base.isEmpty else { return nil }
        return URL(string: base + "/api/v0/events")
    }

    func track(_ event: Event) {
        guard endpoint != nil, isEnabled, !paused else { return }
        let now = Date()
        if now.timeIntervalSince(lastEvent) > Self.sessionTimeout { sessionId = Self.newSessionId() }
        lastEvent = now
        queue.append(Record(timestamp: now, sessionId: sessionId, eventName: event.name, systemProps: Self.system, props: event.props))
        if queue.count > Self.queueLimit { queue.removeFirst(queue.count - Self.queueLimit) }
        if queue.count >= Self.batchSize { flush() }
    }

    /// Daily and weekly active users without any identifier: each phone reports `active_day` at
    /// most once per calendar day, remembered only here, with a coarse age since installation,
    /// so the count of these events per day, week or month is the number of active phones, and
    /// the age buckets show whether people keep coming back. Only called once the app is on
    /// screen: a launch in the background (a notification's reply, the watch) is not a use.
    func trackActiveDay(now: Date = Date(), calendar: Calendar = .current) {
        guard endpoint != nil, isEnabled, !paused else { return }
        let today = calendar.dateComponents([.year, .month, .day], from: now)
        let stamp = String(format: "%04d-%02d-%02d", today.year ?? 0, today.month ?? 0, today.day ?? 0)
        guard defaults.string(forKey: Self.lastActiveDayKey) != stamp else { return }
        let installed = recordInstallDate(now: now)
        let days = calendar.dateComponents([.day], from: calendar.startOfDay(for: installed),
                                           to: calendar.startOfDay(for: now)).day ?? 0
        defaults.set(stamp, forKey: Self.lastActiveDayKey)
        track(.activeDay(installAge: InstallAge(days: days)))
    }

    @discardableResult
    private func recordInstallDate(now: Date = Date()) -> Date {
        if let date = defaults.object(forKey: Self.installDateKey) as? Date { return date }
        defaults.set(now, forKey: Self.installDateKey)
        return now
    }

    /// Sends what is queued. A server error or a lost connection puts the batch back;
    /// a rejected request (4xx) is dropped, as Aptabase's SDK does.
    func flush() {
        guard !sending, let endpoint, !queue.isEmpty else { return }
        guard isEnabled else { queue.removeAll(); return }
        let batch = Array(queue.prefix(Self.batchSize))
        queue.removeFirst(batch.count)
        var request = URLRequest(url: endpoint)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue(key, forHTTPHeaderField: "App-Key")
        guard let body = try? Self.encoder.encode(batch) else { return }
        request.httpBody = body
        sending = true
        let send = self.send
        Task { [weak self] in
            let status = try? await send(request)
            guard let self else { return }
            self.sending = false
            if status.map({ $0 >= 500 }) ?? true {
                self.queue.insert(contentsOf: batch, at: 0)
                if self.queue.count > Self.queueLimit { self.queue.removeLast(self.queue.count - Self.queueLimit) }
            } else if !self.queue.isEmpty {
                self.flush()
            }
        }
    }

    /// Off to the background: what is queued goes now, with time asked for it (a phone may
    /// not come back to the app for days, or iOS ends it meanwhile).
    func flushInBackground() {
        guard endpoint != nil, !queue.isEmpty else { return }
        let held = BackgroundTime(name: "telemetry")
        flush()
        Task {
            for _ in 0..<20 where sending { try? await Task.sleep(for: .milliseconds(250)) }
            held.end()
        }
    }

    // MARK: System

    private static let system: Record.System = {
        let info = Bundle.main.infoDictionary ?? [:]
        let version = ProcessInfo.processInfo.operatingSystemVersion
        #if DEBUG
        let debug = true
        #else
        let debug = false
        #endif
        return Record.System(
            isDebug: debug,
            locale: Locale.current.language.languageCode?.identifier ?? "",
            osVersion: "\(version.majorVersion).\(version.minorVersion).\(version.patchVersion)",
            appVersion: info["CFBundleShortVersionString"] as? String ?? "",
            appBuildNumber: info["CFBundleVersion"] as? String ?? "",
            deviceModel: hardwareModel())
    }()

    /// "iPhone18,2"; a simulator says which one it plays.
    private static func hardwareModel() -> String {
        if let simulated = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] { return simulated }
        var info = utsname()
        uname(&info)
        let model = withUnsafeBytes(of: &info.machine) { raw in
            String(decoding: raw.prefix(while: { $0 != 0 }), as: UTF8.self)
        }
        return model.isEmpty ? "iPhone" : model
    }

    private static func newSessionId() -> String {
        String(UInt64(Date().timeIntervalSince1970) * 100_000_000 + UInt64.random(in: 0...99_999_999))
    }

    private static let encoder: JSONEncoder = {
        let encoder = JSONEncoder()
        let formatter = DateFormatter()
        formatter.dateFormat = "yyyy-MM-dd'T'HH:mm:ss'Z'"
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(identifier: "UTC")
        encoder.dateEncodingStrategy = .formatted(formatter)
        return encoder
    }()
}

/// Background time asked of iOS, given back once: by `end()` or when iOS says it is up,
/// whichever comes first.
@MainActor
final class BackgroundTime {
    private var task = UIBackgroundTaskIdentifier.invalid

    init(name: String) {
        task = UIApplication.shared.beginBackgroundTask(withName: name) { [weak self] in
            MainActor.assumeIsolated { self?.end() }
        }
    }

    func end() {
        guard task != .invalid else { return }
        UIApplication.shared.endBackgroundTask(task)
        task = .invalid
    }
}

// MARK: - What is counted

extension Telemetry {
    /// Everything Mau counts, with its properties. A case carries only flags and the closed
    /// enums below: none can hold text from a message, a path or a name.
    enum Event: Equatable, Sendable {
        /// The app came on screen for the first time since it was launched.
        case appStarted(paired: Bool, engine: VoiceEngine, watch: Bool, notifications: Bool)
        case activeDay(installAge: InstallAge)
        case notificationsPermission(granted: Bool)
        case voiceSettingsOpened

        case pairStarted(via: PairVia)
        case pairFailed(PairFailure)
        case pairSucceeded(PairTime)
        case macForgotten

        case sessionOpened(from: OpenSource, status: SessionState)
        case sessionCreated(agent: Agent, resumed: Bool, withPrompt: Bool)
        case sessionClosed
        case liveActivityStarted

        case messageSent(input: Input, from: Origin, images: Count, agent: Agent)
        case messageRetried
        case messageFailed(Reason)
        case notificationReply
        case questionAnswered(AnswerKind, from: AnswerSource)
        case agentStopped
        case modeChanged(Mode)

        case watchUsed(WatchAction)

        case dictationCompleted(engine: VoiceEngine, seconds: SpeechLength, from: SpeechSource)
        case dictationFailed(engine: VoiceEngine, seconds: SpeechLength?, from: SpeechSource, reason: DictationFailure)
        case localModelDownload(DownloadResult)

        var name: String {
            switch self {
            case .appStarted: "app_started"
            case .activeDay: "active_day"
            case .notificationsPermission: "notifications_permission"
            case .voiceSettingsOpened: "voice_settings_opened"
            case .pairStarted: "pair_started"
            case .pairFailed: "pair_failed"
            case .pairSucceeded: "pair_succeeded"
            case .macForgotten: "mac_forgotten"
            case .sessionOpened: "session_opened"
            case .sessionCreated: "session_created"
            case .sessionClosed: "session_closed"
            case .liveActivityStarted: "live_activity_started"
            case .messageSent: "message_sent"
            case .messageRetried: "message_retried"
            case .messageFailed: "message_failed"
            case .notificationReply: "notification_reply"
            case .questionAnswered: "question_answered"
            case .agentStopped: "agent_stopped"
            case .modeChanged: "mode_changed"
            case .watchUsed: "watch_used"
            case .dictationCompleted: "dictation_completed"
            case .dictationFailed: "dictation_failed"
            case .localModelDownload: "local_model_download"
            }
        }

        var props: [String: Value] {
            switch self {
            case .appStarted(let paired, let engine, let watch, let notifications):
                ["paired": .bool(paired), "engine": .of(engine), "watch": .bool(watch), "notifications": .bool(notifications)]
            case .activeDay(let age): ["install_age": .of(age)]
            case .notificationsPermission(let granted): ["granted": .bool(granted)]
            case .pairStarted(let via): ["via": .of(via)]
            case .pairFailed(let reason): ["reason": .of(reason)]
            case .pairSucceeded(let time): ["seconds": .of(time)]
            case .sessionOpened(let from, let status): ["from": .of(from), "status": .of(status)]
            case .sessionCreated(let agent, let resumed, let withPrompt):
                ["agent": .of(agent), "resumed": .bool(resumed), "with_prompt": .bool(withPrompt)]
            case .messageSent(let input, let from, let images, let agent):
                ["input": .of(input), "from": .of(from), "images": .of(images), "agent": .of(agent)]
            case .messageFailed(let reason): ["reason": .of(reason)]
            case .questionAnswered(let kind, let from): ["kind": .of(kind), "from": .of(from)]
            case .modeChanged(let mode): ["mode": .of(mode)]
            case .watchUsed(let action): ["action": .of(action)]
            case .dictationCompleted(let engine, let seconds, let from):
                ["engine": .of(engine), "seconds": .of(seconds), "from": .of(from)]
            case .dictationFailed(let engine, let seconds, let from, let reason):
                ["engine": .of(engine), "from": .of(from), "reason": .string(reason.word)]
                    .merging(seconds.map { ["seconds": .of($0)] } ?? [:]) { a, _ in a }
            case .localModelDownload(let result):
                switch result {
                case .done: ["result": .string("done")]
                case .cancelled: ["result": .string("cancelled")]
                case .failed(let reason): ["result": .string("failed"), "reason": .of(reason)]
                }
            case .voiceSettingsOpened, .macForgotten, .sessionClosed, .liveActivityStarted,
                 .messageRetried, .notificationReply, .agentStopped:
                [:]
            }
        }
    }

    // MARK: Where things come from

    /// How a message was written.
    enum Input: String, Sendable { case typed, voice, run }
    /// Where something was done: on the phone or on the watch.
    enum Origin: String, Sendable { case app, watch }
    /// Where a question was answered.
    enum AnswerSource: String, Sendable { case app, watch, notification }
    /// What opened a session's screen.
    enum OpenSource: String, Sendable { case list, notification, live }
    /// Whose take a dictation was: the composer's or the watch's.
    enum SpeechSource: String, Sendable { case app, watch }
    /// How the pairing code came in.
    enum PairVia: String, Sendable { case paste, qr }
    enum WatchAction: String, Sendable { case reply, browse, answer }
    enum AnswerKind: String, Sendable { case choice, form }

    // MARK: Coarse properties

    enum PairFailure: String, Sendable { case invalidCode = "invalid_code", rejected, timeout }

    enum PairTime: String, Sendable {
        case under5 = "<5", from5to30 = "5-30", over30 = "30+"
        init(seconds: TimeInterval) { self = seconds < 5 ? .under5 : seconds < 30 ? .from5to30 : .over30 }
    }

    enum SessionState: String, Sendable {
        case working, waiting, idle
        init(_ status: Status?) {
            self = switch status {
            case .working: .working
            case .blocked: .waiting
            default: .idle
            }
        }
    }

    /// A coarse reason for a failure; never its message.
    enum Reason: String, Sendable {
        case unreachable, unpaired, timeout, rejected, failed, network, cancelled, voice, other

        init(_ error: Error) {
            if let error = error as? MauError {
                switch error {
                case .Unreachable: self = .unreachable
                case .Unpaired: self = .unpaired
                case .TimedOut: self = .timeout
                case .Rejected: self = .rejected
                default: self = .failed
                }
            } else if error is URLError {
                self = .network
            } else if error is CancellationError {
                self = .cancelled
            } else if error is VoiceError {
                self = .voice
            } else {
                self = .other
            }
        }
    }

    enum DictationFailure: Equatable, Sendable {
        /// The microphone is not allowed.
        case microphone
        /// Nothing heard.
        case empty
        case error(Reason)

        var word: String {
            switch self {
            case .microphone: "microphone"
            case .empty: "empty"
            case .error(let reason): reason.rawValue
            }
        }
    }

    enum DownloadResult: Equatable, Sendable { case done, cancelled, failed(Reason) }

    /// The agents Mau knows by name; any other is "other", so a custom name never leaves.
    enum Agent: String, Sendable {
        case claude, codex, omp, gemini, opencode, other
        init(_ name: String) { self = name == "codex-app" ? .codex : Agent(rawValue: name) ?? .other }
    }

    /// Claude's permission modes; any other is "other".
    enum Mode: String, Sendable {
        case `default`, acceptEdits, plan, auto, bypassPermissions, other
        init(_ mode: String) { self = Mode(rawValue: mode) ?? .other }
    }

    /// A count: 0, 1, or more.
    enum Count: String, Sendable {
        case zero = "0", one = "1", many = "2+"
        init(_ n: Int) { self = n <= 0 ? .zero : n == 1 ? .one : .many }
    }

    /// Seconds of speech in buckets.
    enum SpeechLength: String, Sendable {
        case under5 = "<5", from5to15 = "5-15", from15to60 = "15-60", over60 = "60+"
        init(seconds: Double) {
            self = seconds < 5 ? .under5 : seconds < 15 ? .from5to15 : seconds < 60 ? .from15to60 : .over60
        }
    }

    /// Days since installation in buckets.
    enum InstallAge: String, Sendable {
        case day0 = "0", day1 = "1", days2to7 = "2-7", days8to30 = "8-30", older = "30+"
        init(days: Int) {
            self = switch days {
            case ..<1: .day0
            case 1: .day1
            case 2...7: .days2to7
            case 8...30: .days8to30
            default: .older
            }
        }
    }
}
