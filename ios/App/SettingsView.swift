import SwiftUI

/// A screen that is a sheet of its own, or a page pushed in Settings (which has the stack).
struct SheetOrPage<Content: View>: View {
    let page: Bool
    @ViewBuilder let content: Content

    var body: some View {
        if page { content } else { NavigationStack { content } }
    }
}

/// Settings, from the gear over the sessions: everything that needs no quick access, as an
/// iOS settings list. `closeThen` closes the sheet, then does what could not be done over it
/// (the pairing sheet for a new computer).
struct SettingsView: View {
    @Environment(AppModel.self) private var model
    let closeThen: (@escaping () -> Void) -> Void
    @State private var share: ShareFile?
    @State private var showGuide = false
    /// Holders whose sessions the list leaves out (`Holders`).
    @AppStorage("hiddenHolders") private var hiddenRaw = ""

    var body: some View {
        NavigationStack {
            List {
                if let leave = model.leaveDemo {
                    Section {
                        Button("Leave the demo") { closeThen(leave) }
                            .accessibilityIdentifier("settings-leave-demo")
                    }
                }
                Section("Connection") {
                    if model.leaveDemo == nil {
                        NavigationLink {
                            HostsSettings(close: close, addHost: { closeThen { model.addingHost = true } })
                        } label: {
                            Label("Computers", systemImage: "laptopcomputer")
                        }
                        .accessibilityIdentifier("menu-hosts")
                    }
                    NavigationLink {
                        RelaysView(done: close)
                    } label: {
                        Label("Relays", systemImage: "antenna.radiowaves.left.and.right")
                    }
                    .accessibilityIdentifier("menu-relays")
                }
                // Only when the sessions are in more than one (hiding the only one hides all), or
                // one is still hidden from when there were more.
                let holders = Holders.present(model.sessions)
                if holders.count > 1 || holders.contains(where: Holders.hidden(hiddenRaw).contains) {
                    Section("Sessions") {
                        ForEach(holders, id: \.self) { h in
                            Toggle(Holders.name(h), isOn: shows(h))
                                .disabled(isLastShown(h, of: holders))
                                .accessibilityIdentifier("holder-\(h)")
                        }
                    }
                }
                Section {
                    NavigationLink {
                        VoiceSettingsView(done: close)
                    } label: {
                        Label("Voice", systemImage: "waveform")
                    }
                    .accessibilityIdentifier("menu-voice")
                }
                Section("Privacy") {
                    Toggle(isOn: Binding(get: { Telemetry.shared.isEnabled }, set: { Telemetry.shared.isEnabled = $0 })) {
                        Label("Share anonymous statistics", systemImage: "chart.bar")
                    }
                    .accessibilityIdentifier("menu-statistics")
                    Link(destination: privacyPolicyURL) {
                        row("Privacy policy", "hand.raised")
                    }
                    .accessibilityIdentifier("menu-privacy")
                }
                Section("Help") {
                    Button { showGuide = true } label: {
                        row("How it works", "questionmark.circle")
                    }
                    .accessibilityIdentifier("menu-guide")
                    Button { Task { share = ShareFile(url: await model.logFile()) } } label: {
                        row("Send log", "square.and.arrow.up")
                    }
                    .accessibilityIdentifier("menu-log")
                    Toggle(isOn: Binding(get: { model.verboseLog }, set: { model.verboseLog = $0 })) {
                        Label("Verbose log", systemImage: "ladybug")
                    }
                }
                Section("About") {
                    NavigationLink {
                        LicensesView(done: close)
                    } label: {
                        Label("Licenses", systemImage: "doc.text")
                    }
                    .accessibilityIdentifier("menu-licenses")
                    LabeledContent {
                        Text(verbatim: Self.version)
                    } label: {
                        Label("Version", systemImage: "info.circle")
                    }
                }
            }
            .listStyle(.insetGrouped)
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { close() }
                        .accessibilityIdentifier("settings-done")
                }
            }
            .sheet(item: $share) { ActivityView(items: [$0.url]) }
            .sheet(isPresented: $showGuide) { GuideView(inSheet: true) }
        }
        .accessibilityIdentifier("settings")
    }

    private func close() { closeThen {} }

    private func shows(_ holder: String) -> Binding<Bool> {
        Binding(get: { !Holders.hidden(hiddenRaw).contains(holder) }, set: { on in
            var hidden = Holders.hidden(hiddenRaw)
            if on { hidden.remove(holder) } else { hidden.insert(holder) }
            hiddenRaw = Holders.raw(hidden)
        })
    }

    /// The one holder still shown can't be hidden: the list would be empty.
    private func isLastShown(_ holder: String, of holders: [String]) -> Bool {
        let hidden = Holders.hidden(hiddenRaw)
        return !hidden.contains(holder) && holders.filter { !hidden.contains($0) }.count == 1
    }

    /// A row that does something: its words like the rows that open a page, the icon tinted.
    private func row(_ title: LocalizedStringKey, _ icon: String) -> some View {
        Label {
            Text(title).foregroundStyle(Color.primary)
        } icon: {
            Image(systemName: icon)
        }
    }

    /// "1.4 (52)": the version and the build.
    static var version: String {
        let info = Bundle.main.infoDictionary
        let short = info?["CFBundleShortVersionString"] as? String ?? "?"
        let build = info?["CFBundleVersion"] as? String ?? "?"
        return "\(short) (\(build))"
    }
}

