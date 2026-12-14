import SwiftUI

struct NewSessionView: View {
    /// Where to start: a group's "New session here" fills it in.
    struct Preset: Identifiable {
        let id = UUID()
        var folder: String?
        /// The Herdr space to open it in.
        var space: String?
        /// The holder to open it in (`SessionInfo.backend`): the list's tab or the group's.
        var holder: String?
        /// The group's name, shown under the title.
        var name: String?
        /// The computer it is on (`HostID`; nil: the primary).
        var host: String?
    }

    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    var preset = Preset()
    let onStart: (String) -> Void

    /// The agent last started; the computer's first when it has not that one.
    @AppStorage("newSessionAgent") private var savedAgent = ""
    @State private var folders: [String]?
    @State private var spaces: [Space] = []
    /// The holders a session can start in now; nil from a computer before them, which picks.
    @State private var starts: [String]?
    /// The holder last started in.
    @AppStorage("newSessionHolder") private var savedHolder = ""
    /// Picked on Where; nil: the preset's, else the one last started in.
    @State private var picked: Place?
    /// The model each agent starts with ("" = its own default), remembered.
    @AppStorage("newSessionModels") private var savedModels = "{}"
    /// The folder browser's way down.
    @State private var browsing: [String] = []
    /// Why the folders did not load.
    @State private var loadFailed: String?
    @State private var folder: String?
    @State private var prompt = ""
    @State private var starting = false
    /// Why the last Start did not start a session.
    @State private var startFailed: String?
    @State private var past: [PastSession] = []
    @State private var resuming: String?
    /// A past conversation that did not come back: its row says why, and a tap tries it again.
    @State private var resumeFailed: (id: String, message: String)?
    /// The computer it starts on: "" for the primary, else another's 16 hex digits.
    @State private var host = ""
    @State private var hostChosen = false

