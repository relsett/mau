import SwiftUI
import UIKit

struct RootView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        #if DEBUG
        if ProcessInfo.processInfo.environment["MAU_DEMO_LIVE_VIEW"] == "watch" {
            // The Smart Stack's sizes: the smallest watch and the Ultra.
            let now = Date().timeIntervalSince1970
            let rows: [MauAttributes.Row] = [
                .init(id: "1", title: "Fix flaky login test on CI", status: "blocked", detail: "Do you want to proceed?", since: now - 40),
                .init(id: "2", title: "Migrate the settings screen to the new design system", status: "working", detail: nil, since: now - 312),
                .init(id: "3", title: "Release notes", status: "working", detail: nil, since: now - 900),
            ]
            VStack(spacing: 20) {
                ForEach([CGSize(width: 162, height: 69.5), CGSize(width: 205, height: 89.5)], id: \.width) { size in
                    LiveWatch(rows: rows)
                        .padding(8)
                        .frame(width: size.width, height: size.height)
                        .background(Color(white: 0.16), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
                }
                LiveWatch(rows: [rows[2]]).padding(8).frame(width: 205, height: 89.5)
                    .background(Color(white: 0.16), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
                LiveWatch(rows: [.init(id: "4", title: "Release notes", status: "done", detail: nil, since: now - 900)]).padding(8).frame(width: 205, height: 89.5)
                    .background(Color(white: 0.16), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            }
            .scaleEffect(1.6)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.black)
            .environment(\.colorScheme, .dark)
        } else if ProcessInfo.processInfo.environment["MAU_DEMO_LIVE_VIEW"] == "1" {
            let now = Date().timeIntervalSince1970
            ZStack {
                LinearGradient(colors: [.indigo, .black], startPoint: .top, endPoint: .bottom).ignoresSafeArea()
                LiveLockScreen(rows: [
                    .init(id: "1", title: "Fix flaky login test on CI", status: "blocked", detail: "Do you want to proceed?", since: now - 40),
                    .init(id: "2", title: "Migrate the settings screen to the new design system", status: "working", detail: nil, since: now - 312),
                    .init(id: "3", title: "Release notes", status: "done", detail: nil, since: now - 900),
                ], usage: [
                    .init(agent: "claude", label: "5h", used: 34), .init(agent: "claude", label: "7d", used: 61),
                    .init(agent: "codex", label: "5h", used: 12), .init(agent: "codex", label: "7d", used: 88),
                ])
                .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
                .padding()
            }
            .environment(\.colorScheme, .dark)
        } else { main }
        #else
        main
        #endif
    }

    private var main: some View {
        workspace
            // The Live Activity: mau://session/<id> opens that session (not over the demo).
            .onOpenURL { url in
                guard model.demo == nil, let id = LiveLink.session(in: url) else { return }
                model.open(id, from: .live)
            }
    }

    @ViewBuilder private var workspace: some View {
        if let demo = model.demo {
            Workspace().environment(demo)
        } else if model.showingGuide {
            GuideView()
        } else if (model.ticket == nil && model.extras.isEmpty) || model.repairing {
            PairingView()
        } else {
            @Bindable var model = model
            Workspace()
                .sheet(isPresented: $model.addingHost) { PairingView() }
        }
    }
}

/// The sessions and what opens over them, for the paired Mac or the demo.
private struct Workspace: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        NavigationStack(path: $model.path) {
            SessionsView()
                .navigationDestination(for: String.self) { id in
                    if let workspace = WorkspacePage.ref(id) {
                        SessionsView(workspace: workspace)
                    } else if id.contains("#") {
                        SubagentView(id: id).id(id)
                    } else {
                        SessionView(id: id).id(id)
                    }
                }
        }
        .sheet(isPresented: $model.showVoiceSettings) { VoiceSettingsView() }
    }
}

/// The ways to pair, and the demo for a look without a computer. The guide before it says what Mau
/// is and what it needs.
struct PairingView: View {
    @Environment(AppModel.self) private var model
    @State private var scanning = false

    /// The list's host filter (SessionsView): "Show sessions" picks the host just added.
    @AppStorage("hostFilter") private var hostFilter = ""

