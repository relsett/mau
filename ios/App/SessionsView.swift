import SwiftUI

struct SessionsView: View {
    @Environment(AppModel.self) private var model
    @State private var creating: NewSessionView.Preset?
    @State private var confirmForget = false
    @State private var renaming: SessionToRename?
    @State private var newName = ""
    @State private var closing: SessionInfo?
    @State private var failure: Failure?
    @State private var query = ""
    @State private var showSettings = false
    /// What Settings asked for as it closed (the pairing sheet can't open over it).
    @State private var afterSettings: (() -> Void)?
    /// Sessions of one host only: "" every host, "mac" the Mac's, else a host's 16 hex digits.
    @AppStorage("hostFilter") private var hostFilter = ""
    @State private var relayOffer = false
    /// The trial whose last-day line was closed (its end, unix): not shown again.
    @AppStorage("trialBannerClosed") private var trialBannerClosed = 0.0
    /// The offer once the trial is over: once a launch.
    @State private var offered = false

    @State private var link: LinkState = .fine
    /// Groups folded to their header, by `Group.key`, one per line.
    @AppStorage("foldedGroups") private var foldedRaw = ""
    /// Groups showing all their sessions, not only the latest few.
    @AppStorage("expandedGroups") private var expandedRaw = ""
    /// "recent": what ran lately by status, or a holder's sessions grouped its way
    /// (`Holders`). "spaces", from before the holders had tabs, is the first holder's. A new
    /// key once: Recent became the default, and a choice made while it was not should not keep it.
    @AppStorage("sessionsTab2") private var tab = Self.recentTab
    /// Holders hidden in Settings: their tab and their sessions, everywhere in the list.
    @AppStorage("hiddenHolders") private var hiddenRaw = ""
    /// The highlight that slides from one tab to the other.
    @Namespace private var tabHighlight
    /// The tab strip's viewport width, so tabs stretch to fill it when they fit and scroll when they don't.
    @State private var tabsWidth: CGFloat = 0

    /// Once the trial is over and the relay keeps the phone out: the offer, once a launch,
    /// when no other sheet is up (it would not show).
    private func offerIfOver() {
        guard RelayLicense.shared.shutOut, model.usesOurRelay, !offered, !relayOffer,
              !showSettings, creating == nil else { return }
        relayOffer = true
    }

    /// The trial's last day on our relay, unless its line was closed.
    private var showsTrialBanner: Bool {
        let license = RelayLicense.shared
        guard license.phase == .lastDay, license.standing?.enforced == true, model.usesOurRelay else { return false }
        return license.standing?.trialEnds?.timeIntervalSince1970 != trialBannerClosed
    }