    var body: some View {
        NavigationStack(path: $browsing) {
            List {
                if !model.extras.isEmpty {
                    Section {
                        Picker("Computer", selection: $host) {
                            if model.ticket != nil { Text(verbatim: model.primaryName).tag("") }
                            ForEach(model.extras) { h in Text(verbatim: h.name).tag(h.host) }
                        }
                        .accessibilityIdentifier("host")
                    }
                }
                Section {
                    Picker(selection: Binding(get: { agent }, set: { savedAgent = $0 })) {
                        ForEach(pickable, id: \.id) { a in Text(verbatim: Catalog.shared.word(a.name)).tag(a.id) }
                    } label: { EmptyView() }
                    .pickerStyle(.segmented)
                    .controlSize(.large)
                    .listRowInsets(EdgeInsets())
                    .listRowBackground(Color.clear)
                }
                Section("Folder") { folderRows }
                if !modelsHere.isEmpty {
                    Section {
                        NavigationLink {
                            ModelList(models: modelsHere, selection: modelBinding)
                        } label: {
                            LabeledContent("Model", value: modelsHere.first { $0.id == modelBinding.wrappedValue }?.name ?? String(localized: "Default"))
                        }
                        .accessibilityIdentifier("model")
                    }
                }
                if let place, places.count > 1 || !spaces(of: place.holder).isEmpty {
                    Section {
                        NavigationLink {
                            PlaceList(places: places, spaces: spaces, picked: Place(holder: place.holder, space: space(for: place)), name: placeName) { picked = $0 }
                        } label: {
                            LabeledContent("Where", value: placeLabel(place))
                        }
                        .accessibilityIdentifier("space")
                    }
                }
                Section {
                    TextField("First message", text: $prompt, axis: .vertical)
                        .lineLimit(2...6)
                        .accessibilityIdentifier("prompt")
                }
                if !continuable.isEmpty {
                    Section("Continue") {
                        ForEach(continuable, id: \.id) { p in
                            Button { resume(p) } label: {
                                HStack(spacing: 10) {
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(verbatim: p.title)
                                            .font(.body.weight(.medium))
                                            .foregroundStyle(.primary)
                                            .lineLimit(2)
                                        Text(verbatim: "\(Format.folder(p.cwd)) · \(Format.agent(p.agent))")
                                            .font(.footnote)
                                            .foregroundStyle(.secondary)
                                        if let failed = resumeFailed, failed.id == p.id {
                                            Text(verbatim: failed.message)
                                                .font(.footnote)
                                                .foregroundStyle(Palette.danger)
                                                .fixedSize(horizontal: false, vertical: true)
                                        }
                                    }
                                    Spacer(minLength: 6)
                                    if resuming == p.id {
                                        Loader(size: 16)
                                    } else if resumeFailed?.id == p.id {
                                        Label("Retry", systemImage: "arrow.clockwise")
                                            .font(.footnote.weight(.semibold))
                                            .foregroundStyle(Palette.danger)
                                            .accessibilityIdentifier("resume-failed")
                                    } else {
                                        TimelineView(.periodic(from: .now, by: 60)) { ctx in
                                            Text(verbatim: Format.age(p.lastMs, now: ctx.date))
                                                .font(.footnote.monospacedDigit())
                                                .foregroundStyle(.secondary)
                                        }
                                    }
                                }
                                .frame(minHeight: 44)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            // One at a time: two taps made two sessions.
                            .disabled(resuming != nil || starting)
                            .accessibilityIdentifier("past-session")
                        }
                    }
                }
            }
            .navigationTitle("New session")
            .navigationBarTitleDisplayMode(.inline)
            #if DEBUG
            // Screenshots (scripts/readme-shots): the first message filled in, no keyboard over the sheet.
            .onAppear {
                if prompt.isEmpty, let p = ProcessInfo.processInfo.environment["MAU_DEMO_PROMPT"] { prompt = p }
            }
            #endif
            .modifier(Subtitle(text: preset.name))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
            .bottomControls { startButton }
            .navigationDestination(for: String.self) { path in
                FolderBrowser(path: path) { picked in
                    if folders?.contains(picked) == false { folders?.insert(picked, at: 0) }
                    folder = picked
                    browsing = []
                }
            }
            // Everything here is the chosen computer's: another computer starts over. Runs
            // again on coming back from a pushed list too: what was chosen there stays.
            .task(id: host) {
                if !hostChosen {
                    hostChosen = true
                    host = preset.host ?? (model.ticket == nil ? model.extras.first?.host ?? "" : "")
                }
                let now = host.isEmpty ? nil : host
                if model.newSessionHost != now {
                    model.newSessionHost = now
                    folders = nil
                    folder = nil
                    spaces = []
                    starts = nil
                    past = []
                    picked = nil
                }
                // All at once, each section filled as its answer comes: the past conversations
                // take the Mac longest (it reads their transcripts) and must not hold the rest up.
                async let f: Void = load()
                async let r: Void = loadPast(on: now)
                async let m: Void = loadModels()
                async let s: Void = loadSpaces(on: now)
                _ = await (f, r, m, s)
            }
        }
    }

    /// The agents the chosen computer starts.
    private var agents: [AgentSpec] { Catalog.shared.starting(on: chosenHost) }

    /// The agents to pick from: the Codex app is a place for Codex, picked on Where.
    private var pickable: [AgentSpec] { agents.filter { $0.id != Self.codexApp } }

    /// Codex picked in the Codex app before it was a place is Codex.
    private var agent: String {
        let want = savedAgent == Self.codexApp ? "codex" : savedAgent
        return pickable.contains { $0.id == want } ? want : pickable.first?.id ?? want
    }

    /// The agent the computer is asked for: Codex in the Codex app is its own.
    private var started: String { place?.holder == Self.codexApp ? Self.codexApp : agent }

    private var modelsHere: [AgentModel] { agents.first { $0.id == started }?.models ?? [] }

    /// The chosen agent's model; one it no longer offers counts as the default.
    private var modelBinding: Binding<String> {
        Binding(
            get: {
                let saved = (try? JSONDecoder().decode([String: String].self, from: Data(savedModels.utf8)))?[started] ?? ""
                return modelsHere.contains { $0.id == saved } ? saved : ""
            },
            set: { id in
                var all = (try? JSONDecoder().decode([String: String].self, from: Data(savedModels.utf8))) ?? [:]
                all[started] = id
                savedModels = (try? String(data: JSONEncoder().encode(all), encoding: .utf8)) ?? "{}"
            })
    }

    /// Past conversations of the agent picked above.
    private var continuable: [PastSession] {
        Array(past.filter { $0.agent == started }.prefix(15))
    }

