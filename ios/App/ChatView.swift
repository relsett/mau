import SwiftUI

/// Chat type: prose (the agent's answers, your messages) in SF; commands, paths and `code`
/// monospaced.
enum ChatFont {
    static let text = Font.body
    static let heading = Font.headline
    /// Small words around the messages: notes, "Working…", a subagent's name.
    static let note = Font.footnote
    /// Commands and code.
    static let small = Font.system(.footnote, design: .monospaced)
    static let code = Font.system(.callout, design: .monospaced)
    static let lineSpacing: CGFloat = 3
}

/// The chat: it opens at its end and stays there while news arrives, unless you are reading
/// further up; then a pill says how much came and takes you down.
struct ChatView: View {
    @Environment(AppModel.self) private var model
    let store: SessionStore
    let hasChat: Bool
    /// An agent that keeps a chat, just started: its first message has not come yet.
    var canChat = false
    /// The "working" line at the end of the chat; a session shows it above the composer instead.
    var showsWorking = true
    @State private var open: Set<UInt64> = []
    /// The oldest block drawn; older ones come with "Earlier". Held by id, so news extends
    /// what is drawn instead of pushing its top row out (which would move what you read).
    @State private var from: UInt64?
    @State private var atBottom = true
    /// The chat holds its end: it opens there and stays while rows are measured and news
    /// arrives, until your finger takes it elsewhere.
    @State private var pinned = true
    /// A finger is on the list, it still glides, or it just stopped: nothing may move it then.
    @State private var busy = false
    /// Messages that arrived while you were reading further up.
    @State private var unseen = 0
    /// Counts the jumps to the end: each one takes the list back from a finger that has let go.
    @State private var jumps = 0
    /// Rows laid out at first (all of them are: fewer opens faster); "Earlier" adds more.
    private static let page = 80
    /// How a new message enters: it fades in and rises a little, so you see what came.
    private static let arrival = AnyTransition.asymmetric(
        insertion: .opacity.combined(with: .offset(y: 14)).combined(with: .scale(scale: 0.98, anchor: .bottom)),
        removal: .opacity)
    private static let motion = Animation.smooth(duration: 0.35)
    private static let bottomID = "bottom"

    private var working: Bool { store.status == .working }
    /// A moment after the chat opened: what came with it (the cache, then the Mac's copy)
    /// is put in place, not animated in.
    @State private var settled = false
    /// At the end with nobody touching the list, and not just opened: what arrives may move in.
    private var still: Bool { pinned && !busy && settled }
    /// Spinners only for work the Mac reports now, not for its last word before the link dropped.
    private var live: Bool { working && !model.lost(store.id) }

    var body: some View {
        let blocks = store.blocks
        let empty = blocks.isEmpty && store.outbox.isEmpty && (!working || store.desktopHistory != nil)
        let start = from.flatMap { f in blocks.firstIndex { $0.id >= f } } ?? max(0, blocks.count - Self.page)
        // One scroll view whatever the chat holds: the controls under it are not built anew (the
        // field would lose its focus and its text) when the first message comes or goes.
        ScrollViewReader { proxy in
            ScrollView {
                // Every row laid out, none estimated: a LazyVStack's estimates swung as you
                // scrolled a real chat on iOS 26.6 until its layout never finished (the app hung,
                // the watchdog killed it), and the end it was sent to was never where it landed.
                VStack(alignment: .leading, spacing: 12) {
                    rows(blocks: blocks, start: start, proxy)
                }
                .padding(.horizontal, 14)
                .padding(.top, 14)
                // News moves in only at the end, nobody touching: anywhere else an animated
                // change would also animate the rows measured as you scroll, and the list
                // would wobble under your finger.
                .animation(still ? Self.motion : nil, value: store.items.last)
                .animation(still ? Self.motion : nil, value: store.outbox)
                .animation(still ? Self.motion : nil, value: working)
            }
            .background(Palette.page)
            .modifier(SafeLinks(session: store.id))
            .modifier(StartAtBottom(pinned: pinned && !busy))
            .scrollDismissesKeyboard(.interactively)
            // The bottom fades softly under the composer: a hard edge there drew a seam across
            // the chat above the cards.
            .solidEdges(.top)
            .modifier(TrackBottom(atBottom: $atBottom, pinned: $pinned, busy: $busy, jumps: jumps) { follow(proxy) })
            .onAppear {
                AppModel.trace("chat open blocks=\(blocks.count) start=\(start) outbox=\(store.outbox.count) working=\(working)")
                mark(blocks)
                proxy.scrollTo(Self.bottomID, anchor: .bottom)
            }
            .task {
                try? await Task.sleep(for: .seconds(1))
                settled = true
            }
            .onChange(of: blocks.isEmpty) {
                if !blocks.isEmpty { AppModel.trace("chat blocks visible") }
                mark(blocks)
            }
            .overlay {
                if empty { placeholder }
            }
            .overlay(alignment: .bottomTrailing) {
                // Only the button fades: an animation on the whole list would also animate
                // the rows measured while you scroll.
                ZStack {
                    if !atBottom && !empty { latest(proxy) }
                }
                .animation(.easeOut(duration: 0.2), value: atBottom)
            }
            // While pinned, news is followed by `TrackBottom`; otherwise it is counted.
            .onChange(of: store.items.last) { old, new in
                guard !pinned, let from = old?.idx, let to = new?.idx, to > from else { return }
                unseen += store.items.reversed().prefix { $0.idx > from }
                    .filter { $0.role == .assistant || $0.role == .user || $0.role == .recap }.count
            }
            // You sent something: that is where you want to be.
            .onChange(of: store.outbox.count) { old, new in
                if new > old { jump(proxy) }
            }
            .onChange(of: store.items.count) { old, new in
                AppModel.trace("items \(old)->\(new) last=\(store.items.last.map { String($0.idx) } ?? "-") pinned=\(pinned) busy=\(busy)")
            }
            .onChange(of: atBottom) { _, now in
                AppModel.trace("atBottom \(now)")
                if now { unseen = 0 }
            }
        }
    }

