import Foundation
import UIKit

/// What the app asks of the Mac. `LiveBackend` goes through the core's connection;
/// `DemoBackend` (Demo.swift) plays the Mac for screenshots and UI tests without one.
@MainActor
protocol Backend: AnyObject {
    /// Live updates of one session into its store; nil when there is nothing to watch.
    func watch(_ store: SessionStore) -> Watcher?
    /// `sentMs`: when you pressed Send (the Mac refuses messages that have become too old).
    func send(_ text: String, to session: String, sentMs: Int64) async throws
    /// Uploads a file of `Uploads` (by name) to the computer `session` is on; returns where it
    /// keeps it.
    func upload(_ name: String, for session: String) async throws -> String
    /// A key into the session: a choice's number, "Escape", "SendNow".
    func key(_ key: String, in session: String) async throws
    /// Picks a choice only if the agent still asks `question` (from a notification).
    func answer(_ key: String, question: String?, in session: String) async throws
    func answerForm(_ answers: [FormAnswer], requestId: String?, in session: String) async throws
    func setMode(_ mode: String, in session: String) async throws
    func complete(_ word: String, in session: String) async throws -> [Completion]
    func taskOutput(_ path: String) async throws -> String
    func item(_ idx: UInt64, in session: String) async throws -> ChatItem
    /// A picture on the Mac, as a file here (nil if it cannot be had).
    func image(_ path: String) async -> URL?
    /// A file the session's agent wrote or named (`path` as it wrote it), as the Mac has it.
    func fileInfo(_ path: String, in session: String) async throws -> RemoteFile
    /// Copies that file into `dest`, unless `have` is still its `modifiedMs`.
    func fetchFile(_ path: String, in session: String, have: Int64?, dest: String, progress: CopyProgress) async throws -> RemoteFile
    func rename(_ session: String, to title: String) async throws
    func close(_ session: String) async throws
    /// The session's replies up to `ms` were seen here (computers that keep it, `keepsSeen`).
    func seen(_ session: String, upTo ms: Int64, instance: String?) async throws
    func folders() async throws -> [String]
    /// What `host`'s agents and holders are, their models and their words (nil: the primary).
    func capabilities(on host: String?) async throws -> Capabilities
    func places() async throws -> Places
    func dir(_ path: String) async throws -> Dir
    func recent() async throws -> [PastSession]
    func newSession(agent: String, cwd: String, prompt: String?, resume: String?, space: String?, model: String?, holder: String?, spaceName: String?, host: String?) async throws -> String
    func registerLive(token: String, start: Bool) async throws
    // The speech model and kept dictations go through the Mac.
    func modelInfo(_ name: String) async throws -> ModelInfo
    func fetchModelFile(_ name: String, path: String, offset: UInt64, dest: String, progress: CopyProgress) async throws -> UInt64
    func keepDictation(id: String, at: Int64, text: String, engine: String, path: String) async throws
    /// A take (16 kHz mono WAV at `path`) read by the computer `session` is on; `cancel` stops
    /// it there (cancelling the Task does not reach the core).
    func transcribe(_ path: String, for session: String, languages: [String], listener: TranscribeListener, cancel: CancelToken) async throws -> Heard
}

extension Backend {
    func seen(_ session: String, upTo ms: Int64, instance: String?) async throws {}
}

/// The real computers, through each one's `Connection`: the primary's, and one per other
/// computer paired (`HostID`). A session's id says which; what has no session (a new
/// session's folders, a picture in the chat) goes where `newSessionHost` or `contextHost` says.
@MainActor
final class LiveBackend: Backend {
    private let connection: Connection
    /// The other computers' links, by their 16 hex digits.
    var extras: [String: Connection] = [:]
    /// The computer New Session browses (nil: the primary): its folders, spaces, models and past
    /// sessions. Starting one names its computer itself.
    var newSessionHost: String?
    /// The computer of the session on screen, for what a chat asks without naming its session.
    var contextHost: () -> String? = { nil }

    init(connection: Connection) {
        self.connection = connection
    }