    static let codexApp = "codex-app"

    /// A holder and its space; space nil: the folder's own, else the holder's first choice.
    struct Place: Hashable {
        var holder: String
        var space: String?
    }

    /// The holders this agent can start in, in the list's order. "": a computer from before
    /// them, which picks for itself.
    private var places: [String] {
        let order = Catalog.shared.holderOrder
        var list = (starts ?? [spaces.isEmpty ? "" : "herdr"]).enumerated().sorted { a, b in
            (order.firstIndex(of: a.element) ?? order.count + a.offset) < (order.firstIndex(of: b.element) ?? order.count + b.offset)
        }.map(\.element)
        // Last: Codex starts in a terminal unless the Codex app is picked.
        if agent == "codex", agents.contains(where: { $0.id == Self.codexApp }) { list.append(Self.codexApp) }
        return list
    }

    /// Where it starts: picked on Where, else the preset's holder (its tab or group), else the
    /// one last started in, else the first.
    private var place: Place? {
        let list = places
        if let picked, list.contains(picked.holder) { return picked }
        let mine = chosenHost == preset.host
        // Codex picked in the Codex app before it was a place starts there still.
        let last = savedHolder.isEmpty && savedAgent == Self.codexApp ? Self.codexApp : savedHolder
        guard let holder = [mine ? preset.holder : nil, last].compactMap({ $0 }).first(where: list.contains) ?? list.first else { return nil }
        let space = mine ? preset.space.flatMap { id in spaces(of: holder).first { $0.id == id }?.id } : nil
        return Place(holder: holder, space: space)
    }

    /// A computer from before holders on spaces has only Herdr TUI's.
    private func spaces(of holder: String) -> [Space] {
        spaces.filter { ($0.holder ?? "herdr") == holder || (holder == "" && $0.holder == nil) }
    }

    /// The space the computer is asked for: the one picked, else the one the folder's sessions
    /// are in; nil lets the computer find the folder's own (it sees all of them), else make one.
    private func asked(for place: Place) -> String? {
        if let s = place.space { return s }
        let here = spaces(of: place.holder)
        return model.sessions.first { s in
            s.cwd == folder && HostID.split(s.id).host == chosenHost && here.contains { $0.id == s.space }
        }?.space
    }

    /// The space shown: the one asked for, else a new workspace in Herdr TUI and the first
    /// space in Herdr GUI, as the computer does.
    private func space(for place: Place) -> String? {
        let here = spaces(of: place.holder)
        guard !here.isEmpty else { return nil }
        return asked(for: place) ?? (place.holder == "herdr-gui" ? here.first?.id : PlaceList.newSpace)
    }

    private func placeName(_ holder: String) -> String {
        switch holder {
        case "": String(localized: "Automatic")
        case Self.codexApp: Catalog.shared.word("agent.codex-app")
        default: Holders.name(holder)
        }
    }

    /// "Herdr GUI · mau"; with one holder, the space alone.
    private func placeLabel(_ place: Place) -> String {
        let space = space(for: place).map { id in
            id == PlaceList.newSpace ? String(localized: "New workspace") : spaces.first { $0.id == id }?.name ?? id
        }
        if places.count == 1, let space { return space }
        return [placeName(place.holder), space].compactMap { $0 }.joined(separator: " · ")
    }

    /// A few recent folders, the chosen one always among them.
    private func shown(_ all: [String]) -> [String] {
        var list = Array(all.prefix(6))
        if let folder, !list.contains(folder) { list.insert(folder, at: 0) }
        return list
    }

