import Foundation

/// Which computer a session is on. The first computer paired (the primary) keeps its sessions'
/// ids as they come ("tmux:%12"): its drafts, chats and notifications from before stay. A
/// session on another computer carries that computer's id in front of its own,
/// "~<16 hex>~tmux:%12", so everything keyed by a session id (stores, drafts, notifications,
/// the watch) tells the two apart without knowing about computers.
enum HostID {
    /// `id` on the computer `host` (16 hex of its endpoint id); nil: the primary.
    static func qualify(_ id: String, host: String?) -> String {
        guard let host else { return id }
        return "~\(host)~\(id)"
    }

    /// The computer a qualified id names (nil: the primary) and the id as that computer knows it.
    static func split(_ id: String) -> (host: String?, id: String) {
        guard id.hasPrefix("~") else { return (nil, id) }
        let rest = id.dropFirst()
        guard let cut = rest.firstIndex(of: "~") else { return (nil, id) }
        let host = rest[..<cut]
        guard host.count == 16, host.allSatisfy(\.isHexDigit) else { return (nil, id) }
        return (String(host), String(rest[rest.index(after: cut)...]))
    }

    /// The 16 hex digits a computer goes by here, from its endpoint id (64 hex) or a ticket.
    static func short(_ mac: String) -> String {
        String(mac.prefix(16)).lowercased()
    }
}
