import SwiftUI

// The chat's rows: your messages, the agent's notes, steps, subagents, the working line.

struct DayRow: View {
    let text: String

    var body: some View {
        Text(verbatim: text)
            .font(.footnote.weight(.medium))
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 6)
    }
}

/// When a message was written, under it: "14:05". The day is in the `DayRow` above.
struct Stamp: View {
    let ms: Int64

    var body: some View {
        if ms > 0 {
            Text(Date(timeIntervalSince1970: Double(ms) / 1000), format: .dateTime.hour().minute())
                .font(.caption2.monospacedDigit())
                .foregroundStyle(.tertiary)
        }
    }
}

/// Your message before the transcript has it: sending (faded), sent, or failed with Retry.
struct OutgoingBubble: View {
    @Environment(AppModel.self) private var model
    let item: Outgoing
    let store: SessionStore
    @State private var selecting = false

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            if let images = item.images, !images.isEmpty { Thumbs(names: images) }
            if !item.text.isEmpty {
            // Until the transcript has it: long ones show their beginning (see `LongText`).
            Text(verbatim: LongText.clip(item.text, limit: UserBubble.limit) ?? item.text)
                .font(ChatFont.text)
                .lineSpacing(ChatFont.lineSpacing - 1)
                .foregroundStyle(.white)
                .padding(.horizontal, 14)
                .padding(.vertical, 11)
                .background(Palette.fill.opacity(item.deliveredAt == nil && !item.failed ? 0.55 : 1),
                            in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
                .contextMenu {
                    Button { UIPasteboard.general.string = item.text } label: {
                        Label("Copy", systemImage: "doc.on.doc")
                    }
                    Button { selecting = true } label: {
                        Label("Select Text", systemImage: "selection.pin.in.out")
                    }
                    if item.failed {
                        Button {
                            store.outbox.removeAll { $0.id == item.id }
                            store.injected = item.text
                        } label: {
                            Label("Edit", systemImage: "pencil")
                        }
                        Button(role: .destructive) {
                            store.outbox.removeAll { $0.id == item.id }
                        } label: {
                            Label("Delete", systemImage: "trash")
                        }
                    }
                }
            }
            HStack(spacing: 6) {
                if item.failed {
                    CatImage(cat: .error, size: 28)
                    if let error = item.error {
                        Text(verbatim: error)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                            .multilineTextAlignment(.trailing)
                    }
                    Button("Retry") { model.retry(item.id, in: store) }
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(Palette.danger)
                        .frame(minHeight: 44)
                } else if item.deliveredAt == nil {
                    Loader(size: 12)
                } else {
                    // On the Mac; a busy agent picks it up when its turn ends.
                    Text(store.status == .working ? "Queued" : "Sent")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    // Some agents take it right away (Claude Code).
                    if store.status == .working, let agent = model.info(store.id)?.agent,
                       Catalog.shared.agent(agent, on: HostID.split(store.id).host)?.sendNow == true {
                        Button { model.sendNow(store) } label: {
                            Label("Send now", systemImage: "bolt.fill")
                                .font(.footnote.weight(.semibold))
                                .padding(.horizontal, 12)
                                .frame(minHeight: 32)
                                .background(Palette.accent.opacity(0.12), in: Capsule())
                                .frame(minHeight: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(Palette.accent)
                        .accessibilityIdentifier("send-now")
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.leading, 44)
        .padding(.top, 10)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(item.failed ? "outbox-failed" : item.deliveredAt == nil ? "outbox-pending" : "outbox-sent")
        .sheet(isPresented: $selecting) { SelectTextSheet(text: item.text) }
    }
}

// MARK: - Messages

/// A very long message shows its beginning and "Show all": laying out a whole log pasted into
/// a chat held the main thread for seconds, on every redraw of the chat.
enum LongText {
    /// The beginning of `text` up to `limit` characters, cut at a line's end when one is near;
    /// nil when the whole of it is short enough.
    static func clip(_ text: String, limit: Int) -> String? {
        // Bytes first: counting characters walks the whole string.
        guard text.utf8.count > limit else { return nil }
        let head = text.prefix(limit)
        guard head.endIndex < text.endIndex else { return nil }
        if let cut = head.lastIndex(of: "\n"), head.distance(from: head.startIndex, to: cut) > limit / 2 {
            return String(head[..<cut])
        }
        return String(head) + "…"
    }
}

/// "Show all" under a clipped message.
struct ShowAllButton: View {
    var tint: Color = Palette.accent
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text("Show all")
                .font(.footnote.weight(.semibold))
                .foregroundStyle(tint)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("show-all")
    }
}

/// The agent's answer, as Markdown; a very long one clipped until asked for.
struct AssistantText: View {
    let text: String
    /// Buttons for the commands the agent asks you to run; nil: none.
    var run: RunCommands?
    @State private var all = false

    static let limit = 8_000

    var body: some View {
        let clipped = all ? nil : LongText.clip(text, limit: Self.limit)
        VStack(alignment: .leading, spacing: 6) {
            // Not while clipped: the cut may fall inside a command.
            MarkdownView(text: clipped ?? text, run: clipped == nil ? run : nil)
            if clipped != nil { ShowAllButton { all = true } }
        }
    }
}

struct UserBubble: View {
    let text: UserText
    @State private var all = false

    static let limit = 3_000

    var body: some View {
        HStack {
            Spacer(minLength: 44)
            VStack(alignment: .trailing, spacing: 6) {
                if !text.photos.isEmpty { Thumbs(names: text.photos) }
                if text.missing > 0 {
                    Label(String(text.missing), systemImage: "photo")
                        .font(ChatFont.note)
                        .foregroundStyle(.secondary)
                }
                if !text.text.isEmpty {
                    let clipped = all ? nil : LongText.clip(text.text, limit: Self.limit)
                    Text(verbatim: clipped ?? text.text)
                        .font(ChatFont.text)
                        .lineSpacing(ChatFont.lineSpacing - 1)
                        .foregroundStyle(.white)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 11)
                        .background(Palette.fill, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
                        .messageMenu(text.text)
                    if clipped != nil { ShowAllButton { all = true } }
                }
            }
        }
    }
}

/// A message from another terminal (`hc send`): left-aligned in sunken fill with a sender badge,
/// distinct from your own blue bubbles and this agent's replies.
struct PeerBubble: View {
    let from: String
    let text: String
    @State private var all = false

    var body: some View {
        let clipped = all ? nil : LongText.clip(text, limit: UserBubble.limit)
        VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 5) {
                    Image(systemName: "arrow.turn.down.right")
                    Text(verbatim: from)
                }
                .font(.caption.weight(.semibold).monospaced())
                .foregroundStyle(.secondary)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .background(Palette.quiet, in: Capsule())
                .accessibilityIdentifier("peer-from")
                Text(verbatim: clipped ?? text)
                    .font(ChatFont.text)
                    .lineSpacing(ChatFont.lineSpacing - 1)
                    .foregroundStyle(.primary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Palette.sunken, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            .messageMenu(text)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("peer-message")
            if clipped != nil { ShowAllButton { all = true } }
        }
    }
}

/// A long press on a message: copy all of it, or open it to select a part. In place of
/// selecting a paragraph at a time, which took the long press for itself.
private struct MessageMenu: ViewModifier {
    /// What goes to the pasteboard: the text as shown (an agent's Markdown without its marks).
    let text: String
    @State private var selecting = false

    func body(content: Content) -> some View {
        content
            .environment(\.selectsText, false)
            .contentShape(.contextMenuPreview, RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
            .contextMenu {
                Button { UIPasteboard.general.string = text } label: {
                    Label("Copy", systemImage: "doc.on.doc")
                }
                Button { selecting = true } label: {
                    Label("Select Text", systemImage: "selection.pin.in.out")
                }
            }
            .sheet(isPresented: $selecting) { SelectTextSheet(text: text) }
    }
}

extension View {
    func messageMenu(_ text: String) -> some View { modifier(MessageMenu(text: text)) }
    /// The agent's message: Markdown, copied as it reads.
    func messageMenu(markdown: String) -> some View { modifier(MessageMenu(text: Markdown.plain(markdown))) }
}

/// A whole message to select a part of and copy.
struct SelectTextSheet: View {
    let text: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            SelectableTextView(text: text)
                .navigationTitle("Select Text")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
                }
        }
    }
}

