import PhotosUI
import SwiftUI

struct SessionView: View {
    let id: String
    @Environment(AppModel.self) private var model
    @State private var link: LinkState = .fine
    /// The screen's height for its content: a long question scrolls past half of it.
    @State private var height: CGFloat = 700
    @State private var width: CGFloat = 390

    var body: some View {
        let store = model.store(id)
        let info = model.info(id)
        // The chat runs under the controls: they float on glass at the bottom edge.
        ChatView(store: store, hasChat: info?.hasChat ?? false,
                 canChat: info.flatMap { Catalog.shared.agent($0.agent, on: HostID.split(id).host)?.chat } ?? false, showsWorking: false)
            .frame(maxHeight: .infinity)
            .bottomControls {
                BottomBar(store: store, agent: info?.agent ?? "", status: store.status ?? info?.status ?? .unknown,
                          questionCap: height * 0.5)
            }
            .onGeometryChange(for: CGSize.self) { $0.size } action: { height = $0.height; width = $0.width }
            .background(Palette.page)
            .modifier(LinkWatch(store: store, shown: $link))
            .navigationTitle(Text(verbatim: info.map { Format.title($0.title) } ?? ""))
            .navigationBarTitleDisplayMode(.inline)
            .backSwipeFromEdgeOnly()
            .toolbar {
                ToolbarItem(placement: .principal) {
                    SessionHeader(title: info.map { Format.title($0.title) } ?? "", store: store, agent: info?.agent ?? "", link: link,
                                  maxWidth: max(120, width - 150))
                }
            }
    }
}

// MARK: - Bottom bar: what changed, the plan, what runs, the question, the composer

private struct BottomBar: View {
    let store: SessionStore
    let agent: String
    let status: Status
    /// The tallest a question may be before it scrolls.
    let questionCap: CGFloat

    var body: some View {
        GlassGroup(spacing: 8) {
            VStack(spacing: 8) {
                if status != .working, !store.changes.isEmpty {
                    ChangesCard(store: store, files: store.changes)
                        .transition(Self.card)
                }
                // While the agent works, its plan is part of the working line: one card, not two.
                if !Self.planInWorkingLine(store, status), PlanCard.shows(store.meta?.plan), let plan = store.meta?.plan {
                    PlanCard(plan: plan)
                        .transition(Self.card)
                }
                if StatusCard.shows(store, status) {
                    StatusCard(store: store, status: status, plan: PlanCard.shows(store.meta?.plan) ? store.meta?.plan : nil)
                        .transition(Self.card)
                }
                let hasForm = status == .blocked && store.form?.questions.isEmpty == false
                if hasForm, let form = store.form {
                    // Keep FormCard mounted during checkQuestion so a half-written answer survives,
                    // but collapse its height so no transparent dead zone sits over the chat.
                    FormCard(store: store, form: form, cap: questionCap)
                        .disabled(store.checkQuestion)
                        .accessibilityHidden(store.checkQuestion)
                        .opacity(store.checkQuestion ? 0 : 1)
                        .frame(height: store.checkQuestion ? 0 : nil)
                        .clipped()
                        .allowsHitTesting(!store.checkQuestion)
                        .transition(Self.card)
                }
                if store.checkQuestion {
                    Loader(size: 18)
                        .padding(.horizontal, 16)
                        .padding(.vertical, 10)
                        .glass(in: Capsule())
                        .transition(Self.card)
                } else if !hasForm && status == .blocked && !store.choices.isEmpty {
                    QuestionCard(store: store, cap: questionCap)
                        .transition(Self.card)
                } else if !hasForm && status == .blocked && agent == "agy" && !store.gone {
                    Text("Check on your computer.")
                        .font(.callout)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .glass(in: Capsule())
                        .accessibilityIdentifier("check-computer")
                        .transition(Self.card)
                } else if !hasForm && store.questionClosed {
                    Text("No answer needed.")
                        .font(.callout)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .glass(in: Capsule())
                        .accessibilityIdentifier("question-closed")
                        .transition(Self.card)
                        .task {
                            try? await Task.sleep(for: .seconds(4))
                            store.questionClosed = false
                        }
                }
                Composer(store: store, agent: agent)
                    .disabled(store.gone || store.checkQuestion || (agent == "agy" && status == .blocked))
            }
        }
        .padding(.horizontal, 12)
        .padding(.top, 8)
        .padding(.bottom, 8)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("bottom-bar")
        // Cards come up from the composer and go back into it, never pop.
        .animation(.snappy(duration: 0.3), value: Shape(
            status: StatusCard.shows(store, status),
            plan: !Self.planInWorkingLine(store, status) && PlanCard.shows(store.meta?.plan),
            question: status == .blocked && (store.form?.questions.isEmpty == false || !store.choices.isEmpty),
            changes: status != .working && !store.changes.isEmpty,
            checkQuestion: store.checkQuestion,
            checkComputer: status == .blocked && store.form?.questions.isEmpty != false && agent == "agy" && !store.gone,
            questionClosed: store.questionClosed))
    }