    private func link(_ host: String?) -> Connection? {
        guard let host else { return connection }
        return extras[host]
    }

    private func mau(_ host: String?) throws -> Mau {
        guard let mau = link(host)?.mau else { throw MauError.Unpaired }
        return mau
    }

    /// The core object of the computer `session` is on, and the id it knows the session by.
    private func route(_ session: String) throws -> (Mau, String) {
        let (host, id) = HostID.split(session)
        return (try mau(host), id)
    }

    private var mau: Mau { get throws { try mau(nil) } }

    func watch(_ store: SessionStore) -> Watcher? {
        guard let (mau, id) = try? route(store.id) else { return nil }
        return mau.watch(id: id, chatFrom: store.chatFrom, chatKey: store.chatKey, listener: SessionBridge(store: store))
    }

    func send(_ text: String, to session: String, sentMs: Int64) async throws {
        let (mau, id) = try route(session)
        try await mau.send(id: id, text: text, submit: true, sentMs: sentMs)
    }

    func upload(_ name: String, for session: String) async throws -> String {
        let (mau, _) = try route(session)
        return try await mau.upload(name: name, path: Uploads.url(name).path)
    }

    func key(_ key: String, in session: String) async throws {
        let (mau, id) = try route(session)
        try await mau.key(id: id, key: key)
    }
    func answer(_ key: String, question: String?, in session: String) async throws {
        let (mau, id) = try route(session)
        try await mau.answer(id: id, key: key, question: question)
    }
    func answerForm(_ answers: [FormAnswer], requestId: String?, in session: String) async throws {
        let (mau, id) = try route(session)
        try await mau.answerForm(id: id, answers: answers, requestId: requestId)
    }
    func setMode(_ mode: String, in session: String) async throws {
        let (mau, id) = try route(session)
        try await mau.setMode(id: id, mode: mode)
    }
    func complete(_ word: String, in session: String) async throws -> [Completion] {
        let (mau, id) = try route(session)
        return try await mau.complete(id: id, word: word)
    }
    func taskOutput(_ path: String) async throws -> String { try await mau(contextHost()).taskOutput(path: path) }
    func item(_ idx: UInt64, in session: String) async throws -> ChatItem {
        let (mau, id) = try route(session)
        return try await mau.item(id: id, idx: idx)
    }
    func image(_ path: String) async -> URL? {
        let host = contextHost()
        return await RemoteImages.load(path, host: host, with: link(host)?.mau)
    }
    func fileInfo(_ path: String, in session: String) async throws -> RemoteFile {
        let (mau, id) = try route(session)
        return try await mau.fileInfo(id: id, path: path)
    }
    func fetchFile(_ path: String, in session: String, have: Int64?, dest: String, progress: CopyProgress) async throws -> RemoteFile {
        let (mau, id) = try route(session)
        return try await mau.fetchAgentFile(id: id, path: path, have: have, dest: dest, progress: progress)
    }
    func rename(_ session: String, to title: String) async throws {
        let (mau, id) = try route(session)
        try await mau.rename(id: id, title: title)
    }
    func close(_ session: String) async throws {
        let (mau, id) = try route(session)
        try await mau.close(id: id)
    }
    func seen(_ session: String, upTo ms: Int64, instance: String?) async throws {
        let (mau, id) = try route(session)
        try await mau.seen(id: id, ms: ms, instance: instance)
    }
    func folders() async throws -> [String] { try await mau(newSessionHost).folders() }
    func capabilities(on host: String?) async throws -> Capabilities { try await mau(host).capabilities() }
    func places() async throws -> Places { try await mau(newSessionHost).places() }
    func dir(_ path: String) async throws -> Dir { try await mau(newSessionHost).dir(path: path) }
    func recent() async throws -> [PastSession] { try await mau(newSessionHost).recent() }

