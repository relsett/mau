import Foundation

/// What the watch and the phone say to each other over WatchConnectivity. The watch shows the
/// sessions and chats the phone sends it, and records spoken replies: it sends the recording in
/// parts (a message holds about 64 KB), the phone transcribes it and sends it to the session.
struct WatchMessage: Sendable {
    enum Op: String, Sendable {
        /// Watch → phone: a part of the recording (AAC) of a reply to `session`.
        case audio
        /// Phone → watch: done (also the reply to `answer`).
        case done
        /// Phone → watch: something went wrong (`text`; also the reply to `answer`).
        case failed
        /// Watch → phone: forget this reply.
        case cancel
        /// Watch → phone, answered in the reply: the sessions (`payload`: `WatchSessions`).
        /// Also the phone's application context: the last list, which the system keeps and
        /// hands the watch app the moment it opens.
        case sessions
        /// Watch → phone, answered in the reply: a session's chat (`id`: the session;
        /// `payload`: `WatchChat`). Asked again every few seconds while it shows.
        case chat
        /// Watch → phone: pick choice `text` of the question session `id` asks (`question`: its
        /// text, as the watch showed it). The reply is `done` or `failed`.
        case answer
    }

    var op: Op
    /// The reply: every message about one carries its id.
    var id: String
    var text: String?
    var part = 0
    var parts = 1
    var data: Data?
    /// `audio`: the session the reply goes to.
    var session: String?
    /// JSON of `WatchSessions` or `WatchChat`.
    var payload: Data?
    /// `answer`: the question it answers.
    var question: String?

    /// Below WatchConnectivity's limit for one message, with room for the rest.
    static let partSize = 48_000

    init(op: Op, id: String, text: String? = nil, part: Int = 0, parts: Int = 1, data: Data? = nil,
         session: String? = nil, payload: Data? = nil, question: String? = nil) {
        self.op = op
        self.id = id
        self.text = text
        self.part = part
        self.parts = parts
        self.data = data
        self.session = session
        self.payload = payload
        self.question = question
    }

    init?(_ d: [String: Any]) {
        guard let op = (d["op"] as? String).flatMap(Op.init), let id = d["id"] as? String else { return nil }
        self.op = op
        self.id = id
        text = d["text"] as? String
        part = d["part"] as? Int ?? 0
        parts = d["parts"] as? Int ?? 1
        data = d["data"] as? Data
        session = d["session"] as? String
        payload = d["payload"] as? Data
        question = d["question"] as? String
    }

    var dictionary: [String: Any] {
        var d: [String: Any] = ["op": op.rawValue, "id": id, "part": part, "parts": parts]
        if let text { d["text"] = text }
        if let data { d["data"] = data }
        if let session { d["session"] = session }
        if let payload { d["payload"] = payload }
        if let question { d["question"] = question }
        return d
    }

    func decode<T: Decodable>(_ type: T.Type) -> T? {
        payload.flatMap { try? JSONDecoder().decode(type, from: $0) }
    }
}

/// The session list, as the watch shows it.
struct WatchSessions: Codable, Sendable, Equatable {
    struct Session: Codable, Sendable, Equatable, Identifiable, Hashable {
        var id: String
        var title: String
        /// Its space or folder.
        var group: String
        /// "working", "blocked" or "idle".
        var status: String
        /// A reply you have not read.
        var unread: Bool
        /// Unix ms of the last message.
        var lastMs: Int64
    }
    struct Usage: Codable, Sendable, Equatable, Hashable {
        /// The agent's name as the phone shows it.
        var agent: String
        var label: String
        var used: Double
    }
    var sessions: [Session]
    var usage: [Usage]
    /// The phone's link to the Mac (`MacLink`); nil from an older phone. A string, so a value a
    /// newer phone adds does not break the whole list on an older watch.
    var link: String? = nil
    /// When the phone made this list (Unix seconds); nil from an older phone.
    var at: Double? = nil

    var macLink: MacLink? { link.flatMap(MacLink.init) }
}

/// One session's recent chat and what it waits for.
struct WatchChat: Codable, Sendable, Equatable {
    struct Item: Codable, Sendable, Equatable, Identifiable, Hashable {
        var id: UInt64
        /// "user" or "assistant".
        var role: String
        var text: String
    }
    struct Choice: Codable, Sendable, Equatable, Hashable {
        var key: String
        var label: String
    }
    var title: String
    var status: String
    /// What it does now ("Thinking… 2m").
    var activity: String?
    var question: String?
    var choices: [Choice]
    var items: [Item]
    /// The phone has not heard from the Mac about this session yet: `items` is its copy, maybe
    /// none. nil from an older phone.
    var loading: Bool? = nil
}