    private static let card = AnyTransition.move(edge: .bottom).combined(with: .opacity)

    /// The agent works on, its plan in the working line: no plan card besides. A session that
    /// ended mid-turn keeps the card.
    private static func planInWorkingLine(_ store: SessionStore, _ status: Status) -> Bool {
        status == .working && !store.gone
    }

    private struct Shape: Equatable {
        var status: Bool
        var plan: Bool
        var question: Bool
        var changes: Bool
        var checkQuestion: Bool
        var checkComputer: Bool
        var questionClosed: Bool
    }
}

/// The agent waits for an answer: its question, what exactly it wants to do, the options.
private struct QuestionCard: View {
    let store: SessionStore
    @State private var showAll = false

    /// The tool call the question is about: the newest one still running.
    private var pending: ChatItem? {
        store.items.suffix(20).last { $0.tool?.state == .running }
    }

    /// A long question (or a large text size) scrolls inside the card past this height (half
    /// the screen's) instead of squeezing the options into each other.
    let cap: CGFloat

    @State private var height: CGFloat = 0

    var body: some View {
        Group {
            // A scroll view only for a question taller than half the screen: in one, the
            // options took no taps on iOS 26.6 (and, before it was measured, it took all the
            // height offered and pushed the composer off the screen).
            if height > cap {
                ScrollView { measured }
                    .scrollBounceBehavior(.basedOnSize)
                    .frame(height: cap)
            } else {
                measured
            }
        }
        .glassCard()
    }

    private var measured: some View {
        content.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let q = store.question {
                HStack(spacing: 10) {
                    CatImage(cat: .waiting, size: 40)
                    Text(verbatim: q)
                        .font(.callout.weight(.semibold))
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("question")
                }
            }
            if let p = pending {
                // The change itself, whole up to ten lines: − and + in their colours.
                let lines = Self.compact(p.detail ?? p.text).split(separator: "\n", omittingEmptySubsequences: false)
                // All of it is drawn at once here: a few thousand lines at most.
                let limit = min(lines.count, showAll ? 2_000 : 10)
                VStack(alignment: .leading, spacing: 6) {
                    PendingLines(lines: Array(lines.prefix(limit)))
                    if showAll && lines.count > limit {
                        Text("\(lines.count - limit) more lines")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 12)
                    } else if lines.count > limit {
                        Button { withAnimation(.snappy) { showAll = true } } label: {
                            Text("\(lines.count - limit) more lines")
                                .font(.footnote.weight(.semibold))
                                .frame(minHeight: 32)
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(Palette.accent)
                        .padding(.horizontal, 12)
                        .accessibilityIdentifier("more-lines")
                    }
                }
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Palette.quiet, in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                .clipShape(RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                .accessibilityIdentifier("pending-change")
            }
            ChoicesView(store: store)
        }
        .padding(12)
    }

    /// Diff and command lines without their indentation, so the gist fits.
    static func compact(_ s: String) -> String {
        s.split(separator: "\n", omittingEmptySubsequences: false).map { line -> String in
            var l = Substring(line)
            var sign = ""
            if let f = l.first, f == "+" || f == "-", l.dropFirst().first == " " {
                sign = "\(f) "
                l = l.dropFirst(2)
            }
            return sign + l.trimmingCharacters(in: .whitespaces)
        }.joined(separator: "\n")
    }
}

/// The change a question is about, a line of code to a line: a wrapped line reads as two. Wider
/// ones scroll sideways; in a diff, removed and added lines sit on red and green.
private struct PendingLines: View {
    let lines: [Substring]
    /// The card's width: a short line's shade still reaches its edge.
    @State private var width: CGFloat = 0