    func newSession(agent: String, cwd: String, prompt: String?, resume: String?, space: String?, model: String?, holder: String?, spaceName: String?, host: String?) async throws -> String {
        let id = try await mau(host).newSession(agent: agent, cwd: cwd, prompt: prompt, resume: resume, space: space, model: model, holder: holder, spaceName: spaceName)
        return HostID.qualify(id, host: host)
    }

    /// The Live Activity is the primary's: two computers updating one activity would undo
    /// each other.
    func registerLive(token: String, start: Bool) async throws {
        try await mau.registerLive(token: token, env: PushEnvironment.current, start: start)
    }

    func modelInfo(_ name: String) async throws -> ModelInfo { try await mau.modelInfo(name: name) }

    func fetchModelFile(_ name: String, path: String, offset: UInt64, dest: String, progress: CopyProgress) async throws -> UInt64 {
        try await mau.fetchModelFile(name: name, path: path, offset: offset, dest: dest, progress: progress)
    }

    func keepDictation(id: String, at: Int64, text: String, engine: String, path: String) async throws {
        try await mau.keepDictation(id: id, at: at, text: text, engine: engine, path: path)
    }

    func transcribe(_ path: String, for session: String, languages: [String], listener: TranscribeListener, cancel: CancelToken) async throws -> Heard {
        let (mau, _) = try route(session)
        return try await mau.transcribe(path: path, languages: languages, listener: listener, cancel: cancel)
    }
}

extension MauError {
    /// In words for the screen (the generated `errorDescription` is the type's debug text).
    var message: String {
        switch self {
        case .Unreachable: String(localized: "Can't reach the computer.")
        case .Unpaired: String(localized: "Connect a computer first.")
        case .TimedOut: String(localized: "The computer didn't answer.")
        case .Rejected("Check on your computer."): String(localized: "Check on your computer.")
        case .Rejected("The question has changed"): String(localized: "The question has changed.")
        case .Rejected(let message) where Self.keptOut(message) != nil:
            String(localized: "macOS blocks this folder. On the Mac: System Settings → Privacy & Security → Full Disk Access, add \(Self.keptOut(message) ?? "mau-host") with + and turn it on, then run “mau install”.")
        case .Rejected(let message), .Failed(let message): message
        case .Outdated: String(localized: "Update Mau on your computer: run the install command again.")
        }
    }

    /// What the Mac's refusal says after the path when macOS, not Mau, keeps a file back: the
    /// binary to let in follows, then ")" (host/src/files.rs, `NO_ACCESS`; keep the two the same).
    static let noAccess = "macOS keeps Mau out of this folder (Full Disk Access for "

    /// The Mac's binary to give Full Disk Access, when `message` is that refusal.
    static func keptOut(_ message: String) -> String? {
        guard let start = message.range(of: ": " + noAccess)?.upperBound,
              let end = message[start...].firstIndex(of: ")") else { return nil }
        return String(message[start..<end])
    }
}

extension Error {
    /// What to tell you: the core's errors in words, others as the system says them.
    var userMessage: String { (self as? MauError)?.message ?? localizedDescription }
}

/// Which APNs environment this build's push token belongs to: the one in the provisioning
/// profile it was signed with. Builds from Xcode carry a development profile (sandbox); App
/// Store and TestFlight builds carry none and always use production. Read from the profile, not
/// assumed from the build configuration, so a Release build run from Xcode still registers as
/// sandbox (the entitlement file says "development"; exporting for distribution sets production).
enum PushEnvironment {
    static let current: String = {
        #if targetEnvironment(simulator)
        return "sandbox"
        #else
        guard let url = Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision"),
              let data = try? Data(contentsOf: url),
              let text = String(data: data, encoding: .isoLatin1),
              let start = text.range(of: "<plist"), let end = text.range(of: "</plist>"),
              let plist = try? PropertyListSerialization.propertyList(from: Data(text[start.lowerBound..<end.upperBound].utf8), format: nil) as? [String: Any],
              let entitlements = plist["Entitlements"] as? [String: Any],
              let aps = entitlements["aps-environment"] as? String
        else { return "production" }
        return aps == "production" ? "production" : "sandbox"
        #endif
    }()
}
