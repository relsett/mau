import Foundation

/// A holder's workspace opened on a screen of its own. It travels in `AppModel.path` with the
/// sessions' ids, so it is a string that no session id can be.
enum WorkspacePage {
    struct Ref: Hashable {
        /// `SessionInfo.backend`: its sessions are grouped only among their holder's own.
        let holder: String
        /// `SessionsView.Group.key`
        let key: String
    }

    private static let mark = "\u{1F}workspace\u{1F}"

    static func id(_ ref: Ref) -> String { mark + ref.holder + "\u{1F}" + ref.key }

    static func ref(_ id: String) -> Ref? {
        guard id.hasPrefix(mark) else { return nil }
        let rest = id.dropFirst(mark.count)
        guard let cut = rest.firstIndex(of: "\u{1F}") else { return nil }
        return Ref(holder: String(rest[..<cut]), key: String(rest[rest.index(after: cut)...]))
    }

    static func isPage(_ id: String) -> Bool { id.hasPrefix(mark) }
}
