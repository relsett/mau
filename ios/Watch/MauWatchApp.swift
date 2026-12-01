import SwiftUI

@main
struct MauWatchApp: App {
    @State private var path: [String] = []
    private let model = WatchModel.shared

    init() {
        WatchModel.shared.activate()
    }

    var body: some Scene {
        WindowGroup {
            NavigationStack(path: $path) {
                SessionsScreen(browser: model.browser)
                    .navigationDestination(for: String.self) { ChatScreen(model: model, browser: model.browser, id: $0) }
            }
            .sheet(isPresented: Binding(get: { model.stage != .idle }, set: { if !$0 { model.cancel() } })) {
                ReplyScreen(model: model)
            }
            #if DEBUG
            // Simulators: MAU_DEMO_OPEN=<session> opens its chat.
            .onAppear {
                if let open = ProcessInfo.processInfo.environment["MAU_DEMO_OPEN"] { path = [open] }
            }
            #endif
        }
    }
}

// MARK: - Sessions

/// The sessions, the ones that need you first.
struct SessionsScreen: View {
    let browser: WatchBrowser

    var body: some View {
        List {
            if let line = browser.line {
                StatusLine(line: line, updated: browser.sessions == nil ? nil : browser.updated)
                    .listRowBackground(Color.clear)
            }
            if let usage = browser.sessions?.usage, !usage.isEmpty {
                UsageCard(usage: usage)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets())
            }
            if let list = browser.sessions?.sessions, !list.isEmpty {
                ForEach(list) { s in
                    NavigationLink(value: s.id) { SessionRow(session: s) }
                }
            } else if browser.sessions != nil, browser.line == nil || browser.line == .phoneAway {
                // An empty list said as such only when it is the Mac's: while the phone is on
                // its way or not paired, the line above says why there is nothing.
                empty
            }
        }
        .navigationTitle("Mau")
        // The phone leaves every change for the watch while it runs: asking is for when it
        // does not (asleep), and for the line about it.
        .task(id: browser.pokes) {
            while !Task.isCancelled {
                await browser.loadSessions()
                try? await Task.sleep(for: .seconds(10))
            }
        }
    }

    /// Nothing runs on the Mac, or the iPhone is not paired with one yet.
    private var empty: some View {
        VStack(spacing: 6) {
            Image(systemName: "terminal")
                .font(.title3)
                .foregroundStyle(.secondary)
            Text("No agents yet")
                .font(.headline)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 8)
        .listRowBackground(Color.clear)
        .accessibilityElement(children: .combine)
    }
}

private struct SessionRow: View {
    let session: WatchSessions.Session

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            StatusDot(status: session.status, unread: session.unread)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: session.title)
                    .font(.headline)
                    .lineLimit(2)
                Text(verbatim: [session.group, session.lastMs > 0 ? Self.ago(session.lastMs) : ""].filter { !$0.isEmpty }.joined(separator: " · "))
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .padding(.vertical, 2)
    }

    /// "now", "5 min", "2 h", "3 d".
    static func ago(_ ms: Int64) -> String {
        let min = max(0, Int(Date().timeIntervalSince1970) - Int(ms / 1000)) / 60
        switch min {
        case 0: return String(localized: "now")
        case 1..<60: return String(localized: "\(min) min")
        case 60..<2880: return String(localized: "\(min / 60) h")
        default: return String(localized: "\(min / 1440) d")
        }
    }
}

private struct StatusDot: View {
    let status: String
    var unread = false

    var body: some View {
        Group {
            switch status {
            case "working":
                Image(systemName: "circle.dotted").foregroundStyle(.secondary)
                    .symbolEffect(.rotate, options: .repeat(.continuous))
                    .accessibilityLabel(Text("Working"))
            case "blocked":
                Image(systemName: "questionmark.circle.fill").foregroundStyle(.orange)
                    .accessibilityLabel(Text("Waiting for you"))
            default:
                Image(systemName: "circle.fill")
                    .imageScale(.small)
                    .foregroundStyle(unread ? Color.accentColor : Color.secondary.opacity(0.35))
                    .accessibilityLabel(Text("Unread"))
                    .accessibilityHidden(!unread)
            }
        }
        .font(.footnote)
        .frame(width: 14)
    }
}

/// How the phone and its Mac stand, in a line: a spinner while on its way, a sign when not,
/// and how old the list is when it may be behind.
private struct StatusLine: View {
    let line: WatchReach.Line
    /// When what is shown was made, said when something is wrong.
    var updated: Date?

