import SwiftUI

/// Speech engine: Whisper on the phone or on the computer, or OpenRouter with your key.
struct VoiceSettingsView: View {
    @Environment(\.dismiss) private var dismiss
    /// Pushed in Settings: Done closes Settings' sheet.
    var done: (() -> Void)?
    @Bindable private var settings = VoiceSettings.shared
    private let whisper = LocalWhisper.shared
    /// OpenRouter chosen for the first time: asked before any take goes there.
    @State private var askingCloud = false

    /// The engine as the picker sets it: OpenRouter only once the person has agreed.
    private var engine: Binding<VoiceEngine> {
        Binding(get: { settings.engine }, set: { new in
            if new == .openRouter && !settings.openRouterAgreed { askingCloud = true } else { settings.engine = new }
        })
    }

    var body: some View {
        SheetOrPage(page: done != nil) {
            Form {
                Section {
                    Picker("Engine", selection: engine) {
                        Text("On iPhone").tag(VoiceEngine.local)
                        Text("On computer").tag(VoiceEngine.computer)
                        Text("OpenRouter").tag(VoiceEngine.openRouter)
                    }
                    .pickerStyle(.segmented)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets())
                    .accessibilityIdentifier("voice-engine")
                }
                switch settings.engine {
                case .local: local
                case .computer: EmptyView()
                case .openRouter: cloud
                }
                Section {
                    Toggle("Send right away", isOn: $settings.sendAtOnce)
                        .accessibilityIdentifier("voice-send-at-once")
                    Toggle("Keep recordings", isOn: $settings.keepRecordings)
                        .accessibilityIdentifier("voice-keep-recordings")
                }
            }
            .navigationTitle("Voice")
            .navigationBarTitleDisplayMode(.inline)
            .alert("Send recordings to OpenRouter?", isPresented: $askingCloud) {
                Button("Send to OpenRouter") {
                    settings.openRouterAgreed = true
                    settings.engine = .openRouter
                }
                .accessibilityIdentifier("voice-cloud-agree")
                Button("Cancel", role: .cancel) {}
                    .accessibilityIdentifier("voice-cloud-cancel")
            } message: {
                Text(Self.cloudDisclosure)
            }
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { if let done { done() } else { dismiss() } }
                        .accessibilityIdentifier("voice-done")
                }
            }
        }
    }

    @ViewBuilder private var local: some View {
        Section {
            HStack {
                Text(verbatim: "Whisper")
                Spacer()
                switch whisper.state {
                case .notDownloaded:
                    Button("Download · 630 MB") { whisper.prepare() }
                        .accessibilityIdentifier("voice-download")
                case .macFetching, .copying, .preparing:
                    Loader(size: 16)
                case .ready, .downloaded:
                    Image(systemName: "checkmark").foregroundStyle(Palette.added)
                case .failed:
                    Button("Resume") { whisper.prepare() }
                        .accessibilityIdentifier("voice-resume")
                }
            }
            status
            if whisper.isDownloaded && whisper.state != .preparing {
                Button("Remove model", role: .destructive) { whisper.remove() }
            }
        }
    }

    /// What is happening now, in numbers.
    @ViewBuilder private var status: some View {
        switch whisper.state {
        case .macFetching(let done, let total):
            progress(done, total, label: String(localized: "Your computer is downloading the model…"), speed: nil)
        case .copying(let done, let total):
            progress(done, total, label: String(localized: "Copying to your iPhone…"), speed: speed(done))
        case .preparing:
            if whisper.compiling {
                SpeechModelProgress()
            } else {
                Text("Preparing…")
                    .font(.footnote).foregroundStyle(.secondary)
            }
        case .failed(let message):
            Text(verbatim: message)
                .font(.footnote.monospaced())
                .foregroundStyle(Palette.danger)
                .textSelection(.enabled)
                .accessibilityIdentifier("voice-error")
        case .ready, .downloaded, .notDownloaded:
            EmptyView()
        }
    }

    private func progress(_ done: UInt64, _ total: UInt64, label: String, speed: String?) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            ProgressView(value: Double(done), total: Double(max(total, 1)))
            HStack {
                Text(verbatim: label)
                Spacer()
                Text(verbatim: "\(Self.mb(done)) / \(Self.mb(total))" + (speed.map { " · \($0)" } ?? ""))
                    .monospacedDigit()
            }
            .font(.footnote)
            .foregroundStyle(.secondary)
        }
        .accessibilityIdentifier("voice-progress")
    }

    private func speed(_ done: UInt64) -> String? {
        guard let (at, from) = whisper.copyStarted, done > from else { return nil }
        let seconds = Date().timeIntervalSince(at)
        guard seconds > 1 else { return nil }
        return String(format: "%.1f MB/s", Double(done - from) / seconds / 1_000_000)
    }

    private static func mb(_ bytes: UInt64) -> String { "\(bytes / 1_000_000) MB" }

    @ViewBuilder private var cloud: some View {
        Section {
            SecureField("API key", text: $settings.apiKey)
                .textContentType(.password)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .accessibilityIdentifier("voice-key")
            TextField("Model", text: $settings.model)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .font(.body.monospaced())
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                Text(Self.cloudDisclosure)
                    .accessibilityIdentifier("voice-cloud-note")
                Link("openrouter.ai/keys", destination: URL(string: "https://openrouter.ai/keys")!)
            }
        }
    }

    /// Where an OpenRouter take goes, said in the footer and before the first one.
    static let cloudDisclosure: LocalizedStringKey = "Recordings go to OpenRouter and the model's provider, under your key and their terms."
}