    var body: some View {
        let onHost = model.sessions.filter(onChosenHost)
        let hidden = Holders.hiding(hiddenRaw, of: onHost)
        let here = onHost.filter { !hidden.contains($0.backend) }
        let holders = Holders.present(here)
        let current = Self.current(tab, holders: holders)
        content(here: here, current: current)
            // One opaque top chrome avoids a double safeAreaInset (where scrolled cards bled
            // behind transparent banner edges) and keeps inline title + tabs flush.
            .safeAreaInset(edge: .top, spacing: 0) {
                VStack(spacing: 0) {
                    if model.leaveDemo != nil {
                        demoCard
                        if showsOfflineCard { offlineCard }
                    } else if model.unpaired {
                        unpairedCard
                    } else if showsOfflineCard {
                        offlineCard
                    } else if showsTrialBanner {
                        RelayTrialBanner(open: { relayOffer = true }, close: {
                            trialBannerClosed = RelayLicense.shared.standing?.trialEnds?.timeIntervalSince1970 ?? 0
                        })
                    }
                    if !model.sessions.isEmpty {
                        tabPicker(holders, current: current)
                        hostRow
                    }
                }
                .background(Palette.page)
            }
            .onChange(of: RelayLicense.shared.shutOut, initial: true) { offerIfOver() }
            // Another sheet was up when the trial ended: offer once it is gone.
            .onChange(of: showSettings) { offerIfOver() }
            .onChange(of: creating == nil) { offerIfOver() }
            .sheet(isPresented: $relayOffer) { RelayOfferView(shown: { offered = true }) }
            .navigationTitle("Sessions")
            .navigationBarTitleDisplayMode(.inline)
            .searchable(text: $query, prompt: Text("Search"))
            .modifier(LinkWatch(connection: activeConnection, shown: $link))
            .modifier(LinkSubtitle(state: showsOfflineCard ? .fine : link))
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button { showSettings = true } label: {
                        Image(systemName: "gearshape")
                            .frame(minWidth: 44, minHeight: 44)
                    }
                    .accessibilityLabel("Settings")
                    .accessibilityIdentifier("menu")
                }
                ToolbarItem(placement: .primaryAction) {
                    Button { creating = NewSessionView.Preset(holder: shownHolder, host: chosenHost == "" || chosenHost == "mac" ? nil : chosenHost) } label: {
                        Image(systemName: "plus")
                            .frame(minWidth: 44, minHeight: 44)
                    }
                    .accessibilityLabel("New session")
                    .accessibilityIdentifier("new-session")
                }
            }
            .confirmationDialog("Forget this computer?", isPresented: $confirmForget, titleVisibility: .visible) {
                Button("Forget", role: .destructive) { model.forget() }
            }
            .sheet(isPresented: $showSettings, onDismiss: {
                let then = afterSettings
                afterSettings = nil
                then?()
            }) {
                SettingsView { then in
                    afterSettings = then
                    showSettings = false
                }
            }
            // An empty name gives back the agent's own (the prompt says so).
            .alert("Rename", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } })) {
                TextField("Name", text: $newName, prompt: Text("The agent's name"))
                    .accessibilityIdentifier("rename-field")
                Button("Cancel", role: .cancel) { renaming = nil }
                Button("Save") {
                    if let s = renaming {
                        let title = newName.trimmingCharacters(in: .whitespacesAndNewlines)
                        Task {
                            do { try await model.rename(s.id, to: title) } catch { failure = Failure("Couldn't rename the session", error) }
                        }
                    }
                    renaming = nil
                }
            }
            .failureAlert($failure)
            .sheet(item: $creating) { preset in
                NewSessionView(preset: preset) { id in
                    creating = nil
                    model.path.append(id)
                }
            }
    }

    @ViewBuilder private func content(here: [SessionInfo], current: String) -> some View {
        if model.sessions.isEmpty {
            ZStack {
                if model.sessionsLoaded {
                    emptyState
                } else if model.unpaired {
                    Color.clear
                } else {
                    Loader(size: 30)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Palette.page)
        } else {
            let shown = here.filter { matches($0) && (current == Self.recentTab || $0.backend == current) }
            let _ = model.settleTick
            let recent = current == Self.recentTab
            let sections = Self.sections(shown, recent: recent, searching: !query.isEmpty,
                                         status: model.steadyStatus, unread: model.isUnread)
            // Untouched for days: out of the spaces, into one folded section at the bottom.
            let old = !recent && query.isEmpty ? sections.others.filter(Self.isOld) : []
            let oldIds = Set(old.map(\.id))
            let groups = recent ? [] : Self.groups(sections.others.filter { !oldIds.contains($0.id) }, demo: model.isDemo)
            let page = SessionPositions.Page(tab: current, host: chosenHost, searching: !query.isEmpty)
            // Keep the same List identity across search entry/exit so .searchable stays intact.
            let listID = SessionPositions.Page(tab: current, host: chosenHost, searching: false)
            let rows = visibleRows(sections, recent: recent, groups: groups, old: old, in: current)
            List {
                // The limits are the Mac's: not over another host's sessions alone.
                if query.isEmpty, chosenHost == "" || chosenHost == "mac", LimitsLine.shows(model.usage) {
                    LimitsLine(usage: model.usage)
                        .listRowInsets(EdgeInsets(top: 2, leading: 20, bottom: 6, trailing: 20))
                        .listRowSeparator(.hidden)
                        .listRowBackground(Color.clear)
                }
                if shown.isEmpty, query.isEmpty, let name = chosenHostName {
                    // One host picked, and nothing runs there yet.
                    ContentUnavailableView {
                        Label("No agents on \(name) yet", systemImage: "terminal")
                    }
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
                    .accessibilityIdentifier("host-empty")
                } else if shown.isEmpty {
                    ContentUnavailableView.search(text: query)
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                }
                top("Waiting for you", sections.waiting, key: "top:waiting")
                top("New replies", sections.unread, key: "top:unread")
                top("Working", sections.working, key: "top:working")
                if recent {
                    if sections.isEmpty && !shown.isEmpty {
                        ContentUnavailableView("Nothing in the last 24 hours", systemImage: "clock")
                            .listRowBackground(Color.clear)
                            .listRowSeparator(.hidden)
                    }
                    top("Others", sections.others, key: "top:others")
                } else {
                    ForEach(groups, id: \.key) { group($0) }
                    if !old.isEmpty { older(old, in: current) }
                }
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .background(Palette.page)
            // Rows under the search field fade out instead of peeking out beside it.
            .solidEdges(.bottom)
            .modifier(KeepSessionPosition(page: page, rows: rows))
            .id(listID)
        }
    }
}

extension SessionsView {
    /// Paired, and nothing runs yet: how an agent shows up here, and the way to start one.
    fileprivate var emptyState: some View {
        ContentUnavailableView {
            Label {
                Text("No agents yet")
            } icon: {
                CatImage(cat: .thinking, size: 150)
            }
        } description: {
            Text("Start Claude Code or Codex in Herdr or tmux on your computer, and it shows up here.")
        } actions: {
            // Only when the computer is there to start it.
            if !model.unpaired, case .online = activeConnection.state {
                Button("Start agent") { creating = NewSessionView.Preset(host: chosenHost == "" || chosenHost == "mac" ? nil : chosenHost) }
                    .buttonStyle(.borderedProminent)
                    .tint(Palette.fill)
                    .accessibilityIdentifier("empty-start")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sessions-empty")
    }

    /// The demo says it is one, and how to leave it for pairing.
    fileprivate var demoCard: some View {
        HStack(spacing: 10) {
            Text("Demo")
                .font(.subheadline.weight(.semibold))
            Spacer(minLength: 8)
            Button { model.leaveDemo?() } label: {
                Text("Connect a computer")
                    .font(.subheadline.weight(.semibold))
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
            }
            .glassButton(prominent: true)
            .accessibilityIdentifier("leave-demo")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .glassCard()
        .padding(.horizontal, 12)
        .padding(.top, 4)
        .padding(.bottom, 6)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("demo-banner")
    }

    /// The computer stopped answering: the sleeping cat, that what is here is how it last was,
    /// and Try again to dial afresh.
    fileprivate var offlineCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                CatImage(cat: .asleep, size: 56)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Can't reach the computer")
                        .font(.subheadline.weight(.semibold))
                    Text("It may be asleep. Everything here is as it was when it last answered.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            Button {
                activeConnection.retry()
            } label: {
                Text("Try again")
                    .font(.subheadline.weight(.semibold))
                    .frame(maxWidth: .infinity, minHeight: 40)
            }
            .glassButton()
            .accessibilityIdentifier("try-again")
        }
        .padding(12)
        .glassCard()
        .padding(.horizontal, 12)
        .padding(.top, 4)
        .padding(.bottom, 6)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("offline-card")
    }

    /// The Mac no longer knows this iPhone: say so, keep everything, and offer a new code.
    fileprivate var unpairedCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("The computer forgot this iPhone")
                .font(.subheadline.weight(.semibold))
            HStack(spacing: 10) {
                Button { model.repairing = true } label: {
                    Label("Scan again", systemImage: "qrcode.viewfinder")
                        .frame(maxWidth: .infinity, minHeight: 44)
                }
                .glassButton(prominent: true)
                .accessibilityIdentifier("rescan")
                Button("Forget", role: .destructive) { confirmForget = true }
                    .frame(minHeight: 44)
                    .padding(.horizontal, 8)
            }
        }
        .padding(14)
        .glassCard()
        .padding(.horizontal, 12)
        .padding(.top, 4)
        .padding(.bottom, 6)
        .accessibilityIdentifier("unpaired")
    }

    /// Every word of the query is in the title, the folder path or the agent's name.
    fileprivate func matches(_ s: SessionInfo) -> Bool {
        let words = query.split(whereSeparator: \.isWhitespace)
        guard !words.isEmpty else { return true }
        let hay = [Format.title(s.title), s.cwd, Format.agent(s.agent)].joined(separator: " ")
        return words.allSatisfy { hay.range(of: $0, options: [.caseInsensitive, .diacriticInsensitive]) != nil }
    }

    /// A holder's sessions by its own groups (`holderGroup`: Herdr's spaces, tmux's sessions)
    /// in its own order; from an older host, by Herdr space, else by folder, the latest news
    /// first.
    struct Group {
        let key: String
        let name: String
        let space: String?
        let order: UInt32
        /// A folder's group: its cards need not name the folder.
        let byFolder: Bool
        var sessions: [SessionInfo]
    }

    static func groups(_ list: [SessionInfo], demo: Bool) -> [Group] {
        var out: [Group] = []
        var at: [String: Int] = [:]
        // The list comes newest first, so first seen is the order where the holder has none.
        for s in list {
            // Groups are each computer's own: "w1" or ~ on two of them are two groups.
            let host = HostID.split(s.id).host.map { "\($0)/" } ?? ""
            let folder = s.cwd.count > 1 && s.cwd.hasSuffix("/") ? String(s.cwd.dropLast()) : s.cwd
            // A Herdr space by its id: two spaces may share a name, and folded ones stay folded.
            let spacePrefix = s.backend == "herdr" ? "space:" : "\(s.backend):space:"
            let own = s.space.map { spacePrefix + $0 } ?? s.holderGroup.map { "\(s.backend):\($0)" }
            let key = (demo ? "demo/" : "") + host + (own ?? "folder:\(folder)")
            if let i = at[key] { out[i].sessions.append(s) } else {
                at[key] = out.count
                let name = s.holderGroup ?? (s.group.isEmpty ? Format.folder(s.cwd) : s.group)
                let order = own == nil ? 0 : s.spaceOrder
                out.append(Group(key: key, name: name, space: s.space, order: order, byFolder: own == nil, sessions: [s]))
            }
        }
        // The Mac's groups in the holder's order, then each other computer's; then the rest.
        let onMac = { (g: Group) in HostID.split(g.sessions[0].id).host == nil }
        let ordered = out.filter { $0.order > 0 }.sorted { (onMac($0) ? 0 : 1, $0.order) < (onMac($1) ? 0 : 1, $1.order) }
        return ordered + out.filter { $0.order == 0 }
    }

    /// No activity for three days. A new session with no transcript yet is not old.
    fileprivate static func isOld(_ s: SessionInfo) -> Bool {
        s.activityMs > 0 && Date().timeIntervalSince1970 * 1000 - Double(s.activityMs) > 3 * 86_400_000
    }

    static let recentTab = "recent"

    /// The holder of the tab on screen; nil on Recent.
    private var shownHolder: String? {
        let onHost = model.sessions.filter(onChosenHost)
        let hidden = Holders.hiding(hiddenRaw, of: onHost)
        let current = Self.current(tab, holders: Holders.present(onHost.filter { !hidden.contains($0.backend) }))
        return current == Self.recentTab ? nil : current
    }

    /// The tab to show: the one picked while its holder is there, else Recent.
    static func current(_ tab: String, holders: [String]) -> String {
        if tab == "spaces" { return holders.first ?? recentTab }
        return holders.contains(tab) ? tab : recentTab
    }

    /// Recent, then a tab for each holder: big and easy to hit (the system's segmented control
    /// stays small), scrolling sideways once the labels would crowd each other.
    fileprivate func tabPicker(_ holders: [String], current: String) -> some View {
        // Outer horizontal margin (16 × 2) + capsule track padding (2 × 2) = 36.
        let innerWidth = max(0, tabsWidth - 36)
        return ScrollViewReader { proxy in
            ScrollView(.horizontal, showsIndicators: false) {
                TabRowLayout(spacing: 4, minTotalWidth: innerWidth) {
                    tabButton(Text("Recent"), Self.recentTab, current: current, id: "tab-recent")
                        .id(Self.recentTab)
                    ForEach(holders, id: \.self) { h in
                        tabButton(Text(verbatim: Holders.name(h)), h, current: current, id: "tab-\(h)")
                            .id(h)
                    }
                }
                // Only the highlight slides: the list itself changes at once, as it did.
                .animation(.snappy, value: current)
                .padding(2)
                .background(Palette.sunken, in: Capsule())
                // Vertical padding inside the scroll view keeps the pill's shadow from clipping.
                .padding(.horizontal, 16)
                .padding(.vertical, 4)
            }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { tabsWidth = $0 }
            .onAppear { proxy.scrollTo(current, anchor: .center) }
            .onChange(of: tabsWidth) { old, new in
                if old == 0, new > 0 { proxy.scrollTo(current, anchor: .center) }
            }
            .onChange(of: current) {
                withAnimation(.snappy) { proxy.scrollTo(current, anchor: .center) }
            }
            .onChange(of: holders) {
                proxy.scrollTo(current, anchor: .center)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sessions-tab")
    }

    private func tabButton(_ title: Text, _ value: String, current: String, id: String) -> some View {
        let on = current == value
        return Button {
            tab = value
        } label: {
            title
                .font(.body.weight(.semibold))
                .foregroundStyle(on ? .primary : .secondary)
                .lineLimit(1)
                .fixedSize()
                .padding(.horizontal, 14)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background {
                    if on {
                        Capsule().fill(Palette.surface)
                            .shadow(color: .black.opacity(0.12), radius: 3, y: 1)
                            .matchedGeometryEffect(id: "tab", in: tabHighlight)
                    }
                }
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier(id)
    }

    struct Sections {
        var waiting: [SessionInfo] = []
        var unread: [SessionInfo] = []
        var working: [SessionInfo] = []
        var others: [SessionInfo] = []

        var isEmpty: Bool { waiting.isEmpty && unread.isEmpty && working.isEmpty && others.isEmpty }
    }

    /// Keep SessionList's newest-first order within each section. Only quiet sessions
    /// age out of Recent, and a search looks everywhere. Read the status once per row
    /// so a turn settling during the pass cannot put its session in two sections.
    static func sections(_ shown: [SessionInfo], recent: Bool, searching: Bool,
                         status: (SessionInfo) -> Status, unread: (SessionInfo) -> Bool,
                         now: Int64 = Int64(Date().timeIntervalSince1970 * 1000)) -> Sections {
        var out = Sections()
        for s in shown {
            switch status(s) {
            case .blocked: out.waiting.append(s)
            case .working: out.working.append(s)
            default:
                if recent && !searching && s.sortMs <= now - 86_400_000 { continue }
                if unread(s) { out.unread.append(s) } else { out.others.append(s) }
            }
        }
        return out
    }

    /// How many of a group's sessions show before "N more".
    fileprivate static let latest = 3

    private var folded: Set<String> {
        get { Set(foldedRaw.split(separator: "\n").map(String.init)) }
        nonmutating set { foldedRaw = newValue.sorted().joined(separator: "\n") }
    }

    private var unfolded: Set<String> {
        get { Set(expandedRaw.split(separator: "\n").map(String.init)) }
        nonmutating set { expandedRaw = newValue.sorted().joined(separator: "\n") }
    }

    private func cards(_ g: Group) -> [SessionInfo] {
        if !query.isEmpty { return g.sessions }
        if folded.contains(g.key) { return [] }
        return unfolded.contains(g.key) ? g.sessions : Array(g.sessions.prefix(Self.latest))
    }

    private func visibleRows(_ sections: Sections, recent: Bool, groups: [Group], old: [SessionInfo], in current: String) -> [SessionPositions.Row] {
        var result = sections.waiting.map { SessionPositions.Row($0, in: "top:waiting") }
        result += sections.unread.map { SessionPositions.Row($0, in: "top:unread") }
        result += sections.working.map { SessionPositions.Row($0, in: "top:working") }
        if recent { result += sections.others.map { SessionPositions.Row($0, in: "top:others") } }
        for group in groups {
            result.append(.group(group.key))
            result += cards(group).map { SessionPositions.Row($0, in: group.key) }
        }
        if !old.isEmpty {
            let key = olderKey(current)
            result.append(.group(key))
            if unfolded.contains(key) { result += old.map { SessionPositions.Row($0, in: key) } }
        }
        return result
    }

    /// Where a session is, for a card outside its group: its space, or its folder.
    private func place(_ s: SessionInfo) -> String {
        s.group.isEmpty ? Format.folder(s.cwd) : s.group
    }

    @ViewBuilder fileprivate func top(_ title: LocalizedStringKey, _ list: [SessionInfo], key: String) -> some View {
        if !list.isEmpty {
            Section {
                ForEach(list, id: \.id) { row($0, place: place($0), in: key) }
            } header: {
                header(Text(title))
                    .padding(.top, 6)
                    .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
                    .listRowInsets(EdgeInsets(top: 0, leading: 16, bottom: 2, trailing: 16))
            }
        }
    }

    @ViewBuilder fileprivate func group(_ g: Group) -> some View {
        let searching = !query.isEmpty
        let isFolded = folded.contains(g.key) && !searching
        let visible = cards(g)
        Section {
            if !isFolded {
                ForEach(visible, id: \.id) { s in
                    // A space can hold several folders: the card names its own.
                    let folder = Format.folder(s.cwd)
                    row(s, place: !g.byFolder && folder.caseInsensitiveCompare(g.name) != .orderedSame ? folder : nil, in: g.key)
                }
                if visible.count < g.sessions.count {
                    Button {
                        withAnimation(.snappy) { _ = unfolded.insert(g.key) }
                    } label: {
                        Text("\(g.sessions.count - visible.count) more")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(Palette.accent)
                            .padding(.leading, 4)
                            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .listRowInsets(EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 16))
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                    .accessibilityIdentifier("more-sessions")
                }
            }
        } header: {
            foldHeader(Text(verbatim: g.name), count: g.sessions.count, folded: isFolded) {
                if isFolded { folded.remove(g.key) } else {
                    folded.insert(g.key)
                    unfolded.remove(g.key)
                }
            }
            .disabled(searching)
            .contextMenu {
                Button {
                    creating = NewSessionView.Preset(folder: g.sessions.first?.cwd, space: g.space, holder: g.sessions.first?.backend, host: HostID.split(g.sessions.first?.id ?? "").host)
                } label: { Label("New session here", systemImage: "plus") }
            }
            .accessibilityIdentifier("project")
            .sessionAnchor(.group(g.key))
        }
    }

    /// Sessions nobody touched for days, folded until asked for.
    @ViewBuilder fileprivate func older(_ list: [SessionInfo], in current: String) -> some View {
        let key = olderKey(current)
        let open = unfolded.contains(key)
        Section {
            if open {
                ForEach(list, id: \.id) { row($0, place: place($0), in: key) }
            }
        } header: {
            foldHeader(Text("Inactive"), count: list.count, folded: !open) {
                if open { unfolded.remove(key) } else { _ = unfolded.insert(key) }
            }
            .accessibilityIdentifier("older")
            .sessionAnchor(.group(key))
        }
    }

    private func olderKey(_ current: String) -> String { (model.isDemo ? "demo/" : "") + "\(current)/older" }

    /// A section's header that folds it: its name, how many it holds, the chevron.
    fileprivate func foldHeader(_ title: Text, count: Int, folded: Bool, toggle: @escaping () -> Void) -> some View {
        Button {
            withAnimation(.snappy, toggle)
        } label: {
            HStack(spacing: 8) {
                header(title)
                Spacer(minLength: 8)
                Text(verbatim: "\(count)")
                    .font(.footnote.monospacedDigit())
                    .foregroundStyle(.secondary)
                Image(systemName: "chevron.down")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .rotationEffect(.degrees(folded ? -90 : 0))
            }
            .padding(.trailing, 4)
            .padding(.top, 6)
            .frame(minHeight: 36)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .listRowInsets(EdgeInsets(top: 0, leading: 16, bottom: 2, trailing: 16))
        .accessibilityValue(Text(folded ? "Collapsed" : "Expanded"))
    }

    fileprivate func header(_ title: Text) -> some View {
        title
            .font(.subheadline.weight(.semibold))
            // Explicit: a list header tints .primary down to grey.
            .foregroundStyle(Color.primary)
            .textCase(nil)
            .lineLimit(1)
            .padding(.leading, 4)
    }

    /// The hosts above the list, when there is more than the Mac: all of them, or one.
    @ViewBuilder fileprivate var hostRow: some View {
        if !model.extras.isEmpty {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    hostChip(String(localized: "All computers"), tag: "", online: nil)
                    if model.ticket != nil { hostChip(model.primaryName, tag: "mac", online: model.reachesMac) }
                    ForEach(model.extras) { h in hostChip(h.name, tag: h.host, online: model.reaches(host: h.host)) }
                }
                .padding(.horizontal, 16)
            }
            .padding(.bottom, 6)
            .accessibilityIdentifier("host-filter")
        }
    }

    private func hostChip(_ name: String, tag: String, online: Bool?) -> some View {
        let on = chosenHost == tag
        return Button { withAnimation(.snappy) { hostFilter = tag } } label: {
            HStack(spacing: 6) {
                if let online {
                    Circle()
                        .fill(online ? Palette.added : Color.secondary.opacity(0.5))
                        .frame(width: 7, height: 7)
                        .accessibilityHidden(true)
                }
                Text(verbatim: name)
                    .font(.subheadline.weight(on ? .semibold : .regular))
                    .lineLimit(1)
            }
            .padding(.horizontal, 12)
            .frame(minHeight: 34)
            .background(Capsule().fill(on ? Palette.accent.opacity(0.22) : Color.secondary.opacity(0.12)))
            .overlay(Capsule().strokeBorder(on ? Palette.accent : .clear, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier("host-chip")
    }

    /// The connection the list's status and retry controls operate on.
    fileprivate var activeConnection: Connection {
        if chosenHost != "", chosenHost != "mac", let extra = model.extras.first(where: { $0.host == chosenHost }) {
            return extra.connection
        }
        if model.ticket == nil, let first = model.extras.first { return first.connection }
        return model.connection
    }

    /// The chosen computer stopped answering (never while unpaired, where the core has stopped,
    /// and not during the initial 12 s backoff before `macLost` latches).
    fileprivate var showsOfflineCard: Bool {
        !model.unpaired && !activeConnection.unpaired && link == .lost
    }

    fileprivate var chosenHost: String {
        if hostFilter == "mac", model.ticket != nil, !model.extras.isEmpty { return "mac" }
        if model.extras.contains(where: { $0.host == hostFilter }) { return hostFilter }
        return ""
    }

    /// The name of the host picked above the list (nil: all of them).
    fileprivate var chosenHostName: String? {
        switch chosenHost {
        case "": nil
        case "mac": model.primaryName
        case let h: model.extras.first { $0.host == h }?.name
        }
    }

    /// The session is on the host the row above the list picked.
    fileprivate func onChosenHost(_ s: SessionInfo) -> Bool {
        switch chosenHost {
        case "": true
        case "mac": HostID.split(s.id).host == nil
        case let h: HostID.split(s.id).host == h
        }
    }

    fileprivate func row(_ s: SessionInfo, place: String?, in group: String) -> some View {
        // Asked of the Mac: offered only while it answers.
        let live = model.reaches(s.id)
        return SessionCard(session: s, unread: model.isUnread(s), place: place)
            // A link drawn under the card: a visible one would add List's chevron.
            .overlay { NavigationLink(value: s.id) { EmptyView() }.opacity(0).accessibilityHidden(true) }
            .listRowInsets(EdgeInsets(top: 5, leading: 16, bottom: 5, trailing: 16))
            .listRowSeparator(.hidden)
            .listRowBackground(Color.clear)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
            // VoiceOver opens it itself: the hidden link is not something it can activate.
            .accessibilityAction { model.path.append(s.id) }
            .accessibilityActions {
                if live {
                    Button("Rename") { rename(s) }
                    Button("Close session") { closing = s }
                }
            }
            .accessibilityIdentifier("session-row")
            .modifier(TestID(id: s.id))
            .sessionAnchor(.init(s, in: group))
            .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                Button { closing = s } label: { Label("Close", systemImage: "xmark") }
                    .tint(Palette.danger)
                    .disabled(!live)
                Button { rename(s) } label: { Label("Rename", systemImage: "pencil") }
                    .tint(Palette.fill)
                    .disabled(!live)
            }
            .contextMenu {
                Button { rename(s) } label: { Label("Rename", systemImage: "pencil") }
                    .disabled(!live)
                Button(role: .destructive) { closing = s } label: { Label("Close session", systemImage: "xmark") }
                    .disabled(!live)
            }
            // On the row, not the list: iOS 26 shows the dialog next to the view that owns it.
            .confirmationDialog(Text(verbatim: Format.title(s.title)),
                                isPresented: Binding(get: { closing?.id == s.id },
                                                     set: { if !$0, closing?.id == s.id { closing = nil } }),
                                titleVisibility: .visible) {
                Button("Close session", role: .destructive) {
                    closing = nil
                    Task {
                        do { try await model.close(s.id) } catch { failure = Failure("Couldn't close the session", error) }
                    }
                }
            }
    }

    private func rename(_ s: SessionInfo) {
        newName = Format.title(s.title)
        renaming = SessionToRename(id: s.id, title: newName)
    }
}

/// A session in the list: its card says what it is; one sign at the edge says how it stands
/// (the waiting cat: waiting for you; the reading cat: working; the dozing cat: a reply to read).
struct SessionCard: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    let session: SessionInfo
    var unread = false
    /// Where it is (its space or folder) when the section around it does not say.
    var place: String?

    var body: some View {
        let big = typeSize.isAccessibilitySize
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                if unread {
                    Circle().fill(Palette.accent).frame(width: 9, height: 9)
                        .accessibilityLabel(Text("Unread"))
                        .accessibilityIdentifier("unread")
                }
                Text(verbatim: Format.title(session.title))
                    .font(.body.weight(unread ? .bold : .semibold))
                    .foregroundStyle(.primary)
                    .lineLimit(big ? 4 : 2)
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if !big { age }
            }
            HStack(spacing: 6) {
                if waiting {
                    Text("Waiting for an answer")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(Palette.attention)
                        .lineLimit(1)
                        .layoutPriority(1)
                    Text(verbatim: "·").font(.footnote)
                }
                Text(verbatim: [place, Format.agent(session.agent)].compactMap { $0 }.joined(separator: " · "))
                    .font(.footnote)
                    .lineLimit(big ? 2 : 1)
                if big { Text(verbatim: "·").font(.footnote); age }
                Spacer(minLength: 8)
                // Without the Mac the status is only the last one known.
                StatusSign(status: model.steadyStatus(session), stale: model.lost(session.id), unread: unread,
                           phase: Self.phase(session.id))
                    .opacity(model.lost(session.id) ? 0.35 : 1)
                    .saturation(model.lost(session.id) ? 0 : 1)
            }
            .foregroundStyle(.secondary)
        }
        .padding(.vertical, 14)
        .padding(.horizontal, 16)
        .frame(maxWidth: .infinity, minHeight: 70, alignment: .leading)
        // Waiting for you: the one warm card in the list (the tint under the words, the edge over).
        .background(waiting ? Palette.attention.opacity(0.10) : .clear, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .background(Palette.surface, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .overlay {
            if waiting {
                RoundedRectangle(cornerRadius: Radius.card, style: .continuous)
                    .strokeBorder(Palette.attention.opacity(0.8), lineWidth: 1.5)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
        }
        .contentShape(RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
    }

    /// The same for a session every launch, spread over 0…1.
    static func phase(_ id: String) -> Double {
        Double(id.utf8.reduce(UInt32(2166136261)) { ($0 ^ UInt32($1)) &* 16777619 } % 1000) / 1000
    }

    /// A question for you, and the Mac still there to take the answer.
    private var waiting: Bool { model.steadyStatus(session) == .blocked && !model.lost(session.id) }

    private var age: some View {
        TimelineView(.periodic(from: .now, by: 30)) { ctx in
            Text(verbatim: Format.age(session.sortMs, now: ctx.date))
                .font(.footnote.monospacedDigit())
                .foregroundStyle(Color.secondary)
                .lineLimit(1)
                .fixedSize()
        }
    }
}

/// One sign per state, the same in the list and on the lock screen.
struct StatusSign: View {
    let status: Status
    /// Only what the Mac last said: the cat does not read on.
    var stale = false
    /// Done, with a reply you have not read: the cat that waited dozes off. Read, the card has
    /// no cat.
    var unread = false
    /// Where its dozing starts, so cats side by side don't nod in step.
    var phase = 0.0

    var body: some View {
        switch status {
        case .blocked:
            CatImage(cat: .waiting, size: 48, label: Text("Waiting for you"))
        case .working:
            MovingCat(moment: .reading, size: 48, still: stale, label: Text("Working"))
        case .idle, .unknown:
            if unread {
                MovingCat(moment: .dozing, size: 48, still: stale, phase: phase, label: Text("Finished"))
            }
        }
    }
}

/// Tabs in one row: equal widths when every label fits comfortably, stretched proportionally
/// when their natural widths fit, or natural widths for horizontal scrolling when they overflow.
struct TabRowLayout: Layout {
    var spacing: CGFloat = 4
    var minTotalWidth: CGFloat = 0

    static func widths(natural: [CGFloat], available: CGFloat, spacing: CGFloat) -> [CGFloat] {
        guard !natural.isEmpty else { return [] }
        let gaps = spacing * CGFloat(max(0, natural.count - 1))
        let total = natural.reduce(0, +) + gaps
        guard available > total else { return natural }
        let equal = (available - gaps) / CGFloat(natural.count)
        if (natural.max() ?? 0) <= equal {
            return Array(repeating: equal, count: natural.count)
        }
        let extra = (available - total) / CGFloat(natural.count)
        return natural.map { $0 + extra }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard !subviews.isEmpty else { return .zero }
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        let natural = sizes.map { max(44, $0.width) }
        let widths = Self.widths(natural: natural, available: minTotalWidth, spacing: spacing)
        let gaps = spacing * CGFloat(max(0, widths.count - 1))
        let totalWidth = widths.reduce(0, +) + gaps
        let height = sizes.map(\.height).max() ?? 44
        return CGSize(width: totalWidth, height: max(44, height))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard !subviews.isEmpty else { return }
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        let natural = sizes.map { max(44, $0.width) }
        let widths = Self.widths(natural: natural, available: minTotalWidth, spacing: spacing)
        var x = bounds.minX
        for (subview, width) in zip(subviews, widths) {
            subview.place(
                at: CGPoint(x: x, y: bounds.midY),
                anchor: .leading,
                proposal: ProposedViewSize(width: width, height: bounds.height)
            )
            x += width + spacing
        }
    }
}

/// UI tests tell sessions with the same title apart by their id.
private struct TestID: ViewModifier {
    let id: String
    func body(content: Content) -> some View {
        #if DEBUG
        if ProcessInfo.processInfo.environment["MAU_TICKET"] != nil {
            content.accessibilityValue(Text(verbatim: id))
        } else {
            content
        }
        #else
        content
        #endif
    }
}
