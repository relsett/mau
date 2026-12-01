import SwiftUI
import UIKit

/// Links in what agents write open only once you have seen where they go: a web or mail link
/// asks first, naming its host; any other scheme (another app's) is never opened from here,
/// only offered to copy. A link to a file on the Mac opens the file, given its `session`.
struct SafeLinks: ViewModifier {
    var session: String?
    @State private var asked: URL?
    @State private var file: AgentFile?

    static func opens(_ url: URL) -> Bool {
        ["http", "https", "mailto"].contains(url.scheme?.lowercased() ?? "")
    }

    /// The host of a web link, the address of a mail link.
    static func destination(_ url: URL) -> String {
        if url.scheme?.lowercased() == "mailto" {
            return String(url.absoluteString.dropFirst("mailto:".count).prefix { $0 != "?" })
        }
        return url.host() ?? url.absoluteString
    }

    func body(content: Content) -> some View {
        content
            .environment(\.openURL, OpenURLAction { url in
                if let session, !Self.opens(url), let path = AgentFiles.target(url) {
                    file = AgentFile(session: session, path: path)
                } else {
                    asked = url
                }
                return .handled
            })
            .agentFileSheet($file)
            .alert(title, isPresented: Binding(get: { asked != nil }, set: { if !$0 { asked = nil } }), presenting: asked) { url in
                if Self.opens(url) {
                    Button("Open") { UIApplication.shared.open(url) }
                }
                Button("Copy link") { UIPasteboard.general.string = url.absoluteString }
                Button("Cancel", role: .cancel) {}
            } message: { url in
                Text(verbatim: String(url.absoluteString.prefix(400)))
            }
    }

    private var title: Text {
        guard let url = asked else { return Text(verbatim: "") }
        return Self.opens(url) ? Text("Open \(Self.destination(url))?") : Text("Mau can't open this link")
    }
}