    @ViewBuilder private var folderRows: some View {
        if let folders {
            ForEach(shown(folders), id: \.self) { path in
                Button { folder = path } label: {
                    HStack {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(verbatim: Format.folder(path))
                                .font(.title3.weight(.medium))
                                .foregroundStyle(.primary)
                            Text(verbatim: Format.shortPath(path))
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.head)
                        }
                        Spacer()
                        if folder == path {
                            Image(systemName: "checkmark")
                                .font(.body.weight(.semibold))
                                .foregroundStyle(.tint)
                        }
                    }
                    .frame(minHeight: 52)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("folder-row")
                .accessibilityAddTraits(folder == path ? .isSelected : [])
            }
            NavigationLink(value: "") {
                Text("Other…").frame(minHeight: 44)
            }
            .accessibilityIdentifier("other-folder")
        } else if let loadFailed {
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: loadFailed)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                Button("Retry") { Task { await load() } }
                    .frame(minHeight: 44)
            }
        } else {
            Loader(size: 22).frame(maxWidth: .infinity, minHeight: 52)
        }
    }

    private var startButton: some View {
        VStack(spacing: 6) {
            if let startFailed {
                Text(verbatim: startFailed)
                    .font(.footnote)
                    .foregroundStyle(Palette.danger)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("start-error")
            }
            Button(action: start) {
                ZStack {
                    if starting { Loader(size: 18, color: .white) } else { Text(startFailed != nil ? "Retry" : "Start agent") }
                }
                .font(.headline)
                .frame(maxWidth: .infinity, minHeight: 52)
            }
            .glassButton(prominent: true)
            // Not while a past conversation is being picked up: that would make two sessions.
            .disabled(folder == nil || agent.isEmpty || starting || resuming != nil)
            .accessibilityIdentifier("start")
        }
        .padding(.horizontal)
        .padding(.vertical, 10)
    }

    /// The chosen computer (nil: the Mac).
    private var chosenHost: String? { host.isEmpty ? nil : host }

    private func load() async {
        loadFailed = nil
        // The preset's folder is on the preset's computer only.
        let presetFolder = chosenHost == preset.host ? preset.folder : nil
        do {
            var list = try await model.folders()
            // Another computer was chosen meanwhile: its own load fills it in.
            guard !Task.isCancelled else { return }
            if let f = presetFolder, !list.contains(f) { list.insert(f, at: 0) }
            folders = list
            if folder == nil { folder = presetFolder ?? list.first }
        } catch {
            guard !Task.isCancelled else { return }
            loadFailed = error.userMessage
        }
    }

    /// The slowest of the four: kept once it has come, and kept when it comes after a pushed
    /// list (Model, Space) cancelled the load; only another computer's answer is dropped.
    private func loadPast(on host: String?) async {
        guard past.isEmpty else { return }
        let recent = await model.recent()
        guard model.newSessionHost == host else { return }
        past = recent
    }

    /// The agents and their models as the computer has them now.
    private func loadModels() async {
        await model.refreshCapabilities(on: chosenHost)
    }

    /// `host`: the computer they are asked of (nil: the Mac).
    private func loadSpaces(on host: String?) async {
        guard spaces.isEmpty, starts == nil else { return }
        let p = await model.places()
        guard !Task.isCancelled, model.newSessionHost == host else { return }
        spaces = p.spaces
        starts = p.starts
    }

    /// Picks a past conversation up where it was, in its own folder.
    private func resume(_ p: PastSession) {
        guard resuming == nil, !starting else { return }
        resuming = p.id
        resumeFailed = nil
        Task {
            do {
                // In the place picked, its own folder's space there.
                let holder = starts == nil || place?.holder == Self.codexApp ? nil : place?.holder
                let id = try await model.newSession(agent: p.agent, cwd: p.cwd, prompt: nil, resume: p.id, holder: holder, host: chosenHost)
                resuming = nil
                onStart(id)
            } catch {
                resuming = nil
                resumeFailed = (p.id, error.userMessage)
            }
        }
    }

    private func start() {
        guard let folder, !starting, resuming == nil else { return }
        starting = true
        startFailed = nil
        let text = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        Task {
            do {
                let chosen = modelBinding.wrappedValue
                let place = place
                // The Codex app is asked for as an agent, as computers before places know it.
                let holder = starts == nil || place?.holder == Self.codexApp ? nil : place?.holder
                let id = try await model.newSession(agent: started, cwd: folder, prompt: text.isEmpty ? nil : text,
                                                    space: place.flatMap { asked(for: $0) },
                                                    model: chosen.isEmpty ? nil : chosen, holder: holder, host: chosenHost)
                if let place { savedHolder = place.holder }
                starting = false
                onStart(id)
            } catch {
                starting = false
                startFailed = error.userMessage
            }
        }
    }
}

/// Where a new session opens: each holder's spaces under its name (Herdr TUI's after "New
/// workspace"), then the holders without spaces.
private struct PlaceList: View {
    static let newSpace = "new"
    @Environment(\.dismiss) private var dismiss
    let places: [String]
    let spaces: [Space]
    let picked: NewSessionView.Place
    let name: (String) -> String
    let onPick: (NewSessionView.Place) -> Void

