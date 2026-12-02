import Foundation

/// What holds the sessions on a computer (`SessionInfo.backend`): Herdr, the Codex app, tmux.
/// Each has its own tab in the list, grouped the way it groups them itself. Their names and
/// order are the computers' (`Catalog`).
enum Holders {
    /// Its name on a tab and in Settings.
    @MainActor static func name(_ holder: String) -> String { Catalog.shared.holderName(holder) }

    /// The holders these sessions are in, in the tabs' order.
    @MainActor static func present(_ sessions: [SessionInfo]) -> [String] {
        present(sessions, order: Catalog.shared.holderOrder)
    }

    /// The same in `order`; a holder not in it comes after them, by name.
    static func present(_ sessions: [SessionInfo], order: [String]) -> [String] {
        let found = Set(sessions.map(\.backend))
        return order.filter(found.contains) + found.subtracting(order).sorted()
    }

    /// The holders hidden in Settings (`hiddenHolders`, one per line).
    static func hidden(_ raw: String) -> Set<String> {
        Set(raw.split(separator: "\n").map(String.init))
    }

    /// The holders the list leaves out of these: none when that would be all of them (one
    /// hidden while another ran, and now the only one there), so the list is never empty
    /// for it.
    static func hiding(_ raw: String, of sessions: [SessionInfo]) -> Set<String> {
        let hidden = hidden(raw)
        return Set(sessions.map(\.backend)).allSatisfy(hidden.contains) ? [] : hidden
    }

    static func raw(_ hidden: Set<String>) -> String {
        hidden.sorted().joined(separator: "\n")
    }
}
