import ActivityKit
import Foundation
import UserNotifications

/// The Mac, played: "Try the demo" on the pairing screen (Mau without a Mac, for App Review
/// and the curious), and in debug builds MAU_DEMO=1 for screenshots, layout checks and UI tests.
/// Everything stays on the phone. Messages land in the chat a second later, answers start the
/// agent working.
@MainActor
final class DemoBackend: Backend {
    private let list: SessionList

    init(list: SessionList) {
        self.list = list
    }

    func watch(_ store: SessionStore) -> Watcher? {
        #if DEBUG
        // MAU_DEMO_MANY: a row above the open chat disappears while the list is away.
        if store.id.hasPrefix("demo:many"), store.id != "demo:many1" { list.remove("demo:many1") }
        #endif
        return nil
    }

    /// As the Mac does it: it confirms at once, and the transcript has the message a moment later.
    func send(_ text: String, to session: String, sentMs: Int64) async throws {
        try await Task.sleep(for: .milliseconds(300))
        let list = list
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(1500))
            let s = list.store(session)
            s.apply([.chat([ChatItem(idx: s.nextIndex, role: .user, text: text, detail: nil, atMs: AppModel.nowMs, tool: nil, clipped: false)],
                           false, "demo", s.nextIndex + 1)])
        }
    }

    /// Photos stay on the phone in the demo.
    func upload(_ name: String, for session: String) async throws -> String { "" }

    func key(_ key: String, in session: String) async throws {
        switch key {
        case "SendNow": return
        case "Escape":
            try await Task.sleep(for: .milliseconds(800))
            list.store(session).apply([.state(.idle, [], nil, nil, nil)])
        default:
            try await Task.sleep(for: .milliseconds(600))
            list.store(session).apply([.state(.working, [], "Working… 1s", nil, nil)])
        }
    }

    func answer(_ key: String, question: String?, in session: String) async throws {
        try await self.key(key, in: session)
    }

    func answerForm(_ answers: [FormAnswer], requestId: String?, in session: String) async throws {
        try await key("1", in: session)
    }

    func setMode(_ mode: String, in session: String) async throws {
        list.store(session).meta?.mode = mode
    }

    /// None: the app falls back to the agent's usual commands.
    func complete(_ word: String, in session: String) async throws -> [Completion] { throw MauError.Unreachable }

    func taskOutput(_ path: String) async throws -> String {
        (1...40).map { "Test Case 'test\($0)' passed (\(Double($0 % 7) + 9.5) seconds)." }.joined(separator: "\n")
    }

    func item(_ idx: UInt64, in session: String) async throws -> ChatItem { throw MauError.Unreachable }
    func image(_ path: String) async -> URL? { RemoteImages.cachedFile(path) }

    func fileInfo(_ path: String, in session: String) async throws -> RemoteFile {
        guard let text = Demo.files[path] else { throw MauError.Rejected(message: "\(path): not a file the agent named") }
        return RemoteFile(path: path, size: UInt64(text.utf8.count), modifiedMs: Demo.filesMs)
    }

    func fetchFile(_ path: String, in session: String, have: Int64?, dest: String, progress: CopyProgress) async throws -> RemoteFile {
        let info = try await fileInfo(path, in: session)
        try await Task.sleep(for: .milliseconds(400))
        #if DEBUG
        // The UI test of a file macOS keeps from the host (MauDemoTests.testFileMacOSKeepsOut).
        if ProcessInfo.processInfo.environment["MAU_DEMO_KEPT_OUT"] != nil {
            throw MauError.Rejected(message: "\(path): macOS keeps Mau out of this folder (Full Disk Access for /Users/me/.local/bin/mau-host). On the Mac: System Settings → Privacy & Security → Full Disk Access, add mau-host with + and turn it on, then run `mau install`.")
        }
        #endif
        if have != info.modifiedMs { try Data((Demo.files[path] ?? "").utf8).write(to: URL(fileURLWithPath: dest)) }
        return info
    }
    func rename(_ session: String, to title: String) async throws {}
    func close(_ session: String) async throws { list.remove(session) }
    func folders() async throws -> [String] { Demo.folders }

    func capabilities(on host: String?) async throws -> Capabilities { Demo.capabilities }

    func places() async throws -> Places {
        Places(spaces: [Space(id: "w1", name: "Mau", number: 1, holder: "herdr", folder: "/Users/me/src/mau"),
                        Space(id: "w2", name: Demo.t("Notes", "Заметки"), number: 2, holder: "herdr", folder: "/Users/me/notes")],
               starts: ["herdr", "tmux"], makes: ["herdr"])
    }
    func dir(_ path: String) async throws -> Dir { Dir(path: path.isEmpty ? "/Users/me" : path, children: ["notes", "src"]) }

    func recent() async throws -> [PastSession] {
        // A Mac with many transcripts, for checking the rest of New Session doesn't wait on it.
        if ProcessInfo.processInfo.environment["MAU_DEMO_SLOW_RECENT"] == "1" { try await Task.sleep(for: .seconds(20)) }
        let now = AppModel.nowMs
        return [
            PastSession(agent: "claude", id: "a1", cwd: "/Users/me/src/mau", title: Demo.t("Fix flaky login test on CI", "Нестабильный тест логина на CI"), lastMs: now - 3_600_000),
            PastSession(agent: "codex", id: "b2", cwd: "/Users/me/src/website", title: Demo.t("Migrate settings screen", "Перевести экран настроек"), lastMs: now - 86_400_000),
        ]
    }

    func newSession(agent: String, cwd: String, prompt: String?, resume: String?, space: String?, model: String?, holder: String?, spaceName: String?, host: String?) async throws -> String {
        let id = "demo:\(UUID().uuidString.prefix(4))"
        if agent == "codex-app" {
            let now = AppModel.nowMs
            let info = SessionInfo(id: id, backend: "codex-app", agent: "codex", title: Format.folder(cwd), cwd: cwd,
                                   status: prompt?.isEmpty == false ? .working : .idle, activityMs: now, hasChat: false,
                                   lastMessageMs: now, lastReplyMs: 0, seenMs: now, group: Format.folder(cwd),
                                   space: nil, spaceOrder: 0)
            list.didList(list.sessions + [info], visible: id)
        }
        return id
    }

    func registerLive(token: String, start: Bool) async throws {}
    func modelInfo(_ name: String) async throws -> ModelInfo { throw MauError.Unreachable }
    func fetchModelFile(_ name: String, path: String, offset: UInt64, dest: String, progress: CopyProgress) async throws -> UInt64 { throw MauError.Unreachable }
    func keepDictation(id: String, at: Int64, text: String, engine: String, path: String) async throws { throw MauError.Unreachable }

    /// The demo's computer "reads" every take as the same request, after a moment; with
    /// MAU_FAKE_DICTATION, as that says (its speech model first, if it says so).
    func transcribe(_ path: String, for session: String, languages: [String], listener: TranscribeListener, cancel: CancelToken) async throws -> Heard {
        var text = Demo.t("Run the tests again and tell me which ones failed.", "Запусти тесты ещё раз и скажи, какие упали.")
        var seconds = 1.2
        #if DEBUG
        if let fake = Dictation.fake {
            let steps = Int(fake.ready * 10)
            for i in 0..<steps {
                listener.preparing(done: UInt64(i * 100), total: UInt64(steps * 100))
                try await Task.sleep(for: .milliseconds(100))
            }
            (text, seconds) = (fake.text, fake.seconds)
        }
        #endif
        listener.transcribing()
        try await Task.sleep(for: .seconds(seconds))
        return Heard(text: text, language: Demo.ru ? "ru" : "en")
    }

    /// Sets the stage: the sessions, their chats, limits, and what the launch environment asks
    /// for (MAU_DEMO_FORM, _BURST, _LOST, _OPEN, _LIVE, _DICTATION).
    static func stage(_ model: AppModel) {
        let list = model.list
        model.connection.pretendOnline()
        Catalog.shared.demo = Demo.capabilities
        let (sessions, seeds) = Demo.make()
        // Oh My Pi is done with a reply not yet read: the list knew the session from before.
        list.set(sessions.map { s in
            var s = s
            if s.id == Demo.unread { s.lastReplyMs -= 60_000 }
            return s
        }, visible: nil)
        list.set(sessions, visible: nil)
        let resets = Int64(Date().addingTimeInterval(2 * 3600).timeIntervalSince1970 * 1000)
        list.usage = [
            AgentUsage(agent: "claude", limits: [Limit(label: "5h", usedPct: 34, resetsMs: resets, name: "limit.5h"), Limit(label: "7d", usedPct: 61, resetsMs: resets + 3 * 86_400_000, name: "limit.7d")],
                       counts: [UsageCount(name: "count.today", value: 48_200_000), UsageCount(name: "count.7d", value: 610_000_000)]),
            AgentUsage(agent: "codex", limits: [Limit(label: "7d", usedPct: 88, resetsMs: resets + 86_400_000, name: "limit.7d")],
                       counts: [UsageCount(name: "count.today", value: 9_400_000), UsageCount(name: "count.7d", value: 230_000_000)]),
            // An agent and a kind of limit the app has no idea of.
            AgentUsage(agent: "kimi", limits: [Limit(label: "K2 30d", usedPct: 40, resetsMs: resets + 9 * 86_400_000, name: "limit.30d", scope: "K2", left: "$12")], name: "Kimi"),
        ]
        list.fresh = true
        for (id, seed) in seeds {
            let s = list.store(id)
            s.fresh = true
            s.seed(items: seed.items, status: seed.status, choices: seed.choices, activity: seed.activity, question: seed.question)
        }
        let limits = [Limit(label: "5h", usedPct: 34, resetsMs: resets), Limit(label: "7d", usedPct: 61, resetsMs: resets + 3 * 86_400_000)]
        list.store("demo:1").meta = Meta(model: "Opus 5.5", contextPct: 42, limits: limits, plan: [], background: [], mode: "plan")
        list.store("demo:2").meta = Meta(model: "gpt-6-astra", contextPct: 18, limits: [Limit(label: "7d", usedPct: 10, resetsMs: resets)], plan: [
            PlanStep(text: Demo.t("Audit the settings screens", "Разобрать экраны настроек"), state: .done),
            PlanStep(text: Demo.t("Move colors and type to tokens", "Цвета и шрифты — в токены"), state: .active),
            PlanStep(text: Demo.t("Replace the old switches", "Заменить старые переключатели"), state: .pending),
            PlanStep(text: Demo.t("Check dark mode", "Проверить тёмную тему"), state: .pending),
        ], background: [
            BgTask(text: Demo.t("Run the UI test suite", "Прогнать UI-тесты"), kind: "command", sinceMs: Int64(Date().addingTimeInterval(-260).timeIntervalSince1970 * 1000), call: "t1", output: "/private/tmp/claude-demo/tasks/b1.output", command: "scripts/test-ios \"iPhone 18 Pro\""),
            BgTask(text: Demo.t("Wait for the build to finish", "Дождаться конца сборки"), kind: "monitor", sinceMs: Int64(Date().addingTimeInterval(-90).timeIntervalSince1970 * 1000), call: "t2", output: "/private/tmp/claude-demo/tasks/m1.output", command: "until [ -f build/done ]; do sleep 5; done"),
        ], mode: "default")
        list.store("demo:11").meta = Meta(model: "Sonnet 5", contextPct: 27, limits: [], plan: [], background: [], mode: nil)
        list.store("demo:5").meta = Meta(model: "gpt-6-astra", contextPct: 9, limits: [], plan: [], background: [], mode: nil)
        #if DEBUG
        stageForTests(model)
        #endif
    }

    #if DEBUG
    /// What the launch environment asks for (debug builds only).
    private static func stageForTests(_ model: AppModel) {
        let env = ProcessInfo.processInfo.environment
        let list = model.list
        // MAU_DEMO_EMPTY=1: paired, and nothing runs yet (the list's empty state).
        if env["MAU_DEMO_EMPTY"] == "1" { list.set([], visible: nil) }
        if env["MAU_DEMO_FORM"] == "1" {
            list.store("demo:1").form = QuestionForm(questions: [
                FormQuestion(question: Demo.t("Which login flow should the test cover?", "Какой вход должен проверять тест?"), header: Demo.t("Flow", "Вход"), multi: false, options: [
                    FormOption(label: Demo.t("Password", "Пароль"), description: Demo.t("The classic email and password form", "Обычная форма с почтой и паролем")),
                    FormOption(label: Demo.t("Magic link", "Ссылка на почту"), description: Demo.t("A one-time link sent by email", "Одноразовая ссылка в письме")),
                ]),
                FormQuestion(question: Demo.t("Where should it run?", "Где его запускать?"), header: Demo.t("Targets", "Платформы"), multi: true, options: [
                    FormOption(label: "iOS", description: ""),
                    FormOption(label: "Android", description: ""),
                    FormOption(label: "Web", description: ""),
                ]),
            ], requestId: env["MAU_DEMO_AGY"] == "1" ? "test-request" : nil)
        }
        // MAU_DEMO_BURST=1: four messages arrive at once in "demo:2" two seconds in.
        if env["MAU_DEMO_BURST"] == "1" {
            Task { @MainActor in
                try? await Task.sleep(for: .seconds(2))
                let s = list.store("demo:2")
                let next = s.nextIndex
                s.apply([.chat((0..<4).map { i in
                    ChatItem(idx: next + UInt64(i), role: i % 2 == 0 ? .assistant : .user,
                             text: "Burst message \(i + 1)", detail: nil, atMs: AppModel.nowMs, tool: nil, clipped: false)
                }, false, nil, next + 4)])
            }
        }
        // MAU_DEMO_LOST=1: the Mac stops answering (the banner comes after its few seconds).
        if env["MAU_DEMO_LOST"] == "1" { model.connection.pretendLost() }
        if !Demo.later.isEmpty && Demo.missed {
            Task { @MainActor in
                let s = list.store("demo:4")
                while model.path.last != "demo:4" { try? await Task.sleep(for: .milliseconds(30)) }
                try? await Task.sleep(for: .milliseconds(350))
                // MAU_DEMO_ITEMS_RESET=1: the Mac starts the chat over (a key it does not know):
                // empty first, then all of it.
                if ProcessInfo.processInfo.environment["MAU_DEMO_ITEMS_RESET"] == "1" {
                    let all = s.items + Demo.later
                    s.apply([.chat([], true, "other", 0)])
                    try? await Task.sleep(for: .milliseconds(250))
                    for chunk in stride(from: 0, to: all.count, by: 200).map({ Array(all[$0..<min($0 + 200, all.count)]) }) {
                        s.apply([.chat(chunk, false, nil, chunk.last!.idx + 1)])
                    }
                    return
                }
                // In the host's chunks of 200.
                for chunk in stride(from: 0, to: Demo.later.count, by: 200).map({ Array(Demo.later[$0..<min($0 + 200, Demo.later.count)]) }) {
                    s.apply([.chat(chunk, false, nil, chunk.last!.idx + 1)])
                }
                // MAU_DEMO_ITEMS_FLIP=1: the controls under the chat change height again and again
                // (Codex between turns: working or not, its plan there or not).
                if ProcessInfo.processInfo.environment["MAU_DEMO_ITEMS_FLIP"] == "1" {
                    let plan = (1...5).map { PlanStep(text: "Step \($0) of the plan, said in a few words", state: $0 < 3 ? .done : $0 == 3 ? .active : .pending) }
                    for i in 0..<40 {
                        try? await Task.sleep(for: .milliseconds(450))
                        s.status = i % 2 == 0 ? .idle : .working
                        s.meta = Meta(model: "gpt-6", contextPct: 40, limits: [], plan: i % 3 == 0 ? [] : plan, background: [], mode: nil)
                    }
                }
            }
        } else if !Demo.later.isEmpty {
            Task { @MainActor in
                let s = list.store("demo:4")
                for item in Demo.later {
                    try? await Task.sleep(for: .milliseconds(500))
                    s.apply([.chat([item], false, nil, item.idx + 1)])
                }
            }
        }
        // "demo:1/demo:1#toolu_demo" opens the session, then its subagent.
        if let open = env["MAU_DEMO_OPEN"] { model.path = open.split(separator: "/").map(String.init) }
        if env["MAU_DEMO_LIVE"] == "1" {
            // The demo's own sessions, sealed as the Mac seals them (the widget opens only that).
            let now = Date().timeIntervalSince1970
            let seal = PushKey.demoSeal
            let rows = [
                MauAttributes.Row(id: "demo:1", title: seal(Demo.t("Fix flaky login test on CI", "Нестабильный тест логина на CI")), status: "blocked",
                                  detail: seal("Do you want to make this edit to LoginTests.swift?"), since: now - 40),
                MauAttributes.Row(id: "demo:2", title: seal(Demo.t("Migrate settings screen to the new design system", "Перевести экран настроек на новую дизайн-систему")),
                                  status: "working", detail: nil, since: now - 312),
                MauAttributes.Row(id: "demo:3", title: seal(Demo.t("Release notes", "Заметки к выпуску")), status: "done", detail: nil, since: now - 900),
            ]
            Task {
                // The store's lock screen shows a notification beside it (scripts/readme-shots).
                _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge])
                // One at a time: a demo launched again ends the one before.
                for old in Activity<MauAttributes>.activities { await old.end(nil, dismissalPolicy: .immediate) }
                do {
                    _ = try Activity.request(attributes: MauAttributes(), content: .init(state: .init(rows: rows), staleDate: nil))
                    AppModel.log.notice("demo live activity started")
                } catch {
                    AppModel.log.notice("demo live activity: \(error.localizedDescription, privacy: .public)")
                }
            }
        }
        if let d = env["MAU_DEMO_DICTATION"] { Dictation.shared.demo(d, for: model.path.last ?? "demo:2") }
    }
    #endif
}

