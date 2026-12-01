import AVFoundation
import SwiftUI
import VisionKit

/// The scanner sheet: the camera when it can be had, else why not (with the way to Settings
/// when the camera was turned down), the code pasted instead, and always a way out.
struct QRScanSheet: View {
    let onCode: (String) -> Void
    /// A code pasted (copied on the computer), in place of a scan.
    var onPaste: ((String) -> Void)?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    @State private var problem: Problem?
    @State private var ready = false

    enum Problem: Equatable {
        case denied
        case unsupported
        case failed(String)
    }

    var body: some View {
        NavigationStack {
            Group {
                if let problem {
                    view(problem)
                } else if ready {
                    QRScanner(onCode: onCode) { message in problem = .failed(message) }
                        .ignoresSafeArea()
                } else {
                    Loader(size: 26)
                }
            }
            .navigationTitle("Scan the code")
            .navigationBarTitleDisplayMode(.inline)
            .safeAreaInset(edge: .bottom) {
                if let onPaste {
                    // The system's own Paste button: it pastes without asking each time (the
                    // code comes from the Mac's clipboard), and works when pasting was once denied.
                    PasteButton(payloadType: String.self) { strings in
                        Task { @MainActor in onPaste(strings.first ?? "") }
                    }
                    .buttonBorderShape(.capsule)
                    .controlSize(.large)
                    .labelStyle(.titleAndIcon)
                    .tint(Palette.fill)
                    .padding(.bottom, 12)
                    .accessibilityIdentifier("paste-code")
                }
            }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { dismiss() }
                        .accessibilityIdentifier("scanner-close")
                }
            }
        }
        .task { await check() }
    }

    private func check() async {
        guard DataScannerViewController.isSupported else { return problem = .unsupported }
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .notDetermined:
            guard await AVCaptureDevice.requestAccess(for: .video) else { return problem = .denied }
        case .denied, .restricted:
            return problem = .denied
        default:
            break
        }
        // Granted, yet not available: restricted by Screen Time, or the camera is in use.
        guard DataScannerViewController.isAvailable else { return problem = .failed(String(localized: "Camera unavailable.")) }
        ready = true
    }

    @ViewBuilder private func view(_ problem: Problem) -> some View {
        switch problem {
        case .denied:
            ContentUnavailableView {
                Label("No camera access", systemImage: "camera.fill")
            } description: {
                Text("Allow the camera in Settings.")
            } actions: {
                Button("Open Settings") {
                    if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
                }
                .buttonStyle(.borderedProminent)
                .tint(Palette.fill)
                .accessibilityIdentifier("open-settings")
            }
        case .unsupported:
            ContentUnavailableView {
                Label("This iPhone can't scan codes", systemImage: "qrcode")
            } description: {
                Text("Paste the code instead.")
            }
        case .failed(let message):
            ContentUnavailableView {
                Label("The camera didn't start", systemImage: "exclamationmark.triangle")
            } description: {
                Text(verbatim: message)
            } actions: {
                Button("Try again") {
                    self.problem = nil
                    ready = false
                    Task { await check() }
                }
                .buttonStyle(.borderedProminent)
                .tint(Palette.fill)
            }
        }
    }
}

/// Live QR scanner (VisionKit). Calls `onCode` once with the first QR payload it sees.
struct QRScanner: UIViewControllerRepresentable {
    let onCode: (String) -> Void
    /// The scanner would not start.
    var onError: (String) -> Void = { _ in }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let vc = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])],
            qualityLevel: .balanced,
            isHighlightingEnabled: true
        )
        vc.delegate = context.coordinator
        do {
            try vc.startScanning()
        } catch {
            let message = error.localizedDescription
            // Not while SwiftUI builds this view.
            DispatchQueue.main.async { onError(message) }
        }
        return vc
    }

    func updateUIViewController(_ vc: DataScannerViewController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(onCode: onCode) }

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let onCode: (String) -> Void
        private var done = false
        init(onCode: @escaping (String) -> Void) { self.onCode = onCode }

        func dataScanner(_ scanner: DataScannerViewController, didAdd items: [RecognizedItem], allItems: [RecognizedItem]) {
            guard !done else { return }
            for case let .barcode(code) in items {
                if let payload = code.payloadStringValue {
                    done = true
                    scanner.stopScanning()
                    onCode(payload)
                    return
                }
            }
        }
    }
}