    var body: some View {
        let diff = DiffLines.isDiff(lines.joined(separator: "\n"))
        ScrollView(.horizontal, showsIndicators: false) {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                    Text(verbatim: String(line))
                        .font(.footnote.monospaced())
                        .foregroundStyle(DiffLines.color(line, diff: diff))
                        .fixedSize()
                        .padding(.horizontal, 12)
                        .padding(.vertical, 2)
                        .frame(minWidth: width, alignment: .leading)
                        .background(Self.shade(line, diff: diff))
                }
            }
        }
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    }

    static func shade(_ line: Substring, diff: Bool) -> Color {
        guard diff else { return .clear }
        return line.hasPrefix("+") ? Palette.added.opacity(0.14) : line.hasPrefix("-") ? Palette.danger.opacity(0.12) : .clear
    }
}

private struct ChoicesView: View {
    @Environment(AppModel.self) private var model
    let store: SessionStore

    var body: some View {
        VStack(spacing: 6) {
            ForEach(store.choices, id: \.key) { choice in
                Button {
                    AppModel.trace("choice \(choice.key)")
                    Haptic.tap(.medium)
                    model.answer(choice, in: store)
                    // "No, and tell Claude what to do differently": it waits for your words.
                    if Self.asksForWords(choice.label) { store.wantsText = true }
                } label: {
                    HStack(spacing: 10) {
                        Text(verbatim: Self.plain(choice.label))
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 0)
                        if store.pendingChoice == choice.key { Loader(size: 16, color: choice.selected ? .white : .secondary) }
                    }
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(ChoiceStyle(prominent: choice.selected, refusal: Self.refuses(choice.label)))
                .disabled(store.pendingChoice != nil)
                .accessibilityIdentifier("choice-\(choice.key)")
                .accessibilityLabel(Text(verbatim: Self.plain(choice.label)))
            }
        }
    }

    /// "No", "No, and tell Claude what to do differently": said in red, not a filled button.
    static func refuses(_ label: String) -> Bool {
        label.lowercased().firstMatch(of: /^no\b/) != nil
    }

    static func asksForWords(_ label: String) -> Bool {
        let l = label.lowercased()
        return l.contains("tell ") && (l.contains("differently") || l.contains("what to do"))
    }

    /// The terminal's key hints ("(esc)", "(shift+tab)") mean nothing on the phone.
    static func plain(_ label: String) -> String {
        label.replacing(/\s*\((esc|tab|shift\+tab|ctrl\+\w)\)\s*$/.ignoresCase(), with: "")
    }
}

private struct ChoiceStyle: ButtonStyle {
    let prominent: Bool
    /// A "no": red words without a fill, set apart from the yeses.
    var refusal = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.callout.weight(prominent ? .semibold : .medium))
            .padding(.horizontal, 14)
            .padding(.vertical, 4)
            .foregroundStyle(prominent ? Color.white : refusal ? Palette.danger : Color.primary)
            .background(prominent ? Palette.fill : refusal ? Color.clear : Palette.quiet,
                        in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
            .opacity(configuration.isPressed ? 0.7 : 1)
    }
}

// MARK: - Composer

/// One field and one round button. The button says what it does now: the microphone while the
/// field is empty, Send once there is something to send, Done while you speak. Stop is never
/// here: it lives on the "Working" card, so a second tap on Send stops nothing.
private struct Composer: View {
    @Environment(AppModel.self) private var model
    let store: SessionStore
    let agent: String
    @State private var text: String
    /// Photos to send with the next message (file names in `Uploads.dir`).
    @State private var images: [String] = []
    @State private var picked: [PhotosPickerItem] = []
    @State private var pickingPhotos = false
    @State private var pickingFiles = false
    /// Files the Mac would not take, said before anything is sent.
    @State private var refused: String?
    @FocusState private var focused: Bool
    /// A tap that lands right after Send (a double tap) does not start dictation.
    @State private var sentAt = Date.distantPast
    /// Some of the text was dictated (what `message_sent` reports as its input).
    @State private var voiced = false
    /// This composer as `Dictation` knows it, to take the text of its session's dictations.
    @State private var listener = UUID()

    init(store: SessionStore, agent: String) {
        self.store = store
        self.agent = agent
        _text = State(initialValue: store.draft)
    }

    /// The word being completed: the whole text while it is a "/command", or the last word
    /// while it starts with "@".
    private var word: String? {
        if text.hasPrefix("/"), !text.contains(where: \.isWhitespace) { return text }
        guard let last = text.split(whereSeparator: \.isWhitespace).last, last.hasPrefix("@"),
              !(text.last?.isWhitespace ?? true) else { return nil }
        return String(last)
    }

    @State private var suggestions: [Completion] = []