/// UIKit's text view: SwiftUI's `Text` selects only all of itself on iOS.
private struct SelectableTextView: UIViewRepresentable {
    let text: String

    func makeUIView(context: Context) -> UITextView {
        let v = UITextView()
        v.isEditable = false
        v.isSelectable = true
        v.font = .preferredFont(forTextStyle: .body)
        v.adjustsFontForContentSizeCategory = true
        v.textContainerInset = UIEdgeInsets(top: 16, left: 12, bottom: 16, right: 12)
        v.accessibilityIdentifier = "select-text"
        return v
    }

    func updateUIView(_ v: UITextView, context: Context) {
        if v.text != text { v.text = text }
    }
}

/// "▶ bin/deploy prod" under a command the agent asks you to run in the session: one tap
/// sends it as your message, as if typed. Once sent it shows a tick, and running it again
/// asks first: a command must not run twice by a slip. The whole command shows, wrapped: the
/// part a short label would hide could be the one that matters.
struct RunButton: View {
    let command: String
    let run: RunCommands
    @State private var again = false
    @State private var taps = 0

    var body: some View {
        let done = run.done(command)
        Button {
            if done { again = true } else { send() }
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: done ? "checkmark" : "play.fill")
                Text(verbatim: String(command.dropFirst(2)).trimmingCharacters(in: .whitespacesAndNewlines))
                    .font(ChatFont.code)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .font(.footnote.weight(.semibold))
            .padding(.horizontal, 12)
            .padding(.vertical, 7)
            .frame(minHeight: 32)
            .background(Palette.accent.opacity(0.12), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(Palette.accent)
        .sensoryFeedback(.impact(weight: .light), trigger: taps)
        .confirmationDialog("Run it again?", isPresented: $again, titleVisibility: .visible) {
            Button("Run Again") { send() }
        } message: {
            Text(verbatim: command)
        }
        .accessibilityLabel(Text("Run \(command)"))
        .accessibilityValue(done ? Text("Sent") : Text(verbatim: ""))
        .accessibilityIdentifier("run-command")
    }

    private func send() {
        run.send(command)
        taps += 1
    }
}

/// Photos sent with a message; a tap shows one full screen.
struct Thumbs: View {
    let names: [String]
    @State private var open: String?