    var body: some View {
        if model.addingHost, let name = model.connectedHost {
            connected(name)
        } else {
            pairing
        }
    }

    /// A host just added let the phone in: said plainly, with the way to its sessions.
    private func connected(_ name: String) -> some View {
        VStack(spacing: 18) {
            Spacer()
            Image(systemName: "checkmark.circle.fill")
                .font(.system(size: 72))
                .foregroundStyle(Palette.added)
                .accessibilityHidden(true)
            Text("Connected to \(name)")
                .font(.title.bold())
                .multilineTextAlignment(.center)
            Spacer()
            Button {
                if let h = model.extras.first(where: { $0.name == name }) { hostFilter = h.host }
                model.cancelAdding()
            } label: {
                Text("Show sessions")
                    .frame(maxWidth: .infinity, minHeight: 56)
            }
            .glassButton(prominent: true)
            .accessibilityIdentifier("show-host-sessions")
            Button("Done") { model.cancelAdding() }
                .frame(minHeight: 44)
                .accessibilityIdentifier("host-connected-done")
        }
        .padding(24)
        .accessibilityIdentifier("host-connected")
    }

    /// Only before the trial starts: a phone in its trial, licensed or past it (adding a
    /// computer, scanning again) has nothing to learn here.
    static func saysTrial(_ phase: RelayLicense.Phase) -> Bool {
        phase == .unknown || phase == .notStarted
    }

    /// Our relay's trial, before it starts: how long, what happens after it, and the price
    /// where the App Store gives it.
    private var trialNote: Text {
        if let price = RelayLicense.shared.displayPrice {
            Text("Mau connects through our relay, free for 14 days. After that, it stops connecting until you pay \(price) once or set up your own relay, which is free.")
        } else {
            Text("Mau connects through our relay, free for 14 days. After that, it stops connecting until you make a one-time purchase or set up your own relay, which is free.")
        }
    }

