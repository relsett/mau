import Foundation
import Observation
import SwiftUI

/// The relays this phone knows: ours (unless taken out of the list) and the person's own. A host
/// listens on one of them; the core looks for a host on the others when it is not on the one
/// its ticket names (another phone moved it). Kept in the keychain: the tokens are secrets.
@Observable @MainActor
final class RelayList {
    static let shared = RelayList()

    /// The person's own relays, in the order added.
    private(set) var own: [Relay] = []
    /// Ours taken out of the list: no host is looked for there, nor moved there.
    private(set) var hidesOurs = false

    /// Our relay's address.
    let ours = defaultRelayUrl()

    /// The keychain item it is kept in; nil: kept nowhere (tests).
    private let account: String?
    /// The keychain answered. Until it does (locked after a restart) the list is not changed,
    /// so nothing is saved over what it holds.
    private var loaded = false
    /// The list changed: running links look for their hosts on it too.
    @ObservationIgnored var onChange: ([Relay]) -> Void = { _ in }

    init(account: String? = "relays") {
        self.account = account
        loaded = load()
    }

    /// Reads the list; false if the keychain did not answer.
    private func load() -> Bool {
        guard let account else { return true }
        let text: String?
        do { text = try Keychain.read(account) } catch { return false }
        if let data = text?.data(using: .utf8), let saved = try? JSONDecoder().decode(Saved.self, from: data) {
            own = saved.own.map { Relay(url: $0.url, token: $0.token) }
            hidesOurs = saved.hidesOurs
        }
        return true
    }

    /// Whether the list is read, reading it now if the keychain did not answer before.
    @discardableResult
    func ready() -> Bool {
        if !loaded {
            loaded = load()
            if loaded { onChange(all) }
        }
        return loaded
    }

    /// Every relay in the list, ours first.
    var all: [Relay] { (hidesOurs ? [] : [Relay(url: ours, token: nil)]) + own }

    func isOurs(_ url: String) -> Bool { url == ours }

    /// Adds `relay` (the same address again replaces its token). False if it is not a relay
    /// address.
    @discardableResult
    func add(_ relay: Relay) -> Bool {
        guard ready(), let url = normalizeRelayUrl(url: relay.url) else { return false }
        if isOurs(url) {
            hidesOurs = false
        } else {
            let token = relay.token?.trimmingCharacters(in: .whitespacesAndNewlines)
            let r = Relay(url: url, token: token?.isEmpty == false ? token : nil)
            if let i = own.firstIndex(where: { $0.url == url }) { own[i] = r } else { own.append(r) }
        }
        changed()
        return true
    }

    func remove(_ url: String) {
        guard ready() else { return }
        if isOurs(url) { hidesOurs = true } else { own.removeAll { $0.url == url } }
        changed()
    }

    /// The relay at `url` as listed (with its token), if it is.
    func relay(_ url: String) -> Relay? { all.first { $0.url == url } }

    /// What to call a relay: ours by name, others by their host (and port).
    func name(_ url: String) -> String {
        if isOurs(url) { return String(localized: "Mau relay") }
        guard let u = URL(string: url), let host = u.host() else { return url }
        return u.port.map { "\(host):\($0)" } ?? host
    }

    private struct Saved: Codable {
        struct Entry: Codable {
            var url: String
            var token: String?
        }

        var own: [Entry]
        var hidesOurs: Bool
    }

    private func save() {
        guard let account else { return }
        let saved = Saved(own: own.map { .init(url: $0.url, token: $0.token) }, hidesOurs: hidesOurs)
        guard let data = try? JSONEncoder().encode(saved), let text = String(data: data, encoding: .utf8) else { return }
        Keychain.write(text, for: account)
    }

    private func changed() {
        save()
        onChange(all)
    }
}

/// The relay tokens of hosts' codes. A code names its host's relay and, for a relay that asks
/// for one, its token: a secret, so a code is kept (in the defaults) without it, and the token
/// here in the keychain, by relay address. A scanned code's relay is used for that host only: it
/// does not join the list (a code from anyone would otherwise send every host's link there).
@MainActor
enum TicketTokens {
    /// The keychain item: relay address → token; nil in tests.
    static var account: String? = "ticket-tokens"

