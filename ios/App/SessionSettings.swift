import SwiftUI

/// The session's settings: its whole title, Claude's mode, the model, and the context. One
/// way to choose (the segmented control), and the sheet stays open while you change things.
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
    /// What Codex and Oh My Pi offer on the session's computer.
    @State private var offered: [AgentModel] = []

    private static let models = ["fable", "opus", "sonnet", "haiku"]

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
                        Meter(title: Text("Context"), used: c, note: nil)
                        if agent == "claude" || agent == "codex" {
                            Button("Compact") { model.send("/compact", to: store) }
                        }
                    }
                }
                if agent == "claude" {
                    Section {
                        Picker(selection: Binding(get: { store.meta?.mode ?? "default" }, set: setMode)) {
                            ForEach(ClaudeMode.allCases) { m in Text(m.title).tag(m.rawValue) }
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
                    Section {
                        Picker(selection: Binding(get: { askedModel ?? currentModel ?? "" }, set: setModel)) {
                            ForEach(Self.models, id: \.self) { m in Text(verbatim: m.capitalized).tag(m) }
                        } label: { EmptyView() }
                        .pickerStyle(.segmented)
                        .accessibilityIdentifier("model")
                    } header: {
                        HStack {
                            Text("Model")
                            if askedModel != nil { Loader(size: 12) }
                        }
                    }
                    Section { effort }
                }
                if agent == "codex" || agent == "omp" {
                    // Codex takes `/model` only between turns.
                    Section {
                        if !offered.isEmpty {
                            NavigationLink {
                                ModelList(models: offered, selection: Binding(get: { askedModel ?? offeredModel ?? "" }, set: switchModel), withDefault: false)
                            } label: {
                                LabeledContent("Model", value: offered.first { $0.id == (askedModel ?? offeredModel) }?.name ?? store.meta?.model ?? "")
                            }
                            .disabled(store.status == .working)
                            .accessibilityIdentifier("model")
                        }
                        effort.disabled(store.status == .working)
                    } footer: {
                        if store.status == .working { Text("The model and effort can be changed once the agent is done.") }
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
            .onChange(of: currentModel) { _, now in if now == askedModel { askedModel = nil } }
            .onChange(of: offeredModel) { _, now in if now == askedModel { askedModel = nil } }
            .task {
                guard agent == "codex" || agent == "omp" else { return }
                offered = await model.agentModels(for: store.id).filter { $0.agent == agent && Self.plain($0.id) }
            }
        }
    }

    /// "opus" for "Opus 5.5", "fable" for "Fable 5.2".
    private var currentModel: String? {
        let m = store.meta?.model?.lowercased() ?? ""
        return Self.models.first { m.hasPrefix($0) }
    }

    private func setModel(_ m: String) {
        guard m != currentModel else { return }
        askedModel = m
        model.send("/model \(m)", to: store)
        Task {
            try? await Task.sleep(for: .seconds(8))
            askedModel = nil
        }
    }

    /// How hard the agent thinks, from the next turn on.
    private var effort: some View {
        Menu {
            ForEach(["low", "medium", "high", "max"], id: \.self) { e in
                Button(LocalizedStringKey(e.capitalized)) { model.send(Self.effortCommand(agent, e), to: store) }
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

    /// Codex sets it through `/model` (the model stays as it is), Claude and Oh My Pi have
    /// `/effort`.
    static func effortCommand(_ agent: String, _ level: String) -> String {
        agent == "codex" ? "/model --reasoning=\(level)" : "/effort \(level)"
    }

    private var offeredModel: String? { Self.running(store.meta?.model, in: offered) }

    /// The offered model the agent runs, by the name the header shows. Codex names its slug;
    /// of Oh My Pi's selector the host keeps the last part ("deepseek-v4.1-flash" for
    /// "openrouter/deepseek/deepseek-v4.1-flash"), a Claude model's in Claude's words
    /// ("Opus 5.5" for "anthropic/claude-opus-5-5").
    static func running(_ shown: String?, in models: [AgentModel]) -> String? {
        guard let shown, !shown.isEmpty else { return nil }
        let last = { (id: String) in String(id.split(separator: "/").last ?? Substring(id)) }
        return (models.first { $0.id == shown } ?? models.first { last($0.id) == shown || pretty(last($0.id)) == shown })?.id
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

    /// Both take a model by name in the middle of a session: Codex's `/model` (without one it
    /// opens a menu), Oh My Pi's `/switch` (its `/model` always opens the menu). The agent
    /// reports the new model with its next reply; until then the sheet shows the one asked for.
    private func switchModel(_ id: String) {
        guard !id.isEmpty, id != (askedModel ?? offeredModel) else { return }
        askedModel = id
        model.send(agent == "omp" ? "/switch \(id)" : "/model \(id)", to: store)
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