    /// Puts the picked suggestion in place of the word, ready for more.
    private func accept(_ c: Completion) {
        guard let w = word else { return }
        if let r = text.range(of: w, options: .backwards) { text.replaceSubrange(r, with: c.insert + " ") }
        suggestions = []
    }

    private var canSend: Bool { !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !images.isEmpty }

    var body: some View {
        VStack(spacing: 8) {
            Color.clear.frame(height: 0)
                .task(id: word) {
                    guard let w = word else {
                        withAnimation(.snappy) { suggestions = [] }
                        return
                    }
                    try? await Task.sleep(for: .milliseconds(120))
                    if Task.isCancelled { return }
                    let found = await model.complete(w, in: store, agent: agent)
                    if Task.isCancelled { return }
                    withAnimation(.snappy) { suggestions = found }
                }
            if !suggestions.isEmpty {
                Suggestions(items: suggestions, pick: accept)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            if !images.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(images, id: \.self) { name in
                            Group {
                                if Uploads.isImage(name) {
                                    LocalImage(url: Uploads.url(name), points: 64)
                                } else {
                                    FileTile(name: name)
                                }
                            }
                            .frame(width: Uploads.isImage(name) ? 64 : 120, height: 64)
                            .clipShape(RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                            .overlay(alignment: .topTrailing) {
                                Button { images.removeAll { $0 == name } } label: {
                                    Image(systemName: "xmark.circle.fill")
                                        .symbolRenderingMode(.palette)
                                        .foregroundStyle(.white, .black.opacity(0.55))
                                        .font(.title3)
                                        .frame(width: 44, height: 44, alignment: .topTrailing)
                                        .padding(2)
                                }
                                .accessibilityLabel("Remove")
                            }
                            .accessibilityIdentifier("attached")
                        }
                    }
                }
            }
            // A dictation cut short (the app closed mid-way): its recording is still here.
            if dictation.leftover != nil && phase == .idle {
                HStack(spacing: 10) {
                    Image(systemName: "waveform")
                        .foregroundStyle(.secondary)
                    Text("Not transcribed")
                        .font(.footnote)
                        .lineLimit(2)
                    Spacer(minLength: 4)
                    Button("Transcribe") { dictation.recover(for: store.id) }
                        .font(.footnote.weight(.semibold))
                        .frame(minHeight: 44)
                        .accessibilityIdentifier("recover-take")
                    Button { dictation.discardLeftover() } label: {
                        Image(systemName: "xmark").font(.footnote.weight(.semibold)).frame(width: 44, height: 44)
                    }
                    .foregroundStyle(.secondary)
                    .accessibilityLabel("Remove")
                }
                .padding(.leading, 16)
                .padding(.trailing, 4)
                .glass(in: Capsule())
                .transition(.move(edge: .bottom).combined(with: .opacity))
            }
            HStack(alignment: .bottom, spacing: 8) {
                switch phase {
                case .idle:
                    Menu {
                        Button { pickingPhotos = true } label: { Label("Photo", systemImage: "photo") }
                        Button { pickingFiles = true } label: { Label("File", systemImage: "doc") }
                    } label: {
                        RoundIcon(symbol: "plus", style: .plain)
                    }
                    .accessibilityLabel("Attach")
                    .accessibilityIdentifier("attach")
                    field
                case .recording:
                    Button { dictation.cancel(for: store.id) } label: { RoundIcon(symbol: "xmark", style: .plain) }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Cancel")
                        .accessibilityIdentifier("dictation-cancel")
                    RecordingBar(dictation: dictation)
                case .transcribing:
                    Button { dictation.cancel(for: store.id) } label: { RoundIcon(symbol: "xmark", style: .plain) }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Cancel")
                        .accessibilityIdentifier("transcribe-cancel")
                    let whisper = LocalWhisper.shared
                    if VoiceSettings.shared.engine == .local, whisper.loading, whisper.compiling {
                        SpeechModelProgress(compact: true)
                    } else if let ready = dictation.preparing(for: store.id) {
                        // The computer's first take: it downloads its speech model.
                        capsule {
                            Loader(size: 16)
                            Text("Getting the speech model ready on your computer… \(Int(ready * 100))%")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .lineLimit(2)
                                .accessibilityIdentifier("computer-preparing")
                        }
                    } else {
                        capsule {
                            Loader(size: 16)
                            Text(whisper.loading && VoiceSettings.shared.engine == .local ? LocalizedStringKey("Loading model…") : LocalizedStringKey("Transcribing…"))
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                    }
                case .failed(let message):
                    Button { dictation.cancel(for: store.id) } label: { RoundIcon(symbol: "xmark", style: .plain) }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Cancel")
                    capsule {
                        Text(verbatim: message).font(.footnote).foregroundStyle(Palette.danger).lineLimit(2)
                        Spacer(minLength: 0)
                        Button("Retry") { dictation.retry(for: store.id) }
                            .font(.subheadline.weight(.semibold))
                            .frame(minHeight: 44)
                    }
                }
                mainButton
            }
        }
        .onChange(of: text) { _, new in store.draft = new }
        .onChange(of: focused) { _, now in
            // About to type or speak: have the local speech model ready (it loads in seconds).
            if now { LocalWhisper.shared.preload() }
        }
        // Its dictations come here while it is on screen. Leaving it ends a recording started
        // here (the mic stops, nothing is sent); a take already transcribing goes on and its text
        // is sent to this session from wherever you are by then (`AppModel.dictated`).
        .onAppear {
            // A take that ended between this composer's making and now went to the draft (and
            // may have been sent from it): the field shows the draft as it is now.
            if text != store.draft { text = store.draft }
            dictation.listen(store.id, id: listener) { insert($0) }
        }
        .onDisappear {
            dictation.cancelRecording(for: store.id)
            dictation.stopListening(store.id, id: listener)
        }
        .photosPicker(isPresented: $pickingPhotos, selection: $picked, maxSelectionCount: 4, matching: .images)
        .fileImporter(isPresented: $pickingFiles, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            guard case .success(let urls) = result else { return }
            var problems: [String] = []
            for url in urls.prefix(4) {
                do { images.append(try Uploads.saveFile(url)) } catch { problems.append(error.localizedDescription) }
            }
            if !problems.isEmpty { refused = problems.joined(separator: "\n") }
        }
        .alert("Not attached", isPresented: Binding(get: { refused != nil }, set: { if !$0 { refused = nil } })) {
            Button("OK", role: .cancel) { refused = nil }
        } message: {
            Text(verbatim: refused ?? "")
        }
        .onChange(of: picked) { _, items in
            guard !items.isEmpty else { return }
            picked = []
            Task {
                for item in items {
                    if let data = try? await item.loadTransferable(type: Data.self), let name = await Uploads.save(data) {
                        images.append(name)
                    }
                }
            }
        }
        .onAppear(perform: debugAttach)
        .onChange(of: store.injected) { _, new in
            guard let new else { return }
            text = text.isEmpty ? new : text + "\n" + new
            store.injected = nil
        }
        .onChange(of: store.wantsText) { _, now in
            guard now else { return }
            focused = true
            store.wantsText = false
        }
    }