    @ViewBuilder private func rows(blocks: [Block], start: Int, _ proxy: ScrollViewProxy) -> some View {
        if start > 0 || store.hasEarlier {
            Button { earlier(start: start, blocks: blocks, proxy) } label: {
                Text("Earlier")
                    .font(ChatFont.note)
                    .frame(maxWidth: .infinity, minHeight: 44)
            }
            .accessibilityIdentifier("earlier")
        }
        ForEach(blocks[start...]) { block in
            blockRow(block, last: block.id == blocks.last?.id)
        }
        if blocks.isEmpty && !store.outbox.isEmpty && store.desktopHistory?.pending == true {
            placeholder
        }
        ForEach(store.outbox) { o in
            // Its copy from the transcript takes its place without a fade.
            OutgoingBubble(item: o, store: store)
                .transition(.asymmetric(insertion: Self.arrival, removal: .identity))
        }
        if working && showsWorking {
            WorkingRow(stopping: store.stopping, stale: model.lost(store.id))
                .padding(.top, 2)
                .transition(.opacity)
        }
        // The end, margin included: going to it and scrolling as far as the list goes
        // are the same place (else the end rested 14 pt higher or lower depending on
        // how it was reached).
        Color.clear
            .frame(height: 15)
            .id(Self.bottomID)
    }

    /// Nothing to show yet: loading, an empty chat, or a session without one.
    @ViewBuilder private var placeholder: some View {
        Group {
            if case .loading(let watch) = store.desktopHistory {
                Loader(size: 26)
                    .accessibilityIdentifier("history-loading")
                    .task(id: watch) {
                        do { try await Task.sleep(for: .seconds(8)) } catch { return }
                        store.historyTimedOut(watch)
                    }
            } else if store.desktopHistory == .failed {
                VStack(spacing: 12) {
                    Text("Couldn't load messages.")
                        .foregroundStyle(.secondary)
                    Button("Retry") { model.retryHistory(store) }
                        .buttonStyle(.bordered)
                        .accessibilityIdentifier("history-retry")
                }
            } else if store.desktopHistory == nil && hasChat && !store.fresh && !store.gone {
                Loader(size: 26)
            } else if store.desktopHistory != nil || hasChat || canChat {
                ContentUnavailableView("No messages", systemImage: "bubble.left.and.bubble.right")
            } else {
                ContentUnavailableView("No chat", systemImage: "bubble.left.and.bubble.right")
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .allowsHitTesting(store.desktopHistory == .failed)
    }

    /// The first row to draw, once there are any: held by id from then on.
    private func mark(_ blocks: [Block]) {
        guard !blocks.isEmpty, from == nil else { return }
        from = blocks.suffix(Self.page).first?.id
    }

    private func blockRow(_ block: Block, last: Bool) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            if let header = block.header { DayRow(text: header) }
            row(block, last: last)
        }
        .id(block.id)
        // Your message as the transcript has it replaces the one sent from here in place.
        .transition(store.tookOver.contains(block.id) ? .identity : Self.arrival)
    }

