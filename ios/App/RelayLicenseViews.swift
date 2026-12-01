import StoreKit
import SwiftUI

/// How to run a relay of one's own: free for good.
let ownRelayGuide = URL(string: "https://github.com/relsett/mau#your-own-relay")!

/// What the person has with our relay, in a few words.
func relayStandingText(_ phase: RelayLicense.Phase) -> String? {
    switch phase {
    case .unknown: nil
    case .licensed: String(localized: "Bought")
    case .notStarted: String(localized: "Free for 14 days")
    case .trial(let days): String(localized: "Free trial: \(days) days left")
    case .lastDay: String(localized: "Your free trial ends today")
    case .over: String(localized: "Your free trial is over")
    }
}

/// The relay screen's part about our relay: where the phone stands, the purchase, and the free
/// way (a relay of one's own) next to it, always.
struct RelayLicenseSection: View {
    /// The demo: no host has met our relay, so the trial has not started.
    var demo = false
    private let license = RelayLicense.shared
    @State private var failure: Failure?
    @State private var nothingToRestore = false

    var body: some View {
        Section {
            if let text = relayStandingText(Self.shown(license.phase, demo: demo)) {
                Text(verbatim: text)
                    .accessibilityIdentifier("relay-standing")
            }
            if license.phase != .licensed {
                BuyButton(failure: $failure)
                Button("Restore purchase") { restore() }
                    .disabled(license.busy)
                    .accessibilityIdentifier("relay-restore")
                Link(destination: ownRelayGuide) {
                    Label("Use your own relay for free", systemImage: "server.rack")
                }
                .accessibilityIdentifier("relay-own-guide")
            }
        } header: {
            Text("Mau relay")
        } footer: {
            // What the purchase is (App Review): one time, and the free way.
            Text("Our relay is free for 14 days, then a one-time purchase. Your own relay is always free.")
        }
        .failureAlert($failure)
        .alert("Nothing to restore", isPresented: $nothingToRestore) {
            Button("OK", role: .cancel) {}
        } message: {
            Text("No purchase on this Apple Account.")
        }
        .task { await license.loadProduct() }
    }

    /// Where the screen says the phone stands.
    static func shown(_ phase: RelayLicense.Phase, demo: Bool) -> RelayLicense.Phase {
        phase == .unknown && demo ? .notStarted : phase
    }

    private func restore() {
        Task {
            do {
                if try await !license.restore() { nothingToRestore = true }
            } catch {
                failure = Failure("Couldn't restore", error)
            }
        }
    }
}

/// "Buy Mau relay — <price>": buys the license.
private struct BuyButton: View {
    @Binding var failure: Failure?
    private let license = RelayLicense.shared

    var body: some View {
        Button {
            Task {
                do { _ = try await license.buy() } catch { failure = Failure("Couldn't buy", error) }
            }
        } label: {
            HStack {
                Text("Buy Mau relay")
                Spacer()
                if license.busy {
                    ProgressView()
                } else if let price = license.displayPrice {
                    Text(verbatim: price)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .disabled(license.busy)
        .accessibilityIdentifier("relay-buy")
    }
}

/// Once the trial is over and the relay keeps the phone out (or from the last day's line):
/// the three ways on, the free one first.
struct RelayOfferView: View {
    /// It showed (it was asked for once the trial was over: once a launch).
    var shown: () -> Void = {}
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    private let license = RelayLicense.shared
    @State private var failure: Failure?
    @State private var nothingToRestore = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    Group {
                        if license.phase == .over {
                            Text("Your free trial is over")
                        } else {
                            Text("Your free trial ends today")
                        }
                    }
                    .font(.title2.bold())
                    Text("Mau is still free. Choose how to connect:")
                        .foregroundStyle(.secondary)
                    option(title: "Your own relay", detail: "It's free and runs on any server with iroh-relay.",
                           action: String(localized: "Set up"), id: "offer-own") {
                        openURL(ownRelayGuide)
                    }
                    option(title: "Mau relay", detail: "One purchase, all your devices.",
                           action: license.displayPrice.map { String(localized: "Buy for \($0)") } ?? String(localized: "Buy"),
                           id: "offer-buy") {
                        Task {
                            do {
                                if try await license.buy() { dismiss() }
                            } catch {
                                failure = Failure("Couldn't buy", error)
                            }
                        }
                    }
                    Button("Restore purchase") {
                        Task {
                            do {
                                if try await license.restore() { dismiss() } else { nothingToRestore = true }
                            } catch {
                                failure = Failure("Couldn't restore", error)
                            }
                        }
                    }
                    .accessibilityIdentifier("offer-restore")
                    .disabled(license.busy)
                }
                .padding()
            }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Not now") { dismiss() }
                        .accessibilityIdentifier("offer-later")
                }
            }
            .failureAlert($failure)
            .alert("Nothing to restore", isPresented: $nothingToRestore) {
                Button("OK", role: .cancel) {}
            } message: {
                Text("No purchase on this Apple Account.")
            }
            .task { await license.loadProduct() }
        }
        .onAppear(perform: shown)
        .accessibilityIdentifier("relay-offer")
    }

    private func option(title: LocalizedStringKey, detail: LocalizedStringKey, action: String, id: String, run: @escaping () -> Void) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.headline)
            Text(detail).foregroundStyle(.secondary)
            Button(action: run) {
                if license.busy && id == "offer-buy" { ProgressView() } else { Text(verbatim: action) }
            }
            .buttonStyle(.borderedProminent)
            .tint(Palette.fill)
            .disabled(license.busy)
            .accessibilityIdentifier(id)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding()
        .background(.fill.tertiary, in: .rect(cornerRadius: 16))
    }
}

/// The trial's last day: one quiet line above the list, closed for good with ×.
struct RelayTrialBanner: View {
    let open: () -> Void
    let close: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            Button(action: open) {
                Text("Your free trial ends today")
                    .font(.subheadline)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("trial-banner")
            Button(action: close) {
                Image(systemName: "xmark")
                    .frame(minWidth: 44, minHeight: 44)
            }
            .accessibilityLabel("Close")
            .accessibilityIdentifier("trial-banner-close")
        }
        .padding(.leading)
        .background(.bar)
    }
}