/// Settings → Computers: the one paired first and each one added, each a page to rename or
/// forget it, and adding one.
struct HostsSettings: View {
    @Environment(AppModel.self) private var model
    let close: () -> Void
    let addHost: () -> Void

    var body: some View {
        List {
            Section {
                if model.ticket != nil {
                    NavigationLink {
                        HostPage(host: nil, close: close)
                    } label: {
                        Label(model.primaryName, systemImage: model.reachesMac ? "laptopcomputer" : "bolt.horizontal.circle")
                    }
                }
                ForEach(model.extras) { h in
                    NavigationLink {
                        HostPage(host: h, close: close)
                    } label: {
                        Label(h.name, systemImage: model.reaches(host: h.host) ? "server.rack" : "bolt.horizontal.circle")
                    }
                }
            }
            Section {
                Button(action: addHost) {
                    Label("Add computer", systemImage: "plus")
                }
                .accessibilityIdentifier("add-host")
            }
        }
        .navigationTitle("Computers")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button("Done", action: close)
            }
        }
    }
}

/// One computer: rename it, or forget it. `host` nil: the one paired first.
private struct HostPage: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let host: ExtraHost?
    let close: () -> Void
    @State private var renaming = false
    @State private var forgetting = false
    @State private var name = ""

    private var title: String { host?.name ?? model.primaryName }

    var body: some View {
        List {
            Section {
                Button("Rename") {
                    name = title
                    renaming = true
                }
            }
            Section {
                Button("Forget this computer", role: .destructive) { forgetting = true }
                    .accessibilityIdentifier("forget-host")
            }
        }
        .navigationTitle(Text(verbatim: title))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button("Done", action: close)
            }
        }
        .confirmationDialog(host == nil ? Text("Forget this computer?") : Text("Forget \(title)?"),
                            isPresented: $forgetting, titleVisibility: .visible) {
            Button("Forget", role: .destructive) {
                if let host {
                    model.forgetHost(host)
                    dismiss()
                } else {
                    model.forget()
                }
            }
        } message: {
            if host != nil { Text("Its sessions keep running there.") }
        }
        .alert("Computer name", isPresented: $renaming) {
            TextField("Name", text: $name)
                .accessibilityIdentifier("host-name-field")
            Button("Cancel", role: .cancel) {}
            Button("Save") {
                if let host { model.renameHost(host, to: name) } else { model.renamePrimary(to: name) }
            }
        }
    }
}
