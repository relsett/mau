import Foundation
import Observation

/// What each computer says about its agents and the places its sessions run in
/// (`Request::Capabilities`), kept from the last time it said so. The agents' and holders'
/// names, the tabs' order, the models and what Session settings offers all come from here:
/// the app knows no agent or holder by name, so a new one needs only a new host.
@MainActor @Observable
final class Catalog {
    static let shared = Catalog()

    /// By computer: "" the primary, else its 16 hex digits (`HostID`).
    private(set) var byHost: [String: Capabilities] = [:]
    /// The demo's Mac, while the demo runs: it stands in for every computer and is never kept,
    /// so the real ones' come back as they were.
    var demo: Capabilities?
    private var hosts: [String: Capabilities] { demo.map { ["": $0] } ?? byHost }
    @ObservationIgnored private let defaults: UserDefaults
    private static let key = "capabilities"

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let kept = defaults.dictionary(forKey: Self.key) as? [String: String] ?? [:]
        byHost = kept.compactMapValues { capabilitiesFromJson(json: $0) }
    }

    func set(_ c: Capabilities, host: String?) {
        let h = host ?? ""
        guard byHost[h] != c else { return }
        byHost[h] = c
        defaults.set(byHost.mapValues { capabilitiesToJson(capabilities: $0) }, forKey: Self.key)
        keepNames()
    }

    /// The computer keeps what the phones have seen (`SessionInfo.seenMs` is what is read).
    func keepsSeen(on host: String?) -> Bool { hosts[host ?? ""]?.keepsSeen ?? false }

    /// A computer that is gone: its words go too.
    func forget(host: String) {
        guard byHost.removeValue(forKey: host) != nil else { return }
        defaults.set(byHost.mapValues { capabilitiesToJson(capabilities: $0) }, forKey: Self.key)
        keepNames()
    }

    /// The agents' names for the Live Activity.
    private func keepNames() {
        AgentNames.keep(Dictionary(all.flatMap(\.agents).map { ($0.id, word($0.name)) }, uniquingKeysWith: { a, _ in a }))
    }

    /// Every computer's, the primary's first.
    private var all: [Capabilities] {
        hosts.sorted { ($0.key.isEmpty ? "" : "1" + $0.key) < ($1.key.isEmpty ? "" : "1" + $1.key) }.map(\.value)
    }

    /// The agent as `host` knows it (nil: the primary), else as any computer does.
    func agent(_ id: String, on host: String?) -> AgentSpec? {
        hosts[host ?? ""]?.agents.first { $0.id == id } ?? all.lazy.compactMap { $0.agents.first { $0.id == id } }.first
    }

    /// The agents New Session can start on `host`, in its order.
    func starting(on host: String?) -> [AgentSpec] {
        (hosts[host ?? ""]?.agents ?? []).filter(\.starts)
    }

    /// What `key` says in the first of the phone's languages the computers have words in, else
    /// in English, else the key itself.
    func word(_ key: String) -> String {
        for lang in Self.languages {
            for c in all { if let w = c.words[lang]?[key] { return w } }
        }
        return key
    }

    /// The phone's languages, most preferred first ("ru" for "ru-RU"), then English.
    static var languages: [String] {
        Locale.preferredLanguages.map { Locale(identifier: $0).language.languageCode?.identifier ?? $0 } + ["en"]
    }

    func agentName(_ id: String) -> String {
        agent(id, on: nil).map { word($0.name) } ?? id
    }

    func holderName(_ id: String) -> String {
        all.lazy.compactMap { $0.holders.first { $0.id == id } }.first.map { word($0.name) } ?? id
    }

    /// The holders in the order of the list's tabs: the primary's, then the others' new ones.
    var holderOrder: [String] {
        var out: [String] = []
        for c in all { for h in c.holders where !out.contains(h.id) { out.append(h.id) } }
        return out
    }
}

extension AgentSpec {
    /// What is typed for `template` with `value` in its "{}".
    static func fill(_ template: String, _ value: String) -> String {
        template.replacingOccurrences(of: "{}", with: value)
    }
}