    private func spaces(of holder: String) -> [Space] {
        spaces.filter { ($0.holder ?? "herdr") == holder || (holder == "" && $0.holder == nil) }
    }

    var body: some View {
        List {
            ForEach(places.filter { !spaces(of: $0).isEmpty }, id: \.self) { holder in
                Section {
                    if holder != "herdr-gui" {
                        row(Text("New workspace"), NewSessionView.Place(holder: holder, space: Self.newSpace))
                    }
                    ForEach(spaces(of: holder), id: \.id) { s in
                        row(Text(verbatim: s.name), NewSessionView.Place(holder: holder, space: s.id))
                    }
                } header: {
                    if places.count > 1 { Text(verbatim: name(holder)) }
                }
            }
            let bare = places.filter { spaces(of: $0).isEmpty }
            if !bare.isEmpty {
                Section {
                    ForEach(bare, id: \.self) { holder in
                        row(Text(verbatim: name(holder)), NewSessionView.Place(holder: holder, space: nil))
                    }
                }
            }
        }
        .navigationTitle("Where")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func row(_ label: Text, _ place: NewSessionView.Place) -> some View {
        let on = picked == place
        return Button {
            onPick(place)
            dismiss()
        } label: {
            HStack {
                label.foregroundStyle(.primary)
                Spacer()
                if on {
                    Image(systemName: "checkmark")
                        .font(.body.weight(.semibold))
                        .foregroundStyle(.tint)
                }
            }
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("place-row")
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// The Mac's folders, one level at a time; "Choose" takes the one shown.
private struct FolderBrowser: View {
    @Environment(AppModel.self) private var model
    /// "" = home.
    let path: String
    let onPick: (String) -> Void
    @State private var dir: Dir?
    @State private var failed = false
    /// A home folder holds hundreds: type a few letters instead of scrolling for one. A field
    /// in the list, not the system search: a folder opened from its results could not go back
    /// to the new session on "Choose" (iOS 26.6).
    @State private var query = ""

    private var shownChildren: [String] {
        guard let dir else { return [] }
        let q = query.trimmingCharacters(in: .whitespaces)
        return q.isEmpty ? dir.children : dir.children.filter { $0.localizedCaseInsensitiveContains(q) }
    }

    var body: some View {
        List {
            if let dir {
                if dir.children.count > 15 {
                    HStack(spacing: 8) {
                        Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                        TextField("Find a folder", text: $query)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .submitLabel(.search)
                            .accessibilityIdentifier("folder-filter")
                        if !query.isEmpty {
                            Button { query = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.tertiary) }
                                .buttonStyle(.plain)
                                .accessibilityLabel("Clear")
                        }
                    }
                    .frame(minHeight: 44)
                }
                if shownChildren.isEmpty {
                    Text("No folders").foregroundStyle(.secondary)
                }
                ForEach(shownChildren, id: \.self) { name in
                    NavigationLink(value: dir.path == "/" ? "/\(name)" : "\(dir.path)/\(name)") {
                        Label {
                            Text(verbatim: name)
                        } icon: {
                            Image(systemName: "folder").foregroundStyle(.secondary)
                        }
                        .frame(minHeight: 44)
                    }
                    .accessibilityIdentifier("browse-row")
                }
            } else if failed {
                Button("Retry") { Task { await load() } }
            } else {
                Loader(size: 22).frame(maxWidth: .infinity, minHeight: 52)
            }
        }
        .navigationTitle(Text(verbatim: dir.map { Format.folder($0.path) } ?? ""))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button("Choose") { if let dir { onPick(dir.path) } }
                    .disabled(dir == nil)
                    .accessibilityIdentifier("choose-folder")
            }
        }
        .task { await load() }
    }

    private func load() async {
        failed = false
        do { dir = try await model.dir(path) } catch { failed = true }
    }
}

/// The group a new session opens in, under the title (iOS 26).
private struct Subtitle: ViewModifier {
    let text: String?

    func body(content: Content) -> some View {
        if #available(iOS 26, *), let text {
            content.navigationSubtitle(Text(verbatim: text))
        } else {
            content
        }
    }
}