    private var dictation: Dictation { Dictation.shared }
    /// The dictation as this session sees it: one started in another session is not here.
    private var phase: Dictation.Phase { dictation.phase(for: store.id) }

    @ViewBuilder private var mainButton: some View {
        switch phase {
        case .recording, .transcribing:
            Button { dictation.finish(for: store.id) } label: {
                RoundIcon(symbol: "checkmark", style: phase == .recording ? .prominent : .off)
            }
            .buttonStyle(.plain)
            .disabled(phase != .recording)
            .accessibilityLabel("Done")
            .accessibilityIdentifier("dictation-done")
        case .idle, .failed:
            if canSend {
                Button(action: send) { RoundIcon(symbol: "arrow.up", style: .prominent) }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Send")
                    .accessibilityIdentifier("send")
            } else {
                Button(action: dictate) { RoundIcon(symbol: "mic.fill", style: .prominent) }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Dictate")
                    .accessibilityIdentifier("mic")
            }
        }
    }

    private var field: some View {
        TextField("Message", text: $text, axis: .vertical)
            .focused($focused)
            .accessibilityIdentifier("composer")
            .lineLimit(1...6)
            .padding(.horizontal, 16)
            .padding(.vertical, 11)
            .frame(minHeight: 44)
            .glass(in: RoundedRectangle(cornerRadius: 22, style: .continuous))
    }

    private func capsule<C: View>(@ViewBuilder _ content: () -> C) -> some View {
        HStack(spacing: 10) { content() }
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .glass(in: Capsule())
    }

    private func dictate() {
        guard Date().timeIntervalSince(sentAt) > 0.8 else { return }
        guard VoiceSettings.shared.isReady else {
            model.showVoiceSettings = true
            return
        }
        Task { await dictation.start(for: store.id) }
    }