    var body: some View {
        // Wraps onto more rows instead of growing past the screen: one wide row pushes
        // everything right-aligned in the chat off the edge.
        Wrap(spacing: 6) {
            ForEach(names, id: \.self) { name in
                let side: CGFloat = names.count == 1 ? 180 : 96
                if Uploads.isImage(name) {
                    // A button, so VoiceOver can open it too.
                    Button { open = name } label: {
                        LocalImage(url: Uploads.url(name), points: side)
                            .frame(width: side, height: side)
                            .clipShape(RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(Text("Photo"))
                    .accessibilityIdentifier("photo")
                } else {
                    FileTile(name: name)
                        .frame(width: 150, height: 64)
                        .clipShape(RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                        .accessibilityIdentifier("photo")
                }
            }
        }
        .fullScreenCover(item: Binding(get: { open.map(PhotoName.init) }, set: { open = $0?.id })) { p in
            ZStack(alignment: .topTrailing) {
                Color.black.ignoresSafeArea()
                LocalImage(url: Uploads.url(p.id), points: Thumbnails.fullScreen, fill: false)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                Button { open = nil } label: {
                    Image(systemName: "xmark").font(.title3.weight(.semibold)).foregroundStyle(.white).padding(20)
                }
                .accessibilityLabel("Close")
            }
        }
    }
}

struct PhotoName: Identifiable { let id: String }

/// Rows of fixed-size tiles, filled right to left like a bubble, as many per row as fit.
struct Wrap: Layout {
    var spacing: CGFloat

    /// As many per row as fit, then evened out: four photos are two by two, not three and one.
    private func rows(_ subviews: Subviews, width: CGFloat) -> [[Int]] {
        let greedy = rows(subviews, width: width, most: .max)
        guard greedy.count > 1 else { return greedy }
        let even = (subviews.count + greedy.count - 1) / greedy.count
        return rows(subviews, width: width, most: even)
    }

    private func rows(_ subviews: Subviews, width: CGFloat, most: Int) -> [[Int]] {
        var rows: [[Int]] = [[]]
        var used: CGFloat = 0
        for i in subviews.indices {
            let w = subviews[i].sizeThatFits(.unspecified).width
            let row = rows[rows.count - 1]
            if !row.isEmpty && (used + spacing + w > width || row.count >= most) {
                rows.append([])
                used = 0
            }
            used += (rows[rows.count - 1].isEmpty ? 0 : spacing) + w
            rows[rows.count - 1].append(i)
        }
        return rows
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        var size = CGSize.zero
        for row in rows(subviews, width: width) {
            let sizes = row.map { subviews[$0].sizeThatFits(.unspecified) }
            size.width = max(size.width, sizes.map(\.width).reduce(0, +) + spacing * CGFloat(max(row.count - 1, 0)))
            size.height += (size.height > 0 ? spacing : 0) + (sizes.map(\.height).max() ?? 0)
        }
        return size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in rows(subviews, width: bounds.width) {
            var x = bounds.maxX
            var tallest: CGFloat = 0
            for i in row.reversed() {
                let size = subviews[i].sizeThatFits(.unspecified)
                x -= size.width
                subviews[i].place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
                x -= spacing
                tallest = max(tallest, size.height)
            }
            y += tallest + spacing
        }
    }
}

struct NoteRow: View {
    let text: String

    var body: some View {
        HStack(spacing: 10) {
            line
            Text(verbatim: text)
                .font(ChatFont.note)
                .foregroundStyle(.secondary)
                .lineLimit(2)
                .multilineTextAlignment(.center)
                .layoutPriority(1)
            line
        }
        .padding(.vertical, 4)
    }

    private var line: some View {
        Rectangle().fill(Color(.separator)).frame(height: 0.5).frame(maxWidth: 40)
    }
}

/// The agent is mid-turn: the arc and "Working…" (or "Stopping…").
struct WorkingRow: View {
    var stopping = false
    /// The Mac is out of reach: it was working when last heard from.
    var stale = false

    var body: some View {
        HStack(spacing: 10) {
            if stale {
                Circle().fill(Color.secondary.opacity(0.5)).frame(width: 8, height: 8)
                Text("Cut off while working")
                    .font(ChatFont.note)
                    .foregroundStyle(.secondary)
            } else {
                Loader(size: 14)
                (stopping ? Text("Stopping…") : Text("Working…"))
                    .font(ChatFont.note)
                    .foregroundStyle(.secondary)
            }
        }
        .frame(minHeight: 28)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("working")
    }
}

// MARK: - Tool calls

/// A run of tool calls as one quiet card: the latest step shows; tap to see them all.
/// Equal by what it shows (its steps, live or not, which of its rows are open), not by its
/// closure: the chat redraws on every new item, and every card ran its body again with it.
struct StepsCard: View, @MainActor Equatable {
    let steps: [ChatItem]
    /// The agent is working and this is the newest card.
    let live: Bool
    @Binding var open: Set<UInt64>
    /// Fetches a clipped step in full.
    let load: (UInt64) -> Void

    private var id: UInt64 { steps[0].idx }
    private var expanded: Bool { open.contains(id) }

    /// The open rows that are this card's: itself and its steps.
    private var openHere: Set<UInt64> {
        open.filter { k in k == id || steps.contains { ($0.idx | (1 << 63)) == k } }
    }

    static func == (a: StepsCard, b: StepsCard) -> Bool {
        a.live == b.live && a.steps == b.steps && a.openHere == b.openHere
    }
    private var failed: Int { steps.filter { $0.tool?.state == .failed }.count }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if expanded {
                header
                ForEach(steps, id: \.idx) { step in
                    Divider().padding(.leading, 44).opacity(0.6)
                    StepRow(step: step, live: live, open: $open, load: load)
                }
            } else if let last = steps.last {
                Button(action: toggle) {
                    HStack(spacing: 0) {
                        // The newest step slides in over the one before.
                        StepLine(step: last, live: live)
                            .id(last.idx)
                            .transition(.asymmetric(insertion: .opacity.combined(with: .offset(y: 8)), removal: .opacity))
                        // How many, and how many failed, in words: not a dot in the corner.
                        if steps.count > 1 || failed > 0 {
                            HStack(spacing: 6) {
                                if failed > 0 {
                                    Text("\(failed) failed")
                                        .foregroundStyle(Palette.danger)
                                    if steps.count > 1 { Text(verbatim: "·").foregroundStyle(.secondary) }
                                }
                                if steps.count > 1 {
                                    Text("\(steps.count) steps")
                                        .foregroundStyle(.secondary)
                                }
                            }
                            .font(.footnote.monospacedDigit())
                            .contentTransition(.numericText())
                            .fixedSize()
                            .padding(.trailing, 12)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("steps")
            }
        }
        .background(Palette.sunken, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
    }

    private var header: some View {
        Button(action: toggle) {
            HStack {
                Text("\(steps.count) steps")
                    .font(ChatFont.note.weight(.semibold))
                    .foregroundStyle(.secondary)
                Spacer()
                Image(systemName: "chevron.up")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(.tertiary)
            }
            .padding(.horizontal, 14)
            .frame(minHeight: 40)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func toggle() {
        withAnimation(.snappy) {
            if expanded { open.remove(id) } else { open.insert(id) }
        }
    }
}

struct StepRow: View {
    let step: ChatItem
    let live: Bool
    @Binding var open: Set<UInt64>
    let load: (UInt64) -> Void

    private var key: UInt64 { step.idx | (1 << 63) }
    private var hasMore: Bool { step.detail != nil || step.tool?.output != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.snappy) {
                    if open.contains(key) { open.remove(key) } else { open.insert(key) }
                }
                if open.contains(key) && step.clipped { load(step.idx) }
            } label: {
                StepLine(step: step, live: live).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(!hasMore)
            if open.contains(key) {
                VStack(alignment: .leading, spacing: 8) {
                    if let detail = step.detail, detail != step.text.dropFirst(2) {
                        DiffAware(text: String(detail.prefix(6000)))
                    }
                    if let output = step.tool?.output {
                        CodeBlock(text: String(output.prefix(8000)), font: .caption.monospaced(),
                                  tint: step.tool?.state == .failed ? Palette.danger : nil)
                    }
                }
                .padding(.horizontal, 12)
                .padding(.bottom, 12)
            }
        }
    }
}

/// Where things stand, in the agent's words, for someone coming back to the session.
struct RecapCard: View {
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label("Recap", systemImage: "text.quote")
                .font(.footnote.weight(.semibold))
                .foregroundStyle(.secondary)
            Text(verbatim: text)
                .font(ChatFont.text)
                .foregroundStyle(.primary)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Palette.surface, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("recap")
    }
}

/// A subagent the agent started: what it was asked to do; a tap opens its own chat.
struct SubagentRow: View {
    let item: ChatItem
    let session: String
    let live: Bool

    var body: some View {
        NavigationLink(value: "\(session)#\(item.tool?.agent ?? "")") {
            HStack(spacing: 12) {
                Image(systemName: "person.2.fill")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .frame(width: 32, height: 32)
                VStack(alignment: .leading, spacing: 1) {
                    Text(verbatim: Self.name(item))
                        .font(ChatFont.note.weight(.semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                    Text("Subagent")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 4)
                switch item.tool?.state {
                case .running where live:
                    Loader(size: 12)
                case .failed:
                    Image(systemName: "exclamationmark.circle.fill").font(.footnote).foregroundStyle(Palette.danger)
                default:
                    EmptyView()
                }
                Image(systemName: "chevron.right")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(.tertiary)
            }
            .padding(.horizontal, 12)
            .frame(minHeight: 56)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(Palette.sunken, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .accessibilityIdentifier("subagent")
    }

    /// "Agent: Look around" → "Look around".
    static func name(_ item: ChatItem) -> String {
        item.text.hasPrefix("Agent: ") ? String(item.text.dropFirst(7)) : item.text
    }
}

/// A subagent's own chat, read-only: it takes its orders from the agent, not from you.
struct SubagentView: View {
    /// "<session id>#<agent>".
    let id: String
    @Environment(AppModel.self) private var model
    @State private var link: LinkState = .fine

    var body: some View {
        let store = model.store(id)
        VStack(spacing: 0) {
            if store.gone && store.items.isEmpty {
                ContentUnavailableView("No chat", systemImage: "person.2")
            } else {
                ChatView(store: store, hasChat: true)
            }
        }
        .background(Palette.page)
        .navigationTitle(Text(verbatim: title))
        .navigationBarTitleDisplayMode(.inline)
        .backSwipeFromEdgeOnly()
        .modifier(LinkWatch(store: store, shown: $link))
        .modifier(LinkSubtitle(state: link))
    }

    private var title: String {
        guard let cut = id.firstIndex(of: "#") else { return "" }
        let agent = String(id[id.index(after: cut)...])
        let item = model.store(String(id[..<cut])).items.last { $0.tool?.agent == agent }
        return item.map(SubagentRow.name) ?? String(localized: "Subagent")
    }
}

/// One step: kind icon, summary, state.
struct StepLine: View {
    let step: ChatItem
    let live: Bool

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: Self.icon(step.tool?.name ?? ""))
                .font(.footnote)
                .foregroundStyle(.secondary)
                .frame(width: 22)
            Text(verbatim: step.text.hasPrefix("$ ") ? String(step.text.dropFirst(2)) : step.text)
                .font(ChatFont.small)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 4)
            switch step.tool?.state {
            case .running where live:
                Loader(size: 12)
            case .failed:
                Image(systemName: "exclamationmark.circle.fill")
                    .font(.footnote)
                    .foregroundStyle(Palette.danger)
            default:
                EmptyView()
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, 12)
        .frame(minHeight: 44)
    }

    static func icon(_ name: String) -> String {
        switch name {
        case "Bash", "exec", "Shell", "BashOutput": "terminal"
        case "Read", "NotebookRead": "doc.text"
        case "Edit", "MultiEdit", "Write", "NotebookEdit": "pencil"
        case "Grep", "Glob", "web_search", "WebSearch": "magnifyingglass"
        case "WebFetch": "globe"
        case "Agent", "Task", "SendMessage": "person.2"
        case "TodoWrite", "TaskCreate", "TaskUpdate": "checklist"
        case "Skill": "sparkles"
        default: name.hasPrefix("mcp__") ? "puzzlepiece" : "wrench"
        }
    }
}