    /// Down to the end, saying how many messages came while you read.
    private func latest(_ proxy: ScrollViewProxy) -> some View {
        Button {
            AppModel.trace("tap to-bottom")
            jump(proxy)
        } label: {
            // Says that something came while you read, not only where the end is.
            HStack(spacing: 6) {
                Image(systemName: "arrow.down")
                    .font(.body.weight(.semibold))
                if unseen > 0 {
                    Text("\(unseen) new")
                        .font(.footnote.weight(.semibold))
                        .contentTransition(.numericText())
                }
            }
            .foregroundStyle(unseen > 0 ? Color.white : Color.primary)
            .padding(.horizontal, unseen > 0 ? 14 : 0)
            .frame(minWidth: 44, minHeight: 44)
            .contentShape(Capsule())
            // Not interactive glass: on iOS 26.6 its own touch handling took the tap and the
            // button's action never ran (nine taps of ten on the phone).
            .glass(in: Capsule(), tint: unseen > 0 ? Palette.fill : nil)
            .animation(.snappy, value: unseen)
        }
        .buttonStyle(.plain)
        .padding(14)
        .accessibilityLabel("Latest")
        .accessibilityValue(Text(verbatim: "\(unseen)"))
        .accessibilityIdentifier("to-bottom")
        .transition(.opacity)
    }

    /// To the end, without an animation: a scroll in flight would swallow a tap meant for a
    /// row (the first touch only stops the scroll). You asked for it: the list is no longer
    /// the finger's, even if it still glides or has just stopped (else the end, moved by rows
    /// measured on the way, was taken for you reading further up, and the jump undone).
    private func jump(_ proxy: ScrollViewProxy) {
        jumps += 1
        busy = false
        follow(proxy)
    }

    /// Back to the end and held there.
    private func follow(_ proxy: ScrollViewProxy) {
        AppModel.trace("follow")
        pinned = true
        proxy.scrollTo(Self.bottomID, anchor: .bottom)
    }

    /// More of what is here, or (all of it shown) older messages from the Mac. The message at
    /// the top stays where it is.
    private func earlier(start: Int, blocks: [Block], _ proxy: ScrollViewProxy) {
        let anchor = blocks.indices.contains(start) ? blocks[start].id : nil
        if start > 0 {
            from = blocks[max(0, start - Self.page)].id
        } else {
            model.loadEarlier(store)
            from = 0
        }
        if let anchor { DispatchQueue.main.async { proxy.scrollTo(anchor, anchor: .top) } }
    }

    /// The agent runs "! command" in its shell (Claude Code); the others would take it as words.
    private var runs: Bool {
        guard let agent = model.info(store.id)?.agent else { return false }
        return Catalog.shared.agent(agent, on: HostID.split(store.id).host)?.shell == true
    }

    /// The run buttons of message `idx`: a command sent from it is remembered as sent.
    private func commands(_ idx: UInt64) -> RunCommands {
        RunCommands(done: { store.ran.contains("\(idx) \($0)") },
                    send: { store.ran.insert("\(idx) \($0)"); model.send($0, to: store, input: .run) })
    }

    @ViewBuilder private func row(_ block: Block, last: Bool) -> some View {
        switch block.kind {
        case .user(let item, let text):
            VStack(alignment: .trailing, spacing: 4) {
                UserBubble(text: text)
                Stamp(ms: item.atMs).padding(.trailing, 4)
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
            .padding(.top, 10)
        case .assistant(let item, let pictures):
            VStack(alignment: .leading, spacing: 4) {
                AssistantText(text: item.text, run: runs ? commands(item.idx) : nil)
                    .padding(14)
                    .background(Palette.surface, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
                    .messageMenu(markdown: item.text)
                if !pictures.isEmpty {
                    RemoteThumbs(paths: pictures).padding(.top, 4)
                }
                let files = AgentFiles.cards(in: item.text)
                if !files.isEmpty {
                    FileCards(session: store.id, paths: files)
                }
                Stamp(ms: item.atMs).padding(.leading, 4)
            }
        case .note(let item):
            NoteRow(text: item.text)
        case .recap(let item):
            RecapCard(text: item.text)
        case .agent(let item):
            SubagentRow(item: item, session: store.id, live: live)
        case .steps(let steps):
            StepsCard(steps: steps, live: live && last, open: $open) { idx in model.loadFull(idx, in: store) }
                .equatable()
        }
    }
}