    private func insert(_ spoken: String) {
        guard !spoken.isEmpty else { return }
        voiced = true
        text = Dictation.append(spoken, to: text)
        // Said is meant: off to the agent, with whatever was typed before it.
        if VoiceSettings.shared.sendAtOnce { send() }
    }

    private func send() {
        var t = text
        while t.last?.isNewline == true { t.removeLast() }
        guard !t.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !images.isEmpty else { return }
        // The draft goes with it at once: a composer built anew in the same moment would bring it back.
        store.draft = ""
        Haptic.tap()
        model.send(t, images: images, to: store, input: voiced ? .voice : .typed)
        voiced = false
        text = ""
        images = []
        sentAt = Date()
    }

    /// UI tests: MAU_TEST_PHOTO=1 attaches a generated picture (the photo picker runs out of
    /// process and cannot be driven reliably).
    private func debugAttach() {
        #if DEBUG
        guard ProcessInfo.processInfo.environment["MAU_TEST_PHOTO"] == "1", images.isEmpty else { return }
        let img = UIGraphicsImageRenderer(size: CGSize(width: 300, height: 200)).image { ctx in
            UIColor.systemTeal.setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: 300, height: 200))
        }
        if let data = img.pngData(), let name = Uploads.save(data) { images = [name] }
        #endif
    }
}

/// A 44-point round glass button's face.
private struct RoundIcon: View {
    enum Style { case plain, prominent, off }
    let symbol: String
    let style: Style

    var body: some View {
        Image(systemName: symbol)
            .font(.title3.weight(.semibold))
            .foregroundStyle(style == .plain ? Palette.accent : .white)
            .frame(width: 44, height: 44)
            .glass(in: Circle(), tint: style == .prominent ? Palette.fill : style == .off ? Color(.systemGray3) : nil,
                   interactive: style != .off)
            .contentShape(Circle())
    }
}

/// Commands and files to complete the word with: up to five rows show, more scroll.
private struct Suggestions: View {
    let items: [Completion]
    let pick: (Completion) -> Void
    @ScaledMetric private var row: CGFloat = 48

    var body: some View {
        ScrollView {
            VStack(spacing: 0) {
                ForEach(Array(items.enumerated()), id: \.offset) { i, c in
                    Button { pick(c) } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: c.title)
                                .font(c.insert.hasPrefix("/") ? .callout.monospaced().weight(.medium) : .callout.weight(.medium))
                                .foregroundStyle(.primary)
                                .lineLimit(1)
                            if !c.detail.isEmpty {
                                Text(verbatim: c.detail)
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                        }
                        .padding(.horizontal, 16)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("suggestion-\(c.insert)")
                    if i < items.count - 1 { Divider().padding(.leading, 16) }
                }
            }
            .padding(.vertical, 4)
        }
        .scrollBounceBehavior(.basedOnSize)
        // A fixed height: a ScrollView in a stack otherwise shrinks to a single row.
        .frame(height: min(CGFloat(items.count), 5) * row + 8)
        .glassCard()
    }
}

/// Recording: the voice level and the time.
struct RecordingBar: View {
    let dictation: Dictation

    var body: some View {
        HStack(spacing: 12) {
            // Drawn every frame from the latest samples, sliding left between them: no view
            // per bar to diff and no animation restarted 20 times a second.
            TimelineView(.animation) { ctx in
                Canvas { g, size in
                    let levels = dictation.levels
                    let step: CGFloat = 6, bar: CGFloat = 3
                    let slide = min(1, CGFloat(ctx.date.timeIntervalSince(dictation.sampledAt) / Dictation.sampleEvery))
                    let width = CGFloat(levels.count) * step
                    let left = (size.width - width) / 2
                    for (i, l) in levels.enumerated() {
                        let x = left + CGFloat(i) * step + (1 - slide) * step
                        let h = max(3, CGFloat(l) * 26)
                        let rect = CGRect(x: x, y: (size.height - h) / 2, width: bar, height: h)
                        g.fill(Path(roundedRect: rect, cornerRadius: bar / 2), with: .color(Palette.accent))
                    }
                }
            }
            .frame(maxWidth: .infinity)
            .frame(height: 28)
            TimelineView(.periodic(from: .now, by: 1)) { ctx in
                Text(Duration.seconds(ctx.date.timeIntervalSince(dictation.started)).formatted(.time(pattern: .minuteSecond)))
                    .font(.subheadline.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 16)
        .frame(minHeight: 44)
        .glass(in: Capsule())
        .accessibilityIdentifier("recording")
    }
}