    private var pairing: some View {
        GeometryReader { g in
            ScrollView {
                VStack(spacing: 16) {
                    Spacer(minLength: 24)
                    CatImage(cat: .hello, size: 140)
                    if model.addingHost {
                        Text("Add computer")
                            .font(.largeTitle.bold())
                        // Adding a host skips the guide: the one command it needs.
                        Text("Run “mau-host pair” on it and scan the code.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        Text(verbatim: "Mau")
                            .font(.headline)
                            .foregroundStyle(.secondary)
                        Text("Connect to your computer")
                            .font(.title.bold())
                            .multilineTextAlignment(.center)
                    }
                    Spacer(minLength: 24)
                    // One button: pasting the code is in the scanner, next to the camera.
                    Button { scanning = true } label: {
                        Label("Scan QR code", systemImage: "qrcode.viewfinder")
                            .frame(maxWidth: .infinity, minHeight: 56)
                    }
                    .glassButton(prominent: true)
                    .accessibilityIdentifier("scan-qr")
                    #if DEBUG
                    // MAU_TEST_CODE: a code as if pasted (a test runner on the phone cannot
                    // write the clipboard).
                    if let code = ProcessInfo.processInfo.environment["MAU_TEST_CODE"] {
                        Button("Use the test code") { model.pair(code) }
                            .accessibilityIdentifier("test-code")
                    }
                    #endif
                    if let error = model.pairingError {
                        Text(verbatim: error)
                            .foregroundStyle(Palette.danger)
                            .font(.callout)
                            .multilineTextAlignment(.center)
                    }
                    if let name = model.connectingHost {
                        // Scanned: it says so until the host lets the phone in, or why not.
                        HStack(spacing: 10) {
                            ProgressView()
                            Text("Connecting to \(name)…")
                        }
                        .font(.callout)
                        .accessibilityIdentifier("connecting-host")
                    }
                    if model.repairing || model.addingHost {
                        Button("Cancel") {
                            model.repairing = false
                            if model.addingHost { model.cancelAdding() }
                        }
                        .frame(minHeight: 44)
                        .accessibilityIdentifier("pairing-cancel")
                    } else {
                        Button { model.startDemo() } label: {
                            Text("Try the demo")
                                .frame(minHeight: 44)
                        }
                        .accessibilityIdentifier("try-demo")
                    }
                    // Said before the first connection starts the trial (App Review): how long,
                    // what happens after it, and the price once StoreKit gives it. 14 days is
                    // push/license.go's trialLength.
                    if Self.saysTrial(RelayLicense.shared.phase) {
                        trialNote
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.top, 4)
                            .accessibilityIdentifier("relay-price-note")
                    }
                }
                .font(.title3)
                .padding(24)
                .frame(maxWidth: .infinity, minHeight: g.size.height)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        // The guide's last page: straight to the scanner.
        .onAppear {
            if model.scanOnPairing {
                model.scanOnPairing = false
                scanning = true
            }
        }
        // The price for the trial's line.
        .task { await RelayLicense.shared.loadProduct() }
        .sheet(isPresented: $scanning) {
            QRScanSheet(onCode: { code in
                scanning = false
                model.pair(code, via: .qr)
            }, onPaste: { code in
                scanning = false
                model.pair(code)
            })
        }
    }
}

/// How the link to the computer stands. Said only when it is not fine, and in place of something
/// (the subtitle, the line under a session's title), never over the chat.
enum LinkState: Equatable {
    case fine, connecting, updating, offline, lost
}

/// Keeps `shown` in step with the link, a moment late: a quick reconnect never flashes.
struct LinkWatch: ViewModifier {
    @Environment(AppModel.self) private var model
    /// The session on screen: "Updating…" until its first news after a (re)connect.
    var store: SessionStore?
    /// Explicit computer for the list (nil: the primary, or the first extra when none).
    var connection: Connection?
    @Binding var shown: LinkState

    private var now: LinkState {
        // The session's own computer; for the list, the chosen computer's.
        let link = store.map { model.link(of: $0.id) } ?? connection ?? model.connection
        if link.macLost { return .lost }
        return switch link.state {
        case .online:
            if let store {
                !store.fresh && !store.gone ? .updating : .fine
            } else {
                link === model.connection && !model.sessionsFresh ? .updating : .fine
            }
        case .connecting: .connecting
        case .offline, .unpaired: .offline
        }
    }

    func body(content: Content) -> some View {
        content.task(id: now) {
            let next = now
            if next != .fine && next != .lost && shown == .fine {
                try? await Task.sleep(for: .milliseconds(1200))
                if Task.isCancelled { return }
            }
            withAnimation(.snappy) { shown = next }
        }
    }
}

/// The link in a few words, with a spinner while it is on its way back.
struct LinkLabel: View {
    let state: LinkState

    var body: some View {
        HStack(spacing: 6) {
            switch state {
            case .fine: EmptyView()
            case .connecting: Loader(size: 11); Text("Connecting…")
            case .updating: Loader(size: 11); Text("Updating…")
            case .offline: Image(systemName: "wifi.slash"); Text("Offline")
            case .lost:
                Image(systemName: "wifi.exclamationmark").foregroundStyle(Palette.attention)
                Text("Can't reach the computer")
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(state == .lost ? "connection-lost" : "connection")
    }

    static func text(_ state: LinkState) -> Text? {
        switch state {
        case .fine: nil
        case .connecting: Text("Connecting…")
        case .updating: Text("Updating…")
        case .offline: Text("Offline")
        case .lost: Text("Can't reach the computer")
        }
    }
}

/// The link under the screen's title: the navigation subtitle on iOS 26, a line before it.
struct LinkSubtitle: ViewModifier {
    let state: LinkState

    func body(content: Content) -> some View {
        if #available(iOS 26, *) {
            // One structural branch so link transitions never tear down the content view.
            content.navigationSubtitle(LinkLabel.text(state) ?? Text(verbatim: ""))
        } else {
            content.safeAreaInset(edge: .top, spacing: 0) {
                if state != .fine {
                    LinkLabel(state: state)
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(.bar)
                }
            }
        }
    }
}

struct ShareFile: Identifiable {
    let url: URL
    var id: String { url.absoluteString }
}

struct ActivityView: UIViewControllerRepresentable {
    let items: [Any]
    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: items, applicationActivities: nil)
    }
    func updateUIViewController(_ vc: UIActivityViewController, context: Context) {}
}
