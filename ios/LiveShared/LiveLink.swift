import Foundation

/// A tap on the Live Activity opens the app at a session: mau://session/<id>.
enum LiveLink {
    static let scheme = "mau"

    static func url(session id: String) -> URL? {
        var c = URLComponents()
        c.scheme = scheme
        c.host = "session"
        c.path = "/" + id
        return c.url
    }

    /// The session a link opens, if it is one of ours.
    static func session(in url: URL) -> String? {
        guard url.scheme?.lowercased() == scheme, url.host() == "session" else { return nil }
        let id = String(url.path(percentEncoded: false).dropFirst())
        return id.isEmpty ? nil : id
    }
}