    /// `ticket` without its token, the token kept in the keychain. Nil if the keychain did not
    /// take it: then the ticket stays as it is.
    static func stripped(_ ticket: String) -> String? {
        guard let relay = ticketRelay(ticket: ticket) else { return ticket }
        guard let token = relay.token, !token.isEmpty else { return ticket }
        guard var tokens = try? read() else { return nil }
        if tokens[relay.url] != token {
            tokens[relay.url] = token
            guard write(tokens) else { return nil }
        }
        return ticketWithRelay(ticket: ticket, relay: Relay(url: relay.url, token: nil))
    }

    /// `ticket` with its relay's token again: the one kept for it, or the relay list's. As it
    /// is when it has one, or none is known. Throws if the keychain does not answer.
    static func completed(_ ticket: String) throws -> String {
        guard let relay = ticketRelay(ticket: ticket), relay.token?.isEmpty ?? true else { return ticket }
        let token = try read()[relay.url] ?? RelayList.shared.relay(relay.url)?.token
        guard let token else { return ticket }
        return ticketWithRelay(ticket: ticket, relay: Relay(url: relay.url, token: token)) ?? ticket
    }

    /// Drops the tokens of relays none of `tickets` names (hosts forgotten).
    static func prune(keeping tickets: [String]) {
        let used = Set(tickets.compactMap { ticketRelay(ticket: $0)?.url })
        guard let tokens = try? read() else { return }
        let left = tokens.filter { used.contains($0.key) }
        if left.count != tokens.count { write(left) }
    }

    /// For tests: what is kept without a keychain.
    private static var memory: [String: String] = [:]

    private static func read() throws -> [String: String] {
        guard let account else { return memory }
        guard let text = try Keychain.read(account), let data = text.data(using: .utf8) else { return [:] }
        return (try? JSONDecoder().decode([String: String].self, from: data)) ?? [:]
    }

    @discardableResult
    private static func write(_ tokens: [String: String]) -> Bool {
        guard let account else {
            memory = tokens
            return true
        }
        guard let data = try? JSONEncoder().encode(tokens), let text = String(data: data, encoding: .utf8) else { return false }
        return Keychain.write(text, for: account)
    }
}

