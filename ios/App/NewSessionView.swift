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
        /// The computer it is on (`HostID`; nil: the primary).
        var host: String?
    }

    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    var preset = Preset()
    let onStart: (String) -> Void

    /// The folder pages over the form: the recent ones, then the browser's way down.
    enum Page: Hashable {
        case folders
        case dir(String)
    }

    /// The agent last started; the computer's first when it has not that one.
    @AppStorage("newSessionAgent") private var savedAgent = ""
    @State private var pickedAgent = false
    @State private var folders: [String]?
    @State private var spaces: [Space] = []
    /// The holders a session can start in now; nil from a computer before them, which picks.
    @State private var starts: [String]?
    /// The holders a space can be made in now; nil from a computer before them: Herdr TUI.
    @State private var makes: [String]?
    /// The holder last started in, and the one each agent was started in (agent → holder).
    @AppStorage("newSessionHolder") private var savedHolder = ""
    @AppStorage("newSessionHolders") private var savedHolders = "{}"
    /// The session last started in each holder ("computer|holder" → its id, then its space
    /// when that was known): the next one goes to its space.
    @AppStorage("newSessionLast") private var savedLast = "{}"
    /// Picked on the switch or in the list of spaces; nil: the preset's, else the last.
    @State private var picked: Place?
    /// The computer has said where it can start (or that it cannot say): until then a Start
    /// would leave the holder and the space to the computer.
    @State private var placed = false
    /// A draft per computer, kept only while this sheet is open.
    @State private var spaceNames: [String: String] = [:]
    @State private var focusName = false
    @FocusState private var naming: Bool
    @State private var nameFieldID = UUID()
    /// The model each agent starts with ("" = its own default), remembered.
    @AppStorage("newSessionModels") private var savedModels = "{}"
    @State private var pages: [Page] = []
    /// Why the folders did not load.
    @State private var loadFailed: String?
    /// The folder picked by hand; nil: the space's own.
    @State private var folder: String?
    // A transport timeout can leave a created thread on the Mac. Retry the same
    // request only while the sheet still names that computer, folder and model.
    struct DesktopStart {
        let host: String?
        let folder: String
        let model: String
        let token = UUID().uuidString
        var uncertain = false

        static func unconfirmed(_ reason: String) -> Bool {
            // Older hosts could fail after getting an ID but before acknowledging it.
            reason == "Codex did not confirm the new thread."
                || reason.contains("thread/unsubscribe") || reason.contains("thread/start")
                || reason == "Codex app-server disconnected"
        }

        func matches(_ host: String?, _ folder: String?, _ model: String) -> Bool {
            self.host == host && self.folder == folder && self.model == model
        }
    }

    @State private var desktopStart: DesktopStart?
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
        NavigationStack(path: $pages) { form }
    }

    private var form: some View {
        ScrollViewReader { proxy in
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
                    VStack(spacing: 10) {
                        Segments(items: pickable.map { ($0.id, Catalog.shared.word($0.name)) }, selection: agent, tag: "agent") {
                            savedAgent = $0
                            pickedAgent = true
                        }
                        if let place, places.count > 1 {
                            Segments(items: places.map { ($0, placeName($0)) }, selection: place.holder, tag: "holder") { pick(Place(holder: $0)) }
                        }
                    }
                    .listRowInsets(EdgeInsets())
                    .listRowBackground(Color.clear)
                }
                Section {
                    if let place, let space = place.space {
                        NavigationLink {
                            SpaceList(spaces: spaces(of: place.holder), makes: canMake(place.holder), picked: space) { id in
                                pick(Place(holder: place.holder, space: id))
                                focusName = id == SpaceList.new && starts != nil
                            }
                        } label: {
                            LabeledContent("Workspace", value: space == SpaceList.new ? String(localized: "New") : spaces.first { $0.id == space }?.name ?? space)
                        }
                        .accessibilityIdentifier("space")
                        // A computer from before names calls it after its folder.
                        if space == SpaceList.new, starts != nil {
                            LabeledContent("Name") {
                                TextField(text: spaceName) { Text(verbatim: shownFolder.map(Format.folder) ?? "") }
                                    .focused($naming)
                                    .multilineTextAlignment(.trailing)
                                    .submitLabel(.done)
                                    .accessibilityIdentifier("space-name")
                                    .id(nameFieldID)
                            }
                            .id("space-name")
                        }
                    }
                    folderRow
                    if !modelsHere.isEmpty {
                        NavigationLink {
                            ModelList(models: modelsHere, selection: modelBinding)
                        } label: {
                            LabeledContent("Model", value: modelsHere.first { $0.id == modelBinding.wrappedValue }?.name ?? String(localized: "Default"))
                        }
                        .accessibilityIdentifier("model")
                    }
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
                            .disabled(resuming != nil || starting || !placeReady)
                            .accessibilityIdentifier("past-session")
                        }
                    }
                }
            }
            // Only a tap on New workspace asks for the keyboard, once the picker has closed.
            .onAppear {
                guard focusName else { return }
                focusName = false
                proxy.scrollTo("space-name", anchor: .center)
                naming = true
            }
            .onDisappear {
                // NavigationStack restores the same field's first responder on Back.
                // Keep its draft, but give the next visit a fresh field.
                naming = false
                nameFieldID = UUID()
            }
            // A drag puts away the keyboard the new space's name brought up.
            .scrollDismissesKeyboard(.immediately)
            .navigationTitle("New session")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
            .bottomControls { startButton }
            .navigationDestination(for: Page.self) { page in
                switch page {
                case .folders:
                    FolderList(folders: $folders, failed: $loadFailed, chosen: shownFolder, retry: { Task { await load() } }) { picked in
                        folder = picked
                        pages = []
                    }
                case .dir(let path):
                    FolderBrowser(path: path) { picked in
                        if folders?.contains(picked) == false { folders?.insert(picked, at: 0) }
                        folder = picked
                        pages = []
                    }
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
                    makes = nil
                    placed = false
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

    private var spaceName: Binding<String> {
        let computer = host
        return Binding(get: { spaceNames[computer] ?? "" }, set: { spaceNames[computer] = $0 })
    }

    /// The agents the chosen computer starts.
    private var agents: [AgentSpec] { Catalog.shared.starting(on: chosenHost) }

    /// The agents to pick from: the Codex app is a place for Codex, picked on the switch below.
    private var pickable: [(id: String, name: String)] {
        let terminal = agents.contains { $0.id == "codex" }
        return agents.compactMap { spec in
            if spec.id != Self.codexApp { return (spec.id, spec.name) }
            // Desktop brings its own Codex, even on a Mac without the CLI.
            return terminal ? nil : ("codex", "agent.codex")
        }
    }

    /// Codex picked in the Codex app before it was a place is Codex.
    private var agent: String {
        // The Desktop tab only has one agent, even if the last start was Claude.
        if !pickedAgent, chosenHost == preset.host, preset.holder == Self.codexApp,
           agents.contains(where: { $0.id == Self.codexApp }) { return "codex" }
        let want = savedAgent == Self.codexApp ? "codex" : savedAgent
        return pickable.contains { $0.id == want } ? want : pickable.first?.id ?? want
    }

    /// The agent the computer is asked for: Codex in the Codex app is its own.
    private var started: String { place?.holder == Self.codexApp ? Self.codexApp : agent }

    // Until Places arrives a saved terminal holder can be missing from the
    // switch. Never start in Desktop just because it temporarily comes first.
    private var placeReady: Bool {
        if placed { return true }
        guard started == Self.codexApp else { return false }
        let requested = picked?.holder ?? (chosenHost == preset.host ? preset.holder : nil)
        return requested == Self.codexApp || !agents.contains { $0.id == "codex" }
    }

    private var modelsHere: [AgentModel] { agents.first { $0.id == started }?.models ?? [] }

    private static func kept<T: Decodable>(_ json: String) -> [String: T] {
        (try? JSONDecoder().decode([String: T].self, from: Data(json.utf8))) ?? [:]
    }

    private static func keep<T: Encodable>(_ map: [String: T]) -> String {
        (try? String(data: JSONEncoder().encode(map), encoding: .utf8)) ?? "{}"
    }

    /// The chosen agent's model; one it no longer offers counts as the default.
    private var modelBinding: Binding<String> {
        Binding(
            get: {
                let saved = (Self.kept(savedModels) as [String: String])[started] ?? ""
                return modelsHere.contains { $0.id == saved } ? saved : ""
            },
            set: { id in
                var all: [String: String] = Self.kept(savedModels)
                all[started] = id
                savedModels = Self.keep(all)
            })
    }

    /// Past conversations of the agent picked above.
    private var continuable: [PastSession] {
        Array(past.filter { $0.agent == started }.prefix(15))
    }

    static let codexApp = "codex-app"

    /// A holder and the space in it; space nil: the one last started in, else its first.
    struct Place: Hashable {
        var holder: String
        var space: String?
    }

    /// The holders this agent can start in, in the list's order; for Codex its app first.
    /// "": a computer from before them, which picks for itself.
    private var places: [String] {
        let order = Catalog.shared.holderOrder
        let list = (starts ?? [spaces.isEmpty ? "" : "herdr"]).enumerated().sorted { a, b in
            (order.firstIndex(of: a.element) ?? order.count + a.offset) < (order.firstIndex(of: b.element) ?? order.count + b.offset)
        }.map(\.element)
        guard agent == "codex", agents.contains(where: { $0.id == Self.codexApp }) else { return list }
        return agents.contains { $0.id == "codex" } ? [Self.codexApp] + list : [Self.codexApp]
    }

    /// Where it starts. The holder: picked on the switch, else the preset's (its tab or group),
    /// else the one this agent was last started in, else the one last started in, else the
    /// first. With the space it opens in there.
    private var place: Place? {
        let list = places
        let mine = chosenHost == preset.host
        // Codex picked in the Codex app before it was a place starts there still.
        let last = savedHolder.isEmpty && savedAgent == Self.codexApp ? Self.codexApp : savedHolder
        let known = [picked?.holder, mine ? preset.holder : nil, (Self.kept(savedHolders) as [String: String])[agent], last]
        guard let holder = known.compactMap({ $0 }).first(where: list.contains) ?? list.first else { return nil }
        return Place(holder: holder, space: space(in: holder))
    }

    /// The space it opens in: the one picked, else the group's, else the one last started in,
    /// else the first; a new one where there is none yet. nil: the holder has no spaces.
    private func space(in holder: String) -> String? {
        let here = spaces(of: holder)
        let new = canMake(holder) ? SpaceList.new : nil
        let real = { (id: String?) in here.first { $0.id == id }?.id }
        if let picked, picked.holder == holder, let id = picked.space {
            if let id = id == SpaceList.new ? new : real(id) { return id }
        }
        if chosenHost == preset.host, let id = real(preset.space) { return id }
        return lastSpaces(in: holder).lazy.compactMap { real($0) }.first ?? here.first?.id ?? new
    }

    private func lastKey(_ holder: String) -> String { "\(host)|\(holder)" }

    /// The space of the session last started in the holder, then the one kept with it: for
    /// once that session is gone, or not listed yet with its space.
    private func lastSpaces(in holder: String) -> [String] {
        guard let last = (Self.kept(savedLast) as [String: [String]])[lastKey(holder)] else { return [] }
        return [model.sessions.first { $0.id == last.first }?.space, last.dropFirst().first].compactMap { $0 }
    }

    /// A computer from before holders on spaces has only Herdr TUI's.
    private func spaces(of holder: String) -> [Space] {
        spaces.filter { ($0.holder ?? "herdr") == holder || (holder == "" && $0.holder == nil) }
    }

    /// A computer from before it said so makes a space only in Herdr TUI.
    private func canMake(_ holder: String) -> Bool {
        makes?.contains(holder) ?? (holder == "herdr" && !spaces(of: holder).isEmpty)
    }

    /// The folder the place's space works in: the computer's word, else its sessions' here.
    private func ownFolder(_ place: Place?) -> String? {
        guard let place, let space = spaces(of: place.holder).first(where: { $0.id == place.space }) else { return nil }
        return space.folder ?? model.sessions.first { $0.space == space.id && HostID.split($0.id).host == chosenHost }?.cwd
    }

    /// Where it starts: the folder picked by hand, else the group's, else the space's own,
    /// else the one last worked in.
    private var shownFolder: String? {
        if let folder { return folder }
        if picked == nil, chosenHost == preset.host, let f = preset.folder { return f }
        return ownFolder(place) ?? folders?.first
    }

    /// Another holder or space: the folder follows to the space's own; with none to follow (a
    /// new space, tmux) it stays where it was.
    private func pick(_ place: Place) {
        let before = shownFolder
        picked = place
        folder = nil
        if ownFolder(self.place) == nil { folder = before }
    }

    private func placeName(_ holder: String) -> String {
        switch holder {
        case "": String(localized: "Automatic")
        case Self.codexApp: Catalog.shared.word("agent.codex-app")
        default: Holders.name(holder)
        }
    }

    @ViewBuilder private var folderRow: some View {
        // With no folder yet (a computer that has worked in none), the way to Other….
        if shownFolder != nil || folders != nil {
            NavigationLink(value: Page.folders) {
                HStack {
                    Text("Folder")
                    Spacer(minLength: 12)
                    Text(verbatim: shownFolder.map(Format.shortPath) ?? "")
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.head)
                }
            }
            .accessibilityIdentifier("folder")
        } else if let loadFailed {
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: loadFailed)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                Button("Retry") { Task { await load() } }
                    .frame(minHeight: 44)
            }
        } else {
            LabeledContent("Folder") { Loader(size: 18) }
        }
    }

    private var uncertain: Bool {
        started == Self.codexApp && desktopStart?.uncertain == true
            && desktopStart?.matches(chosenHost, shownFolder, modelBinding.wrappedValue) == true
    }

    private var startButton: some View {
        VStack(spacing: 6) {
            if uncertain {
                Text("Check the thread in Codex.")
                    .font(.footnote)
                    .foregroundStyle(Palette.danger)
                    .accessibilityIdentifier("start-error")
            } else if let startFailed {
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
            .disabled(uncertain || shownFolder == nil || !placeReady || agent.isEmpty || starting || resuming != nil)
            .accessibilityIdentifier("start")
        }
        .padding(.horizontal)
        .padding(.vertical, 10)
    }

    /// The chosen computer (nil: the Mac).
    private var chosenHost: String? { host.isEmpty ? nil : host }

    /// Kept when it comes after a pushed page (the folders' own too) cancelled the load; only
    /// another computer's answer is dropped: its own load fills it in.
    private func load() async {
        let host = model.newSessionHost
        loadFailed = nil
        do {
            let list = try await model.folders()
            guard model.newSessionHost == host else { return }
            folders = list
        } catch {
            guard model.newSessionHost == host, !(error is CancellationError) else { return }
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
        guard model.newSessionHost == host else { return }
        spaces = p.spaces
        starts = p.starts
        makes = p.makes
        placed = true
    }

    /// What the computer is asked for besides the agent and the folder: the holder (nil for
    /// the Codex app, asked for as an agent, as computers before places know it), the space
    /// and the name of a new one.
    private var asked: (holder: String?, space: String?, name: String?) {
        let place = place
        let name = spaceNames[host, default: ""].trimmingCharacters(in: .whitespacesAndNewlines)
        return (starts == nil || place?.holder == Self.codexApp ? nil : place?.holder, place?.space,
                starts != nil && place?.space == SpaceList.new && !name.isEmpty ? name : nil)
    }

    /// The next one starts where this one did.
    private func remember(_ place: Place?, session: String) {
        // "": a computer from before places picked for itself.
        guard let place, !place.holder.isEmpty else { return }
        savedHolder = place.holder
        var holders: [String: String] = Self.kept(savedHolders)
        holders[agent] = place.holder
        savedHolders = Self.keep(holders)
        guard let space = place.space else { return }
        var last: [String: [String]] = Self.kept(savedLast)
        // A new space's id is the session's to tell, once it is listed.
        last[lastKey(place.holder)] = space == SpaceList.new ? [session] : [session, space]
        savedLast = Self.keep(last)
    }

    /// Picks a past conversation up where it was: in its own folder, in the place shown.
    private func resume(_ p: PastSession) {
        guard resuming == nil, !starting, placeReady, p.agent == started else { return }
        let (place, asked, host) = (place, asked, chosenHost)
        resuming = p.id
        resumeFailed = nil
        Task {
            do {
                let id = try await model.newSession(agent: p.agent, cwd: p.cwd, prompt: nil, resume: p.id, space: asked.space, holder: asked.holder, spaceName: asked.name, host: host)
                remember(place, session: id)
                resuming = nil
                onStart(id)
            } catch {
                resuming = nil
                resumeFailed = (p.id, error.userMessage)
            }
        }
    }

    private func start() {
        guard let folder = shownFolder, !starting, resuming == nil, placeReady, !uncertain else { return }
        // Places can arrive between the tap and the task. Use exactly what was shown.
        let (place, asked, started, host) = (place, asked, started, chosenHost)
        let chosen = modelBinding.wrappedValue
        if started == Self.codexApp, desktopStart?.matches(host, folder, chosen) != true {
            desktopStart = DesktopStart(host: host, folder: folder, model: chosen)
        }
        let token = started == Self.codexApp ? desktopStart?.token : nil
        starting = true
        startFailed = nil
        Task {
            do {
                let id = try await model.newSession(agent: started, cwd: folder, prompt: nil, space: asked.space,
                                                    model: chosen.isEmpty ? nil : chosen, holder: asked.holder, spaceName: asked.name, host: host, desktopToken: token)
                remember(place, session: id)
                starting = false
                onStart(id)
            } catch {
                starting = false
                if token != nil, case MauError.Rejected(let reason) = error {
                    if DesktopStart.unconfirmed(reason) {
                        desktopStart?.uncertain = true
                        return
                    }
                    // The Mac caches definitive refusals under the original token.
                    desktopStart = nil
                }
                startFailed = error.userMessage
            }
        }
    }
}

/// One of a few, as a segmented control: more than fit scroll sideways, the type keeps its size.
private struct Segments: View {
    let items: [(id: String, name: String)]
    let selection: String
    /// Each segment is "<tag>-<id>" to the tests.
    let tag: String
    let pick: (String) -> Void

    private static let chosen = Color(UIColor { $0.userInterfaceStyle == .dark ? .systemGray2 : .white })

    var body: some View {
        ViewThatFits(in: .horizontal) {
            row(filling: true)
            ScrollViewReader { proxy in
                ScrollView(.horizontal, showsIndicators: false) { row(filling: false) }
                    .onAppear { proxy.scrollTo(selection) }
                    .onChange(of: selection) { withAnimation { proxy.scrollTo(selection) } }
            }
        }
        .background(Color(.tertiarySystemFill))
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func row(filling: Bool) -> some View {
        HStack(spacing: 0) {
            ForEach(items, id: \.id) { item in
                let on = item.id == selection
                Button { pick(item.id) } label: {
                    Text(verbatim: item.name)
                        .font(.subheadline.weight(on ? .semibold : .regular))
                        .lineLimit(1)
                        .fixedSize()
                        .padding(.horizontal, 16)
                        .frame(maxWidth: filling ? .infinity : nil, minHeight: 38)
                        .background(on ? Self.chosen : .clear, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .id(item.id)
                .accessibilityIdentifier("\(tag)-\(item.id)")
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .padding(3)
    }
}

/// The holder's spaces as its sidebar has them, then a new one where it can be made.
private struct SpaceList: View {
    static let new = "new"
    @Environment(\.dismiss) private var dismiss
    let spaces: [Space]
    let makes: Bool
    let picked: String
    let onPick: (String) -> Void

    var body: some View {
        List {
            ForEach(spaces, id: \.id) { s in
                row(Text(verbatim: s.name).foregroundStyle(.primary), s.id)
            }
            if makes {
                row(Text("New workspace").foregroundStyle(.tint), Self.new)
            }
        }
        .navigationTitle("Workspace")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func row(_ label: some View, _ id: String) -> some View {
        let on = picked == id
        return Button {
            onPick(id)
            dismiss()
        } label: {
            HStack {
                label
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

/// A few recent folders, the chosen one always among them, and the way to any other.
private struct FolderList: View {
    @Binding var folders: [String]?
    @Binding var failed: String?
    let chosen: String?
    let retry: () -> Void
    let onPick: (String) -> Void

    private var shown: [String] {
        var list = Array((folders ?? []).prefix(6))
        if let chosen, !list.contains(chosen) { list.insert(chosen, at: 0) }
        return list
    }

    var body: some View {
        List {
            ForEach(shown, id: \.self) { path in
                Button { onPick(path) } label: {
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
                        if chosen == path {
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
                .accessibilityAddTraits(chosen == path ? .isSelected : [])
            }
            if folders != nil {
                NavigationLink(value: NewSessionView.Page.dir("")) {
                    Text("Other…").frame(minHeight: 44)
                }
                .accessibilityIdentifier("other-folder")
            } else if let failed {
                VStack(alignment: .leading, spacing: 4) {
                    Text(verbatim: failed)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    Button("Retry", action: retry)
                        .frame(minHeight: 44)
                }
            } else {
                Loader(size: 22).frame(maxWidth: .infinity, minHeight: 52)
            }
        }
        .navigationTitle("Folder")
        .navigationBarTitleDisplayMode(.inline)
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
                    NavigationLink(value: NewSessionView.Page.dir(dir.path == "/" ? "/\(name)" : "\(dir.path)/\(name)")) {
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