/// Sample data for the demo. Nothing here is used with a Mac.
enum Demo {
    /// What the demo's Mac says about its agents and holders, as a host does
    /// (host/src/capabilities.rs).
    static let capabilities: Capabilities = {
        func named(_ kind: String, _ ids: [String]) -> [Named] { ids.map { Named(id: $0, name: "\(kind).\($0)") } }
        let efforts = named("effort", ["low", "medium", "high", "max"])
        func agent(_ id: String, _ models: [(String, String)], switchModel: String, idleOnly: Bool, effort: String,
                   modes: [String] = [], compact: Bool, sendNow: Bool = false, commands: [String]) -> AgentSpec {
            AgentSpec(id: id, name: "agent.\(id)", starts: true, chat: true,
                      models: models.map { AgentModel(agent: id, id: $0.0, name: $0.1) }, switchModel: switchModel,
                      idleOnly: idleOnly, efforts: efforts, effortCommand: effort, modes: named("mode", modes),
                      compact: compact ? "/compact" : nil, sendNow: sendNow, shell: sendNow, commands: commands)
        }
        let codexCommands = ["/compact", "/new", "/model", "/approvals", "/review", "/status", "/init"]
        // A Mac with Codex Desktop (`MAU_DEMO_CODEX_APP=1`, the UI tests): New Session can start there.
        let codexApp = ProcessInfo.processInfo.environment["MAU_DEMO_CODEX_APP"] == "1"
            ? [agent("codex-app", [("gpt-6-app", "GPT-6-App")], switchModel: "/model {}", idleOnly: true,
                     effort: "/model --reasoning={}", compact: true, commands: codexCommands)]
            : []
        return Capabilities(
            agents: [
                agent("claude", [("fable", "Fable"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")], switchModel: "/model {}",
                      idleOnly: false, effort: "/effort {}", modes: ["default", "acceptEdits", "plan", "auto"], compact: true, sendNow: true,
                      commands: ["/compact", "/clear", "/context", "/model", "/effort", "/review", "/init", "/cost"]),
                agent("codex", [("gpt-6-astra", "GPT-6-Astra"), ("gpt-6-sol", "GPT-6-Sol")], switchModel: "/model {}", idleOnly: true,
                      effort: "/model --reasoning={}", compact: true, commands: codexCommands),
            ] + codexApp + [
                agent("omp", [], switchModel: "/switch {}", idleOnly: true, effort: "/effort {}", compact: false,
                      commands: ["/compact", "/clear", "/new", "/model", "/switch", "/effort", "/plan"]),
            ],
            holders: named("holder", ["herdr", "herdr-gui", "codex-app", "tmux"]),
            words: [
                "en": ["agent.claude": "Claude", "agent.codex": "Codex", "agent.codex-app": "Codex app", "agent.omp": "Oh My Pi",
                       "holder.herdr": "Herdr", "holder.herdr-gui": "Herdr GUI", "holder.codex-app": "Codex", "holder.tmux": "tmux",
                       "mode.default": "Ask", "mode.acceptEdits": "Edits", "mode.plan": "Plan", "mode.auto": "Auto",
                       "effort.low": "Low", "effort.medium": "Medium", "effort.high": "High", "effort.max": "Max",
                       "limit.5h": "5 hours", "limit.7d": "Week", "limit.30d": "Month", "count.today": "Tokens today", "count.7d": "Tokens in 7 days"],
                "ru": ["mode.default": "Спрашивать", "mode.acceptEdits": "Правки", "mode.plan": "План", "mode.auto": "Авто",
                       "effort.low": "Низкое", "effort.medium": "Среднее", "effort.high": "Высокое", "effort.max": "Макс.",
                       "limit.5h": "5 часов", "limit.7d": "Неделя", "limit.30d": "Месяц", "count.today": "Токены сегодня", "count.7d": "Токены за 7 дней"],
            ])
    }()

    struct Seed {
        var items: [ChatItem] = []
        var status: Status = .idle
        var choices: [Choice] = []
        var activity: String?
        var question: String?
    }

    static let folders = ["/Users/me/src/mau", "/Users/me/src/website", "/Users/me/notes"]

    /// The sample text in the app's language: Russian when it runs in Russian, else English.
    static func t(_ en: String, _ ru: String) -> String {
        Demo.ru ? ru : en
    }

    static var ru: Bool { Bundle.main.preferredLocalizations.first == "ru" }

    /// The session done with a reply you have not read.
    static let unread = "demo:11"

    /// What the agent of "Release notes" wrote.
    static let files: [String: String] = [
        "/Users/me/notes/release-notes.md": """
            # Mau 2.4

            ## New
            - **Files from the agents.** A report, a page or a PDF an agent made opens on the phone: from its card under the message, or from the session's files.
            - Each message shows its time.

            ## Fixed
            - The login test no longer fails on slow CI runners.
            - Reconnecting after a long sleep takes a second, not a minute.

            | Area | Changes |
            |---|---|
            | Chat | 4 |
            | Sessions | 2 |
            """,
        "/Users/me/notes/release-notes.html": """
            <!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
            <style>body{font:17px -apple-system,sans-serif;margin:24px;line-height:1.45;color:#1d1d1f;background:#fff}
            h1{font-size:28px}li{margin:6px 0}@media(prefers-color-scheme:dark){body{color:#f5f5f7;background:#111}}</style></head>
            <body><h1>Mau 2.4</h1><h2>New</h2><ul><li><b>Files from the agents</b> open on the phone.</li><li>Each message shows its time.</li></ul>
            <h2>Fixed</h2><ul><li>The login test no longer fails on slow CI runners.</li><li>Reconnecting after a long sleep takes a second.</li></ul></body></html>
            """,
    ]
    static let filesMs: Int64 = 1_795_000_000_000

    static func make() -> ([SessionInfo], [String: Seed]) {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        // The time the chat's messages show: now, or the screenshots' (MAU_DEMO_CLOCK).
        let at = clock ?? now
        // Herdr spaces in sidebar order: Mau 1, Notes 2, Website 3.
        let spaces = ["/Users/me/src/mau": ("w1", "Mau", UInt32(1)), "/Users/me/notes": ("w2", t("Notes", "Заметки"), 2),
                      "/Users/me/src/website": ("w3", t("Website", "Сайт"), 3)]
        func info(_ id: String, _ agent: String, _ title: String, _ cwd: String, _ status: Status, _ ago: Int64, seen: Bool = true, chat: Bool = true) -> SessionInfo {
            let space = spaces[cwd]
            return SessionInfo(id: id, backend: "herdr", agent: agent, title: title, cwd: cwd, status: status,
                               activityMs: now - ago, hasChat: chat, lastMessageMs: now - ago, lastReplyMs: now - ago,
                               seenMs: seen ? now : 0, group: space?.1 ?? (cwd as NSString).lastPathComponent,
                               space: space?.0, spaceOrder: space?.2 ?? 0)
        }
        var list = [
            info("demo:1", "claude", t("✳ Fix flaky login test on CI", "✳ Нестабильный тест логина на CI"), "/Users/me/src/mau", .blocked, 40_000, seen: false),
            info("demo:2", "codex", t("Migrate settings screen to the new design system", "Перевести экран настроек на новую дизайн-систему"), "/Users/me/src/website", .working, 5_000, seen: false),
            info("demo:11", "omp", t("Speed up search on the docs site", "Ускорить поиск по документации"), "/Users/me/src/website", .idle, 1_500_000, seen: false),
            info("demo:3", "claude", t("✳ Release notes", "✳ Заметки к выпуску"), "/Users/me/notes", .idle, 3_600_000),
            info("demo:4", "claude", t("✳ Relay reconnect backoff", "✳ Быстрое переподключение к реле"), "/Users/me/src/mau", .idle, 900_000),
            info("demo:5", "codex", t("Live Activity sizes", "Размеры Live Activity"), "/Users/me/src/mau", .idle, 7_200_000),
            info("demo:6", "claude", t("✳ Push buttons for plan approval", "✳ Кнопки одобрения плана в пушах"), "/Users/me/src/mau", .idle, 26_000_000),
            info("demo:7", "codex", t("Whisper warm-up on launch", "Прогрев Whisper при запуске"), "/Users/me/src/mau", .idle, 90_000_000),
            info("demo:8", "claude", t("✳ Pairing QR one-time secret", "✳ Одноразовый секрет в QR для пары"), "/Users/me/src/mau", .idle, 430_000_000),
            info("demo:10", "codex", t("Trip packing list", "Список вещей в поездку"), "/Users/me/notes", .idle, 900_000_000),
            info("demo:9", "claude", t("✳ Pricing page copy", "✳ Текст страницы с ценами"), "/Users/me/src/website", .idle, 10_000_000, seen: false),
        ]
        if ProcessInfo.processInfo.environment["MAU_DEMO_MANY"] == "1" {
            for n in 1...30 {
                list.append(info("demo:many\(n)", "claude", "Notes #\(n)", "/Users/me/src/mau", .idle, 30_000_000 + Int64(n) * 1000))
            }
        }
        // Two holders for the tests of their tabs (MAU_DEMO_TMUX): tmux's sessions, by its own.
        let allHolders = ProcessInfo.processInfo.environment["MAU_DEMO_HOLDERS"] == "1"
        if ProcessInfo.processInfo.environment["MAU_DEMO_TMUX"] == "1" || allHolders {
            func tmux(_ id: String, _ title: String, _ cwd: String, _ session: String, _ order: UInt32, _ ago: Int64) -> SessionInfo {
                SessionInfo(id: id, backend: "tmux", agent: "claude", title: title, cwd: cwd, status: .idle,
                            activityMs: now - ago, hasChat: true, lastMessageMs: now - ago, lastReplyMs: now - ago,
                            seenMs: now, group: (cwd as NSString).lastPathComponent, space: nil, spaceOrder: order,
                            holderGroup: session)
            }
            list += [tmux("demo:t1", "✳ Nightly backup script", "/Users/me/ops", "ops", 1, 600_000),
                     tmux("demo:t2", "✳ Disk usage report", "/Users/me/ops/reports", "ops", 1, 1_200_000)]
        }
        // All four holders besides Recent (MAU_DEMO_HOLDERS), to exercise horizontal tab scrolling.
        if allHolders {
            list += [
                SessionInfo(id: "demo:g1", backend: "herdr-gui", agent: "claude", title: "✳ Desktop window layout",
                            cwd: "/Users/me/src/mau", status: .idle, activityMs: now - 500_000, hasChat: true,
                            lastMessageMs: now - 500_000, lastReplyMs: now - 500_000, seenMs: now, group: "Desktop",
                            space: "gui1", spaceOrder: 0),
                SessionInfo(id: "demo:c1", backend: "codex-app", agent: "codex", title: "Codex thread review",
                            cwd: "/Users/me/src/mau", status: .idle, activityMs: now - 700_000, hasChat: true,
                            lastMessageMs: now - 700_000, lastReplyMs: now - 700_000, seenMs: now, group: "mau",
                            space: nil, spaceOrder: 0),
            ]
        }
        func msg(_ i: UInt64, _ role: Role, _ text: String) -> ChatItem {
            ChatItem(idx: i, role: role, text: text, detail: nil, atMs: at, tool: nil, clipped: false)
        }
        /// An edit names its file (`file`, the Mac's path).
        func step(_ i: UInt64, _ name: String, _ text: String, _ detail: String?, _ state: ToolState, _ output: String? = nil, file: String? = nil) -> ChatItem {
            ChatItem(idx: i, role: .tool, text: text, detail: detail, atMs: at, tool: Tool(name: name, state: state, output: output, agent: nil, files: file.map { [$0] } ?? []), clipped: false)
        }
        var first = Seed()
        first.items = [
            msg(0, .user, t("The login test fails about once in ten runs on CI. Find out why.",
                            "Тест логина падает на CI примерно в одном запуске из десяти. Выясни почему.")),
            msg(1, .assistant, t("I'll read the test first, and have a subagent go through the recent CI failures meanwhile.",
                                 "Сначала прочитаю тест, а субагент пока разберёт недавние падения на CI.")),
            {
                var a = step(2, "Agent", t("Agent: Find recent CI failures", "Agent: Найти недавние падения на CI"), nil, .done)
                a.tool?.agent = "toolu_demo"
                return a
            }(),
            step(3, "Read", "Read LoginTests.swift", nil, .done,
                 "func testLogin() async throws {\n    let app = try await launch()\n    try await app.login(user: \"demo\")\n    XCTAssertTrue(app.isLoggedIn)\n}"),
            step(4, "Bash", "$ rg -n \"sleep\" Tests", "rg -n \"sleep\" Tests", .done,
                 "Tests/LoginTests.swift:41: try await Task.sleep(for: .milliseconds(200))"),
            step(5, "Bash", "$ gh run view 4417 --log-failed", "gh run view 4417 --log-failed", .failed,
                 "error: could not find run 4417"),
            step(6, "Bash", "$ gh run list --workflow ci.yml -L 20", "gh run list --workflow ci.yml -L 20", .done,
                 "✓ main  CI  4419\nX main  CI  4418\n✓ main  CI  4416"),
            msg(7, .assistant, t("## Cause\nThe test waits a fixed **200 ms** for the session cookie. On a slow runner the cookie arrives later, so `isLoggedIn` is still false. Two of the last 50 runs failed this way.\n\n## Fix\n- wait for the cookie instead of sleeping\n- add a 5 s timeout",
                                 "## Причина\nТест ждёт cookie сессии ровно **200 мс**. На медленном раннере cookie приходит позже, и `isLoggedIn` ещё false. Так упали два из последних 50 запусков.\n\n## Исправление\n- ждать cookie, а не спать\n- добавить таймаут 5 с")),
            step(8, "Edit", "Edit LoginTests.swift",
                 "-     try await Task.sleep(for: .milliseconds(200))\n+     try await app.waitForCookie(timeout: .seconds(5))", .running,
                 file: "/Users/me/src/mau/Tests/LoginTests.swift"),
        ]
        first.status = .blocked
        first.question = "Do you want to make this edit to LoginTests.swift?"
        first.choices = [
            Choice(key: "1", label: "Yes", selected: true),
            Choice(key: "2", label: "Yes, and don't ask again for this file", selected: false),
            Choice(key: "3", label: "No, and tell Claude what to do differently", selected: false),
        ]
        var second = Seed()
        second.items = [
            msg(0, .user, t("Move the settings screen to the new components.", "Переведи экран настроек на новые компоненты.")),
            msg(1, .assistant, Demo.ru ? "Что куда переезжает:\n\n| Экран | Было | Стало |\n|---|---|---|\n| Настройки | `List` со своими строками | `Form` с `LabeledContent` |\n| Профиль | таблица UIKit | SwiftUI `Form` |\n| О программе | статичный HTML | `Text` с Markdown |\n\nИ тесты:\n\n| Тест | Итог | Время | Запуски | Заметки |\n|:--|:-:|--:|--:|---|\n| SettingsTests | прошёл | 1,2 с | 3 | |\n| ProfileTests | упал | 0,8 с | 3 | снимок отличается на 2 px |\n\nСейчас делаю `SettingsView`." : "Here is what moves where:\n\n| Screen | Old | New |\n|---|---|---|\n| Settings | `List` with custom rows | `Form` with `LabeledContent` |\n| Profile | UIKit table | SwiftUI `Form` |\n| About | static HTML | `Text` with Markdown |\n\nAnd the tests:\n\n| Test | Status | Time | Runs | Notes |\n|:--|:-:|--:|--:|---|\n| SettingsTests | passed | 1.2 s | 3 | |\n| ProfileTests | failed | 0.8 s | 3 | snapshot differs by 2 px |\n\nWorking on `SettingsView` now."),
            step(2, "exec", "$ rg -l SettingsView", "rg -l SettingsView", .done, "Sources/Settings/SettingsView.swift\nSources/App/RootView.swift"),
            step(3, "Edit", "Edit SettingsView.swift", "-     List {\n+     Form {", .done, file: "/Users/me/src/website/Sources/Settings/SettingsView.swift"),
            step(4, "exec", "$ swift build", "swift build", .done, "Build complete! (14.2s)"),
            msg(5, .assistant, t("Settings is on `Form` now and builds. Next: the colors and type move to tokens.",
                                 "Настройки уже на `Form` и собираются. Дальше цвета и шрифты переезжают в токены.")),
            step(6, "exec", "$ rg -n \"Color\\(red:\" Sources/Settings", "rg -n \"Color\\(red:\" Sources/Settings", .done,
                 "Sources/Settings/SettingsView.swift:88: .foregroundStyle(Color(red: 0.2, green: 0.4, blue: 1))\nSources/Settings/ProfileRow.swift:21: .background(Color(red: 0.95, green: 0.95, blue: 0.97))"),
            step(7, "Edit", "Edit ProfileRow.swift", "-     .background(Color(red: 0.95, green: 0.95, blue: 0.97))\n+     .background(Tokens.surface)", .done,
                 file: "/Users/me/src/website/Sources/Settings/ProfileRow.swift"),
            step(8, "exec", "$ swift test --filter Settings", "swift test --filter Settings", .running,
                 "Test Case 'SettingsTests.testToggles' passed (0.41 seconds)\nTest Case 'SettingsTests.testDarkMode' passed (0.38 seconds)\nTest Case 'ProfileTests.testRow' started"),
        ]
        second.status = .working
        second.activity = t("Working 42s", "Работает 42 с")
        var third = Seed()
        func wrote(_ i: UInt64, _ path: String) -> ChatItem {
            ChatItem(idx: i, role: .tool, text: "Write \((path as NSString).lastPathComponent)", detail: files[path].map { "+" + $0.replacingOccurrences(of: "\n", with: "\n+") },
                     atMs: at, tool: Tool(name: "Write", state: .done, output: nil, agent: nil, files: [path]), clipped: false)
        }
        third.items = [
            msg(0, .user, t("Write the release notes for 2.4 from the merged PRs: Markdown, and a page I can send.",
                            "Напиши заметки к выпуску 2.4 по слитым PR: Markdown и страницу, которую можно отправить.")),
            step(1, "Bash", "$ gh pr list --state merged -L 30", "gh pr list --state merged -L 30", .done,
                 "#212 Files from the agents\n#209 Each message shows its time\n#205 Wait for the cookie in testLogin"),
            wrote(2, "/Users/me/notes/release-notes.md"),
            wrote(3, "/Users/me/notes/release-notes.html"),
            msg(4, .assistant, t("Done: [release-notes.md](/Users/me/notes/release-notes.md) has the notes, and `/Users/me/notes/release-notes.html` is the page to send.",
                                 "Готово: заметки в [release-notes.md](/Users/me/notes/release-notes.md), а `/Users/me/notes/release-notes.html` — страница для отправки.")),
            msg(5, .assistant, t("To put the page online, run this here: the upload asks for your SSH key.\n\n```\n! scripts/publish-notes 2.4\n```\n\nTo see what goes out first: `! git log --oneline v2.3..v2.4`. Or tell me where to publish with `! <command>`.",
                                 "Чтобы выложить страницу, запустите это здесь: загрузка спросит ваш SSH-ключ.\n\n```\n! scripts/publish-notes 2.4\n```\n\nЧто уйдёт, можно сначала посмотреть: `! git log --oneline v2.3..v2.4`. Или скажите, куда публиковать, через `! <command>`.")),
        ]
        var sub = Seed()
        sub.items = [
            msg(0, .user, t("Find the CI runs of the last week where LoginTests failed, and what the failures say.",
                            "Найди запуски CI за неделю, где упал LoginTests, и что говорят ошибки.")),
            step(1, "Bash", "$ gh run list --workflow ci.yml -L 50 --json conclusion,databaseId", nil, .done),
            step(2, "Bash", "$ gh run view 4418 --log-failed", nil, .done,
                 "LoginTests.testLogin: XCTAssertTrue failed"),
            msg(3, .assistant, t("Two of the last 50 runs failed, both in `testLogin` on the same assertion: **isLoggedIn** was false right after the 200 ms sleep.",
                                 "Из последних 50 запусков упали два, оба в `testLogin` на одной проверке: **isLoggedIn** был false сразу после паузы в 200 мс.")),
        ]
        sub.status = .idle
        // Oh My Pi, done: measured, changed three files, measured again, ran the tests.
        var pi = Seed()
        let index = "/Users/me/src/website/src/search/index.ts", tokenize = "/Users/me/src/website/src/search/tokenize.ts"
        let tests = "/Users/me/src/website/src/search/search.test.ts"
        pi.items = [
            msg(0, .user, t("Search on the docs site takes two seconds. Make it fast.", "Поиск по документации думает две секунды. Сделай его быстрым.")),
            msg(1, .assistant, t("I'll measure it first.", "Сначала замерю.")),
            step(2, "Bash", "$ npm run bench:search", "npm run bench:search", .done, "search  p50 1840 ms  p95 2310 ms"),
            step(3, "Read", "Read index.ts", nil, .done,
                 "export function search(q: string) {\n  const index = buildIndex(pages)\n  return index.query(tokenize(q))\n}"),
            msg(4, .assistant, t("The index is built anew for **every query**. I'll build it once at startup and cache the tokens.",
                                 "Индекс строится **на каждый запрос**. Построю его один раз и закеширую токены.")),
            step(5, "Edit", "Edit index.ts",
                 "-export function search(q: string) {\n-  const index = buildIndex(pages)\n-  return index.query(tokenize(q))\n-}\n+const index = buildIndex(pages)\n+\n+export function search(q: string) {\n+  return index.query(tokenize(q))\n+}",
                 .done, file: index),
            step(6, "Edit", "Edit tokenize.ts",
                 "+const cache = new Map<string, string[]>()\n+\n export function tokenize(s: string) {\n-  return s.toLowerCase().split(/\\W+/)\n+  let t = cache.get(s)\n+  if (!t) {\n+    t = s.toLowerCase().split(/\\W+/)\n+    cache.set(s, t)\n+  }\n+  return t\n }",
                 .done, file: tokenize),
            step(7, "Edit", "Edit search.test.ts",
                 " import { search, buildIndex } from \"./index\"\n+\n+test(\"builds the index once\", () => {\n+  search(\"relay\")\n+  search(\"pairing\")\n+  expect(buildIndex).toHaveBeenCalledTimes(1)\n+})",
                 .done, file: tests),
            step(8, "Bash", "$ npm run bench:search", "npm run bench:search", .done, "search  p50 38 ms  p95 61 ms"),
            msg(9, .assistant, t("p50 went from **1840 ms to 38 ms**. Now the search tests.",
                                 "p50 упал с **1840 мс до 38 мс**. Теперь тесты поиска.")),
            step(10, "Bash", "$ npm test -- search", "npm test -- search", .done,
                 "✓ builds the index once (4 ms)\n✓ finds words with accents (2 ms)\n✓ ranks titles first (3 ms)\n✓ caches tokens per text (1 ms)\n\nTests: 14 passed, 14 total"),
            msg(11, .assistant, t("Done: search answers in **38 ms** instead of 1.8 s, and all 14 search tests pass. The index is built once at startup; tokens are cached per text.",
                                  "Готово: поиск отвечает за **38 мс** вместо 1,8 с, все 14 тестов проходят.")),
        ]
        var seeds = ["demo:1": first, "demo:2": second, "demo:3": third, "demo:11": pi, "demo:1#toolu_demo": sub]
        #if DEBUG
        if ProcessInfo.processInfo.environment["MAU_DEMO_AGY"] == "1",
           let i = list.firstIndex(where: { $0.id == "demo:1" }) {
            list[i].agent = "agy"
            seeds["demo:1"]?.choices = []
            seeds["demo:1"]?.question = nil
        }
        if ProcessInfo.processInfo.environment["MAU_DEMO_PEER"] == "1" {
            let next = UInt64(seeds["demo:1"]?.items.count ?? 0)
            seeds["demo:1"]?.items.append(ChatItem(idx: next, role: .user, text: t("DONE [03-dynamic-packages]: Report ready.", "DONE [03-dynamic-packages]: Отчёт готов."),
                                                   detail: nil, atMs: at, tool: nil, clipped: false, from: "t77"))
            seeds["demo:1"]?.choices = []
            seeds["demo:1"]?.question = nil
            seeds["demo:1"]?.status = .idle
        }
        // MAU_DEMO_LONG=1: "Relay reconnect backoff" has a long chat (scrolling checks).
        if ProcessInfo.processInfo.environment["MAU_DEMO_LONG"] == "1" { seeds["demo:4"] = long(now) }
        // MAU_DEMO_ITEMS=<file>: a real chat (the host's items as JSON) in "Relay reconnect
        // backoff", working: all but its last 40 items, those come two a second.
        // MAU_DEMO_ITEMS_BURST=1: only the first 100 are there; the rest comes at once when the
        // session opens, as the Mac sends what you missed.
        if let path = ProcessInfo.processInfo.environment["MAU_DEMO_ITEMS"], let all = items(path) {
            let burst = ProcessInfo.processInfo.environment["MAU_DEMO_ITEMS_BURST"] == "1"
            var seed = Seed()
            seed.items = burst ? Array(all.prefix(100)) : Array(all.dropLast(40))
            seed.status = .working
            seeds["demo:4"] = seed
            later = burst ? Array(all.dropFirst(100)) : Array(all.suffix(40))
            missed = burst
        }
        #endif
        return (list, seeds)
    }

    /// MAU_DEMO_CLOCK=9:38: the chats' messages written at that time today, to go with the
    /// screenshots' 9:41 in the status bar (debug builds only).
    static var clock: Int64? {
        #if DEBUG
        guard let v = ProcessInfo.processInfo.environment["MAU_DEMO_CLOCK"] else { return nil }
        let hm = v.split(separator: ":").compactMap { Int($0) }
        guard hm.count == 2, let date = Calendar.current.date(bySettingHour: hm[0], minute: hm[1], second: 0, of: Date()) else { return nil }
        return Int64(date.timeIntervalSince1970 * 1000)
        #else
        return nil
        #endif
    }

    /// What MAU_DEMO_ITEMS brings later, as if the agent worked.
    nonisolated(unsafe) static var later: [ChatItem] = []
    nonisolated(unsafe) static var missed = false

    #if DEBUG
    /// The host's chat items as JSON (serde's names).
    static func items(_ path: String) -> [ChatItem]? {
        guard let data = FileManager.default.contents(atPath: path),
              let list = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else { return nil }
        let roles: [String: Role] = ["User": .user, "Assistant": .assistant, "Tool": .tool, "Note": .note, "Recap": .recap]
        let states: [String: ToolState] = ["Running": .running, "Done": .done, "Failed": .failed]
        return list.compactMap { d in
            guard let idx = d["idx"] as? UInt64, let role = roles[d["role"] as? String ?? ""], let text = d["text"] as? String else { return nil }
            let tool = (d["tool"] as? [String: Any]).map { t in
                Tool(name: t["name"] as? String ?? "", state: states[t["state"] as? String ?? ""] ?? .done,
                     output: t["output"] as? String, agent: t["agent"] as? String, files: t["files"] as? [String] ?? [])
            }
            return ChatItem(idx: idx, role: role, text: text, detail: d["detail"] as? String,
                            atMs: d["at_ms"] as? Int64 ?? 0, tool: tool, clipped: d["clipped"] as? Bool ?? false, from: d["from"] as? String)
        }
    }

    /// A long chat with every kind of row, of uneven heights: what lazy rows misjudge.
    static func long(_ now: Int64) -> Seed {
        var items: [ChatItem] = []
        func add(_ role: Role, _ text: String, tool: Tool? = nil, detail: String? = nil) {
            items.append(ChatItem(idx: UInt64(items.count), role: role, text: text, detail: detail,
                                  atMs: now - Int64(400 - items.count) * 60_000, tool: tool, clipped: false))
        }
        for turn in 0..<60 {
            add(.user, turn % 3 == 0 ? "Turn \(turn): why does the relay reconnect so slowly after the Mac sleeps? Look at the backoff and tell me what to change."
                                     : "Turn \(turn): go on")
            for s in 0..<(turn % 4 + 1) {
                add(.tool, "$ rg -n backoff relay/src/client\(s).rs", tool: Tool(name: "Bash", state: s == 2 ? .failed : .done,
                    output: "relay/src/client.rs:41: let delay = backoff.next();", agent: nil, files: []),
                    detail: "rg -n backoff relay/src/client\(s).rs")
            }
            switch turn % 4 {
            case 0:
                add(.assistant, "## Turn \(turn)\nThe backoff doubles up to **60 s** and never resets after a good connection, so after a long sleep the first retry waits a full minute.\n\n```\nlet delay = min(self.delay * 2, Duration::from_secs(60)); // a long line that goes on past the edge of a phone screen\n```\n\n- reset the delay after a connection that lasted\n- cap it at 10 s while the app is in front")
            case 1:
                add(.assistant, "Short answer \(turn).")
            case 2:
                add(.assistant, "| Case | Before | After |\n|---|---|---|\n| Wake | 60 s | 1 s |\n| Flaky Wi-Fi | 30 s | 4 s |\n\nPath: /Users/me/src/mau/relay/src/reconnect/backoff_strategy_with_a_very_long_name_\(turn).rs")
            default:
                add(.assistant, String(repeating: "A longer paragraph that wraps over several lines on a phone, so its height is hard to guess before it is drawn. ", count: turn % 7 + 1))
            }
        }
        var seed = Seed()
        seed.items = items
        seed.status = .idle
        return seed
    }
    #endif
}
