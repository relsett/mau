import SwiftUI
import UIKit

/// The first launch, before pairing: what Mau is, the host to install, the code to scan. Three
/// pages, one action each. From Settings (`inSheet`) it only shows, and closes.
struct GuideView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    var inSheet = false
    @State private var page = 0
    @State private var copied = false

    static let installCommand = "curl --proto '=https' --tlsv1.2 -fsSL https://github.com/relsett/mau/releases/latest/download/install.sh | sh"
    private static let pages = 3

    var body: some View {
        VStack(spacing: 0) {
            ZStack {
                dots
                HStack {
                    Spacer()
                    if inSheet {
                        Button("Close") { dismiss() }
                            .accessibilityIdentifier("guide-close")
                    } else {
                        Button("Skip") { model.closeGuide() }
                            .accessibilityIdentifier("guide-skip")
                    }
                }
            }
            .frame(minHeight: 44)
            Group {
                switch page {
                case 0: agents
                case 1: install
                default: scan
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding(.horizontal, 24)
        .padding(.top, 8)
        .padding(.bottom, 16)
        .background(Palette.page)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("guide")
    }

    private var dots: some View {
        HStack(spacing: 8) {
            ForEach(0..<Self.pages, id: \.self) { i in
                Capsule()
                    .fill(i == page ? Palette.accent : Color.primary.opacity(i < page ? 0.35 : 0.15))
                    .frame(width: i == page ? 22 : 6, height: 6)
            }
        }
        .animation(.snappy, value: page)
        .accessibilityHidden(true)
    }

    // MARK: Pages

    private var agents: some View {
        screen(title: "Pick up where you left off",
               line: "Answer the coding agents on your computer from your phone. Run them the way you always do.") {
            CatImage(cat: .hello, size: 170)
        } actions: {
            primary("Continue", id: "guide-next") { next() }
            demo
        }
    }

    private var install: some View {
        // The line leads into the command: here the picture comes after the words.
        screen(title: "Install Mau on your computer", line: "Paste this into a terminal:", pictureFirst: false) {
            VStack(spacing: 14) {
                Text(verbatim: Self.installCommand)
                    .font(.footnote.monospaced())
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                    .background(Palette.surface, in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                    .accessibilityIdentifier("guide-command")
                HStack(spacing: 12) {
                    Button {
                        UIPasteboard.general.string = Self.installCommand
                        withAnimation(.snappy) { copied = true }
                    } label: {
                        Label("Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                            .lineLimit(1)
                            .minimumScaleFactor(0.75)
                            .frame(maxWidth: .infinity, minHeight: 36)
                    }
                    .accessibilityIdentifier("guide-copy")
                    // AirDrop or a message to the computer the command is for.
                    ShareLink(item: Self.installCommand) {
                        Label("Send to computer", systemImage: "square.and.arrow.up")
                            .lineLimit(1)
                            .minimumScaleFactor(0.75)
                            .frame(maxWidth: .infinity, minHeight: 36)
                    }
                    .accessibilityIdentifier("guide-share")
                }
                .buttonStyle(.bordered)
                .tint(Palette.accent)
            }
        } actions: {
            primary("Continue", id: "guide-next") { next() }
            quiet
        }
    }

    private var scan: some View {
        screen(title: "Scan the code", line: "When the install finishes, your computer shows a QR code.") {
            symbol("qrcode.viewfinder")
        } actions: {
            if inSheet {
                primary("Done", id: "guide-done") { dismiss() }
                quiet
            } else {
                primary("Scan QR code", id: "guide-scan") { model.closeGuide(scan: true) }
                demo
            }
        }
    }

    // MARK: Parts

    /// The demo, a look without a computer: on the first page too, for App Review.
    @ViewBuilder private var demo: some View {
        if inSheet {
            quiet
        } else {
            Button {
                model.closeGuide()
                model.startDemo()
            } label: {
                Text("Try the demo").frame(minHeight: 44)
            }
            .accessibilityIdentifier("guide-demo")
        }
    }

    /// The room a quiet link takes, so the pages' buttons stay in one place.
    private var quiet: some View {
        Color.clear.frame(height: 44)
    }

    private func next() {
        withAnimation(.snappy) { page = min(page + 1, Self.pages - 1) }
    }

    private func symbol(_ name: String) -> some View {
        Image(systemName: name)
            .font(.system(size: 88, weight: .light))
            .symbolRenderingMode(.hierarchical)
            .foregroundStyle(Palette.accent)
            .accessibilityHidden(true)
    }

    private func primary(_ title: LocalizedStringKey, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.title3)
                .frame(maxWidth: .infinity, minHeight: 56)
        }
        .glassButton(prominent: true)
        .accessibilityIdentifier(id)
    }

    private func screen<Visual: View, Actions: View>(title: LocalizedStringKey, line: LocalizedStringKey,
                                                     pictureFirst: Bool = true,
                                                     @ViewBuilder visual: () -> Visual,
                                                     @ViewBuilder actions: () -> Actions) -> some View {
        VStack(spacing: 0) {
            Spacer(minLength: 16)
            if pictureFirst {
                // One height for every page's picture: the titles stay in one place.
                visual()
                    .frame(height: 170)
                Spacer(minLength: 16).frame(maxHeight: 40)
            }
            Text(title)
                .font(.title.bold())
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            Text(line)
                .font(.body)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 8)
            if !pictureFirst {
                visual()
                    .padding(.top, 24)
            }
            Spacer(minLength: 16)
            VStack(spacing: 4) { actions() }
        }
    }
}
