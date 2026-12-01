#if DEBUG
import Foundation

/// A phone for the simulator and the watch's UI tests (`MAU_DEMO_PHONE=<scene>`): three
/// sessions, one asking a question, one whose chat takes a moment to load.
@MainActor
final class DemoPhone: WatchPhone {
    enum Scene: String {
        /// Everything answers.
        case fine
        /// The phone never answers.
        case away
        /// The phone is not paired with a Mac: no sessions.
        case unpaired
        /// The phone has lost its Mac: its list may be old.
        case lost
    }

    private let scene: Scene
    private var looks: [String: Int] = [:]
    private var answered = false

    init(scene: Scene) {
        self.scene = scene
    }

    func activated() async -> Bool { true }

    func ask(_ m: WatchMessage, within limit: Duration) async throws -> WatchMessage? {
        try? await Task.sleep(for: .milliseconds(300))
        if scene == .away { throw PhoneTimedOut() }
        switch m.op {
        case .sessions:
            return WatchMessage(op: .sessions, id: m.id, payload: try? JSONEncoder().encode(list))
        case .chat:
            looks[m.id, default: 0] += 1
            return WatchMessage(op: .chat, id: m.id, payload: try? JSONEncoder().encode(chat(m.id, look: looks[m.id]!)))
        case .answer:
            // The phone wakes, reaches the Mac, and the Mac takes it.
            try? await Task.sleep(for: .milliseconds(1500))
            answered = true
            return WatchMessage(op: .done, id: m.id)
        default:
            return WatchMessage(op: .done, id: m.id)
        }
    }

    private var list: WatchSessions {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let sessions = scene == .unpaired ? [] : [
            WatchSessions.Session(id: "deploy", title: "Deploy the fix", group: "shop", status: answered ? "working" : "blocked",
                                  unread: false, lastMs: now - 60_000),
            WatchSessions.Session(id: "parser", title: "Refactor the parser", group: "core", status: "working", unread: false, lastMs: now - 300_000),
            WatchSessions.Session(id: "docs", title: "Write the docs", group: "site", status: "idle", unread: true, lastMs: now - 7_200_000),
        ]
        let link: MacLink = switch scene {
        case .unpaired: .unpaired
        case .lost: .lost
        default: .fine
        }
        return WatchSessions(sessions: sessions, usage: [], link: link.rawValue,
                             at: Date().timeIntervalSince1970 - (scene == .lost ? 600 : 0))
    }

    private func chat(_ id: String, look: Int) -> WatchChat {
        switch id {
        case "deploy":
            let items: [WatchChat.Item] = [
                .init(id: 0, role: "user", text: "Deploy the fix to staging"),
                .init(id: 1, role: "assistant", text: "The build is green. The migrations add a column to **orders**."),
            ]
            if answered {
                return WatchChat(title: "Deploy the fix", status: "working", activity: "Migrating…", question: nil, choices: [], items: items)
            }
            return WatchChat(title: "Deploy the fix", status: "blocked", activity: nil, question: "Run the migrations?",
                             choices: [.init(key: "1", label: "Yes"), .init(key: "2", label: "No, stop here")], items: items)
        case "parser":
            // Not open on the phone: its first news takes a couple of looks.
            var chat = WatchChat(title: "Refactor the parser", status: "working", activity: "Thinking…", question: nil, choices: [], items: [])
            if look < 3 {
                chat.loading = true
            } else {
                chat.items = [.init(id: 0, role: "user", text: "Split the parser into lexer and grammar"),
                              .init(id: 1, role: "assistant", text: "Moved the tokens into `lexer.rs`.")]
            }
            return chat
        default:
            let long = (1...12).map { "Section \($0) of the README now says what the step does, why, and what to run." }
                .joined(separator: " ") + " That is the end of the summary."
            return WatchChat(title: "Write the docs", status: "idle", activity: nil, question: nil, choices: [],
                             items: [.init(id: 0, role: "user", text: "Bring the README up to date"),
                                     .init(id: 1, role: "assistant", text: long)])
        }
    }
}
#endif
