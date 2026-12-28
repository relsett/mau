import SwiftUI

/// The session's settings: its whole title, the context, the agent's mode, the model and the
/// effort, as far as its computer says the agent has them (`AgentSpec`). One way to choose
/// each, and the sheet stays open while you change things.
struct SessionSettings: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let title: String
    let store: SessionStore
    let agent: String
    @State private var switching: String?
    @State private var failed: String?
    @State private var renaming: SessionToRename?
    @State private var newName = ""
    @State private var failure: Failure?
    /// A model asked for and not yet reported back by the agent.
    @State private var askedModel: String?

    /// A few short names fit a segmented control (Claude's "Opus"), others get a list of
    /// their own: how they fit the screen, not which agent it is.
    static func segmented(_ models: [AgentModel]) -> Bool {
        !models.isEmpty && models.count <= 4 && models.allSatisfy { $0.name.count <= 8 }
    }

    private var spec: AgentSpec? { Catalog.shared.agent(agent, on: HostID.split(store.id).host) }
    /// The models it can switch to mid-session.
    private var offered: [AgentModel] {
        guard let spec, spec.switchModel != nil else { return [] }
        return spec.models.filter { Self.plain($0.id) }
    }
    /// The model and effort wait for the end of the turn.
    private var waits: Bool { spec?.idleOnly == true && store.status == .working }
    private var efforts: [Named] { spec?.effortCommand == nil ? [] : spec?.efforts ?? [] }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Text(verbatim: title)
                        .font(.headline)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("full-title")
                    Button("Rename") {
                        newName = title
                        renaming = SessionToRename(id: store.id, title: title)
                    }
                        .disabled(store.id.contains("#") || !model.reaches(store.id))
                }
                if let c = store.meta?.contextPct {
                    Section {
                        Meter(title: Text("Context"), share: c, color: Usage.color(c), value: "\(Int(c.rounded()))%")
                        if let compact = spec?.compact {
                            Button("Compact") { model.send(compact, to: store) }
                        }
                    }
                }
                if let modes = spec?.modes, !modes.isEmpty {
                    Section {
                        Picker(selection: Binding(get: { store.meta?.mode ?? modes[0].id }, set: setMode)) {
                            ForEach(modes, id: \.id) { m in Text(verbatim: Catalog.shared.word(m.name)).tag(m.id) }
                        } label: { EmptyView() }
                        .pickerStyle(.segmented)
                        .disabled(switching != nil)
                        .accessibilityIdentifier("mode")
                    } header: {
                        HStack {
                            Text("Mode")
                            if switching != nil { Loader(size: 12) }
                        }
                    } footer: {
                        if let failed { Text(verbatim: failed).foregroundStyle(Palette.danger) }
                    }
                }
                if Self.segmented(offered) {
                    Section {
                        Picker(selection: Binding(get: { askedModel ?? running ?? "" }, set: switchModel)) {
                            ForEach(offered, id: \.id) { m in Text(verbatim: m.name).tag(m.id) }
                        } label: { EmptyView() }
                        .pickerStyle(.segmented)
                        .disabled(waits)
                        .accessibilityIdentifier("model")
                    } header: {
                        HStack {
                            Text("Model")
                            if askedModel != nil { Loader(size: 12) }
                        }
                    }
                }
                if (!offered.isEmpty && !Self.segmented(offered)) || !efforts.isEmpty {
                    Section {
                        if !offered.isEmpty && !Self.segmented(offered) {
                            NavigationLink {
                                ModelList(models: offered, selection: Binding(get: { askedModel ?? running ?? "" }, set: switchModel), withDefault: false)
                            } label: {
                                LabeledContent("Model", value: offered.first { $0.id == (askedModel ?? running) }?.name ?? store.meta?.model ?? "")
                            }
                            .disabled(waits)
                            .accessibilityIdentifier("model")
                        }
                        if !efforts.isEmpty { effort.disabled(waits) }
                    } footer: {
                        if waits { Text("The model and effort can be changed once the agent is done.") }
                    }
                }
            }
            .navigationTitle(Text(verbatim: store.meta?.model ?? Format.agent(agent)))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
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
            .onChange(of: running) { _, now in if now == askedModel { askedModel = nil } }
            // The models of the session's computer as they are now (Oh My Pi's change).
            .task { await model.refreshCapabilities(on: HostID.split(store.id).host) }
        }
    }

    /// How hard the agent thinks, from the next turn on.
    private var effort: some View {
        Menu {
            ForEach(efforts, id: \.id) { e in
                Button(Catalog.shared.word(e.name)) {
                    if let command = spec?.effortCommand { model.send(AgentSpec.fill(command, e.id), to: store) }
                }
            }
        } label: {
            HStack {
                Text("Effort").foregroundStyle(.primary)
                Spacer()
                Image(systemName: "chevron.up.chevron.down").font(.footnote).foregroundStyle(.secondary)
            }
        }
        .accessibilityIdentifier("effort")
    }

    /// The offered model the agent runs.
    private var running: String? { Self.running(store.meta?.model, in: offered) }

    /// The offered model the agent runs, by the name the header shows. Codex names its slug;
    /// of Oh My Pi's selector the host keeps the last part ("deepseek-v4.1-flash" for
    /// "openrouter/deepseek/deepseek-v4.1-flash"), a Claude model's in Claude's words
    /// ("Opus 5.5" for "anthropic/claude-opus-5-5", and for Claude Code's own "opus").
    static func running(_ shown: String?, in models: [AgentModel]) -> String? {
        guard let shown, !shown.isEmpty else { return nil }
        let last = { (id: String) in String(id.split(separator: "/").last ?? Substring(id)) }
        let lower = shown.lowercased()
        return (models.first { $0.id == shown }
            ?? models.first { last($0.id) == shown || pretty(last($0.id)) == shown }
            ?? models.first { lower.hasPrefix($0.id.lowercased() + " ") || lower == $0.id.lowercased() })?.id
    }

    /// The host's `pretty_model`: "claude-opus-5-5" is "Opus 5.5", other names stay.
    static func pretty(_ id: String) -> String {
        guard id.hasPrefix("claude-") else { return id }
        var parts = id.dropFirst("claude-".count).split(separator: "-", omittingEmptySubsequences: false)
            .filter { !($0.count == 8 && $0.allSatisfy(\.isASCII) && $0.allSatisfy(\.isNumber)) }
        guard !parts.isEmpty else { return id }
        let family = parts.removeFirst()
        let version = parts.prefix { $0.allSatisfy { $0.isASCII && $0.isNumber } }
        let name = String(family.prefix(1)).uppercased() + String(family.dropFirst())
        return version.isEmpty ? name : name + " " + version.joined(separator: ".")
    }

    /// A name that is only a name, as the host checks one to start with: it is typed into the
    /// agent's composer.
    static func plain(_ id: String) -> Bool {
        !id.isEmpty && !id.hasPrefix("-") && id.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "-._/~:".contains($0)) }
    }

    /// The agent reports the new model with its next reply (Claude Code at once); until then
    /// the sheet shows the one asked for.
    private func switchModel(_ id: String) {
        guard !id.isEmpty, id != (askedModel ?? running), let command = spec?.switchModel else { return }
        askedModel = id
        model.send(AgentSpec.fill(command, id), to: store)
        // One that changes it at once and has not after a while did not take it.
        guard spec?.idleOnly == false else { return }
        Task {
            try? await Task.sleep(for: .seconds(8))
            if askedModel == id { askedModel = nil }
        }
    }

    private func setMode(_ mode: String) {
        switching = mode
        failed = nil
        Task {
            do { try await model.setMode(mode, in: store) } catch { failed = error.userMessage }
            switching = nil
        }
    }
}