/// Settings → Relays: the list, adding and removing relays, and which relay each host is on.
struct RelaysView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    /// Pushed in Settings: Done closes Settings' sheet.
    var done: (() -> Void)?
    private let list = RelayList.shared
    @State private var adding = false
    @State private var moving: Move?
    /// The host being moved now, by its tag.
    @State private var busy: String?
    @State private var failure: Failure?

    /// A host and the relay it would move to (nil: ours).
    struct Move: Identifiable {
        let host: HostRef
        let url: String
        var id: String { host.id + url }
    }

    var body: some View {
        SheetOrPage(page: done != nil) {
            List {
                Section {
                    ForEach(list.all, id: \.url) { r in
                        relayRow(r)
                    }
                    .onDelete { offsets in
                        let urls = offsets.map { list.all[$0].url }
                        for url in urls { list.remove(url) }
                    }
                    Button { adding = true } label: {
                        Label("Add relay", systemImage: "plus")
                    }
                    .accessibilityIdentifier("add-relay")
                    if list.hidesOurs {
                        Button { list.add(Relay(url: list.ours, token: nil)) } label: {
                            Label("Add Mau relay", systemImage: "arrow.uturn.backward")
                        }
                        .accessibilityIdentifier("restore-mau-relay")
                    }
                }
                if !list.hidesOurs { RelayLicenseSection(demo: model.isDemo) }
                if !model.hostRefs.isEmpty {
                    Section {
                        ForEach(model.hostRefs) { h in hostRow(h) }
                    } header: {
                        Text("Computers")
                    }
                }
            }
            .navigationTitle("Relays")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { if let done { done() } else { dismiss() } }
                }
            }
            .sheet(isPresented: $adding) { AddRelayView() }
            .task { if model.usesOurRelay { await RelayLicense.shared.refresh(now: true) } }
            .confirmationDialog(Text("Move \(moving?.host.name ?? "") to \(moving.map { list.name($0.url) } ?? "")?"),
                                isPresented: Binding(get: { moving != nil }, set: { if !$0 { moving = nil } }),
                                titleVisibility: .visible, presenting: moving) { m in
                Button("Move") { move(m) }
            } message: { _ in
                Text("Its other phones may need its code again.")
            }
            .failureAlert($failure)
        }
    }

    private func relayRow(_ r: Relay) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: list.name(r.url))
            if !list.isOurs(r.url) {
                Text(verbatim: r.url)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("relay-row")
    }

    private func hostRow(_ h: HostRef) -> some View {
        let current = h.relay ?? list.ours
        // The list, and where the host is now even if that relay has left it.
        let choices = list.all.map(\.url) + (list.relay(current) == nil ? [current] : [])
        return HStack {
            Text(verbatim: h.name)
                .lineLimit(1)
            Spacer()
            if busy == h.id {
                ProgressView()
            } else {
                Picker(selection: Binding(get: { current }, set: { url in
                    if url != current { moving = Move(host: h, url: url) }
                })) {
                    ForEach(choices, id: \.self) { url in Text(verbatim: list.name(url)).tag(url) }
                } label: {
                    EmptyView()
                }
                .pickerStyle(.menu)
                // An address on one line: the host's name gives way first.
                .fixedSize()
                .disabled(busy != nil)
                // By host: "relay-picker-" for the primary.
                .accessibilityIdentifier("relay-picker-\(h.id)")
            }
        }
    }

    private func move(_ m: Move) {
        busy = m.host.id
        let relay = list.isOurs(m.url) ? nil : (list.relay(m.url) ?? Relay(url: m.url, token: nil))
        Task {
            defer { busy = nil }
            // The phone follows the host there: it has to get in too.
            guard await checkRelay(relay: relay ?? Relay(url: list.ours, token: nil)) == .ok else {
                failure = Failure("Couldn't switch the relay", RelayUnreachable())
                return
            }
            do {
                try await model.moveHost(m.host.id, to: relay)
            } catch {
                failure = Failure("Couldn't switch the relay", error)
            }
        }
    }
}

/// A relay to add: its address and token, checked from this phone before it joins the list.
struct AddRelayView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var url = ""
    @State private var token = ""
    @State private var checking = false
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("relay.example.com", text: $url)
                        .keyboardType(.URL)
                        .textContentType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .accessibilityIdentifier("relay-url")
                    SecureField("Token (optional)", text: $token)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .accessibilityIdentifier("relay-token")
                } footer: {
                    if let problem {
                        Text(verbatim: problem)
                            .foregroundStyle(.red)
                            .accessibilityIdentifier("relay-problem")
                    }
                }
            }
            .navigationTitle("Add relay")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    if checking {
                        ProgressView()
                    } else {
                        Button("Add") { check() }
                            .disabled(url.trimmingCharacters(in: .whitespaces).isEmpty)
                            .accessibilityIdentifier("relay-add")
                    }
                }
            }
            .interactiveDismissDisabled(checking)
        }
    }

    private static var badAddress: String {
        String(localized: "Not a relay address.")
    }

    private func check() {
        let t = token.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let address = normalizeRelayUrl(url: url) else {
            problem = Self.badAddress
            return
        }
        let relay = Relay(url: address, token: t.isEmpty ? nil : t)
        problem = nil
        checking = true
        Task {
            let found = await checkRelay(relay: relay)
            checking = false
            switch found {
            case .ok:
                RelayList.shared.add(relay)
                dismiss()
            case .badAddress:
                problem = Self.badAddress
            case .noAnswer:
                problem = String(localized: "The relay refused. Check the address and token.")
            }
        }
    }
}

/// This phone can't get into the relay a host would move to.
struct RelayUnreachable: LocalizedError {
    var errorDescription: String? {
        String(localized: "This phone can't reach that relay. Check its address and token.")
    }
}

/// A host for the relay screen: the primary (`id` "") or another one (its 16 hex digits).
struct HostRef: Identifiable {
    let id: String
    let name: String
    /// The relay its ticket names; nil: ours.
    let relay: String?
}