    var body: some View {
        VStack(spacing: 2) {
            HStack(spacing: 6) {
                switch line {
                case .waiting, .mac(.connecting), .mac(.updating):
                    ProgressView().frame(width: 14, height: 14)
                case .mac(.unpaired):
                    Image(systemName: "link").foregroundStyle(.secondary)
                case .phoneSays:
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                case .mac:
                    Image(systemName: "wifi.exclamationmark").foregroundStyle(.orange)
                default:
                    Image(systemName: "iphone.slash").foregroundStyle(.orange)
                }
                Text(Self.text(line))
                    .fixedSize(horizontal: false, vertical: true)
            }
            .font(.footnote)
            if Self.mayBeOld(line), let updated {
                TimelineView(.periodic(from: .now, by: 30)) { _ in
                    Text("Updated \(updated.formatted(.relative(presentation: .named, unitsStyle: .abbreviated)))")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .frame(maxWidth: .infinity)
        .multilineTextAlignment(.center)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("status-line")
    }

    /// The list may be behind: how old it is is worth saying.
    static func mayBeOld(_ line: WatchReach.Line) -> Bool {
        switch line {
        case .mac(.unpaired), .mac(.fine), .mac(.connecting), .mac(.updating), .waiting: false
        case .phoneAway, .notInstalled, .phoneSays, .mac(.lost), .mac(.offline): true
        }
    }

    static func text(_ line: WatchReach.Line) -> String {
        switch line {
        case .waiting: String(localized: "Connecting to iPhone…")
        case .phoneAway: String(localized: "iPhone unreachable.")
        case .notInstalled: String(localized: "Install Mau on iPhone.")
        case .phoneSays(let text): text
        case .mac(.connecting): String(localized: "iPhone is connecting to the computer…")
        case .mac(.updating): String(localized: "Updating…")
        case .mac(.offline): String(localized: "iPhone can't reach the computer.")
        case .mac(.lost): String(localized: "Can't reach the computer.")
        case .mac(.unpaired): String(localized: "Connect a computer in Mau on iPhone.")
        case .mac(.fine): ""
        }
    }
}

/// The plan limits, an agent a line: a ring and a percentage per window.
private struct UsageCard: View {
    let usage: [WatchSessions.Usage]

    var body: some View {
        let agents = usage.reduce(into: [String]()) { if !$0.contains($1.agent) { $0.append($1.agent) } }
        VStack(spacing: 6) {
            ForEach(agents, id: \.self) { agent in
                HStack(spacing: 6) {
                    Text(verbatim: agent == "codex" ? "Codex" : "Claude")
                        .font(.caption2.weight(.semibold))
                    Spacer(minLength: 4)
                    ForEach(usage.filter { $0.agent == agent }, id: \.label) { u in
                        UsageRing(used: u.used, color: u.used >= 90 ? Color.red : u.used >= 75 ? Color.orange : Color.accentColor,
                                  track: Color.white.opacity(0.15))
                        Text(verbatim: "\(LimitName.short(u.label)) \(Int(u.used.rounded()))%")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
                .lineLimit(1)
                .minimumScaleFactor(0.8)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Color.white.opacity(0.08), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
    }
}

// MARK: - A chat

/// A session's recent messages, what it waits for, and a spoken reply.
struct ChatScreen: View {
    let model: WatchModel
    let browser: WatchBrowser
    let id: String

    var body: some View {
        let chat = browser.chats[id]
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    if let line = browser.phoneLine {
                        StatusLine(line: line)
                    }
                    if let chat {
                        if chat.items.isEmpty, chat.loading == true {
                            // The phone answers but has nothing yet: on its way, unless its Mac
                            // is out of reach (then that, not a spinner for ever).
                            if browser.phoneLine == nil {
                                if let line = browser.line, line.isProblem { StatusLine(line: line) } else { loading }
                            }
                        } else {
                            ForEach(chat.items) { Bubble(item: $0).id($0.id) }
                        }
                        state(chat)
                    } else if browser.phoneLine == nil {
                        loading
                    }
                    // Small, under what you read: the chat is the screen, not the button.
                    Button { Task { await model.record(to: id) } } label: {
                        Label("Reply", systemImage: "mic.fill")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(Color.accentColor)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 6)
                            .background(Color.accentColor.opacity(0.2), in: Capsule())
                            // Small to see, the whole row to tap.
                            .frame(maxWidth: .infinity, minHeight: 40)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .handGestureShortcut(.primaryAction)
                    .padding(.top, 4)
                    .id("bottom")
                }
            }
            // At the start of the newest message: a long one reads from its top, not its end.
            .onChange(of: chat?.items.last?.id) { _, last in if let last { proxy.scrollTo(last, anchor: .top) } }
            .onAppear { if let last = chat?.items.last?.id { proxy.scrollTo(last, anchor: .top) } }
        }
        .navigationTitle(Text(verbatim: chat?.title ?? browser.sessions?.sessions.first { $0.id == id }?.title ?? ""))
        .task(id: browser.pokes) {
            let started = Date()
            while !Task.isCancelled {
                await browser.loadChat(id)
                // The phone said it is on its way: ask again soon, for a while.
                let soon = browser.chats[id]?.loading == true && Date().timeIntervalSince(started) < 15
                try? await Task.sleep(for: .seconds(soon ? 1 : 4))
            }
        }
    }

    private var loading: some View {
        VStack(spacing: 6) {
            ProgressView()
            Text("Loading…")
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 12)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("chat-loading")
    }

    @ViewBuilder private func state(_ chat: WatchChat) -> some View {
        switch chat.status {
        case "working":
            HStack(spacing: 6) {
                StatusDot(status: "working")
                Text("Working…")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
        case "blocked":
            VStack(alignment: .leading, spacing: 6) {
                if let q = chat.question {
                    Text(verbatim: q).font(.footnote.weight(.semibold))
                }
                ForEach(chat.choices, id: \.key) { c in
                    let sending = browser.choosing?.session == id && browser.choosing?.key == c.key
                    Button { browser.answer(c.key, in: id) } label: {
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Text(verbatim: c.key).foregroundStyle(Color.accentColor).fontWeight(.semibold)
                            Text(verbatim: c.label)
                            if sending {
                                Spacer(minLength: 0)
                                ProgressView().frame(width: 16, height: 16)
                                    .accessibilityIdentifier("choice-sending")
                            }
                        }
                        .font(.footnote)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .buttonStyle(Tile())
                    .accessibilityIdentifier("choice-\(c.key)")
                    .disabled(browser.choosing != nil)
                    .opacity(browser.choosing != nil && !sending ? 0.5 : 1)
                }
                if let failed = browser.answerFailed[id] {
                    Label { Text(verbatim: failed.text) } icon: { Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange) }
                        .font(.footnote)
                        .accessibilityIdentifier("answer-failed")
                }
            }
        default:
            EmptyView()
        }
    }
}

private struct Bubble: View {
    let item: WatchChat.Item

    var body: some View {
        let mine = item.role == "user"
        Text(Self.markdown(item.text))
            .font(.footnote)
            .padding(.horizontal, mine ? 10 : 0)
            .padding(.vertical, mine ? 7 : 0)
            .background(mine ? Color.accentColor.opacity(0.3) : .clear, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
    }

    /// Bold, italics and code, but no links: a tap on the wrist would open whatever an agent
    /// wrote, with no way to see where it goes first. Parsed once per text: messages are whole
    /// now, and the chat is asked for again every few seconds.
    @MainActor static func markdown(_ s: String) -> AttributedString {
        if let a = parsed[s] { return a }
        var a = (try? AttributedString(markdown: s, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(s)
        for run in a.runs where run.link != nil { a[run.range].link = nil }
        if parsed.count > 100 { parsed.removeAll() }
        parsed[s] = a
        return a
    }

    @MainActor private static var parsed: [String: AttributedString] = [:]
}

// MARK: - A reply under way

/// A spoken reply under way: listening, then sending. The sheet's own close button cancels it.
struct ReplyScreen: View {
    let model: WatchModel

    var body: some View {
        switch model.stage {
        case .idle:
            EmptyView()
        case .recording:
            VStack(spacing: 10) {
                Spacer(minLength: 0)
                Levels(levels: model.levels)
                    .frame(height: 44)
                TimelineView(.periodic(from: .now, by: 1)) { ctx in
                    Text(Duration.seconds(ctx.date.timeIntervalSince(model.started)).formatted(.time(pattern: .minuteSecond)))
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                Button { Task { await model.finish() } } label: {
                    Image(systemName: "stop.fill")
                        .font(.title3)
                        .frame(width: 56, height: 56)
                }
                .buttonStyle(.borderedProminent)
                .buttonBorderShape(.circle)
                .tint(.red)
                .handGestureShortcut(.primaryAction)
                .accessibilityLabel("Stop")
            }
            .frame(maxWidth: .infinity)
        case .sending where model.queued:
            Page {
                progress("Waiting for iPhone…")
                Text("Open Mau on iPhone to send.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
        case .sending:
            progress("Sending…")
        case .failed(let message):
            Page {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.title2)
                    .foregroundStyle(.orange)
                Text(verbatim: message)
                    .font(.footnote)
                    .multilineTextAlignment(.center)
                if let session = model.target {
                    WideButton(title: "Say it again", symbol: "mic.fill") { Task { await model.record(to: session) } }
                        .padding(.top, 2)
                } else {
                    WideButton(title: "Close", symbol: "xmark") { model.cancel() }
                        .padding(.top, 2)
                }
            }
        }
    }

    private func progress(_ text: LocalizedStringKey) -> some View {
        VStack(spacing: 8) {
            ProgressView()
            Text(text).font(.footnote).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// A scrolling column, its content centered across.
private struct Page<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        ScrollView {
            VStack(spacing: 10) { content }
                .frame(maxWidth: .infinity)
        }
    }
}

/// The screen's main step, as wide as the screen; Double Tap (finger and thumb) presses it.
private struct WideButton: View {
    let title: LocalizedStringKey
    let symbol: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Label(title, systemImage: symbol)
                .font(.headline)
                .frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
        .handGestureShortcut(.primaryAction)
    }
}

/// A choice to tap: a card, its text from the left.
private struct Tile: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(Color.white.opacity(configuration.isPressed ? 0.22 : 0.12), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }
}

/// The last moments' loudness as bars.
private struct Levels: View {
    let levels: [Float]

    var body: some View {
        HStack(alignment: .center, spacing: 3) {
            ForEach(Array(levels.enumerated()), id: \.offset) { _, l in
                Capsule().fill(Color.accentColor).frame(width: 4, height: max(4, CGFloat(l) * 44))
            }
        }
        .animation(.linear(duration: 0.1), value: levels)
    }
}

