import QuickLook
import SwiftUI
import UniformTypeIdentifiers
import WebKit

/// A file an agent wrote or named, opened: Markdown as in the chat, a web page as a page,
/// text and code as text, the rest (PDF, tables, Office files, pictures, video) in Quick Look.
/// Share saves it to Files or sends it on.
struct FileViewer: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let file: AgentFile
    /// In a sheet of its own: a Done button closes it.
    var closes = false

    private enum Phase {
        case loading(UInt64)
        case ready(URL, stale: Bool)
        case failed(String)
    }

    @State private var phase: Phase = .loading(0)
    @State private var link: URL?
    /// A web page may load from the web: you asked.
    @State private var remote = false

    var body: some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Palette.page)
            .navigationTitle(Text(verbatim: AgentFiles.name(file.path)))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if closes {
                    ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
                }
                if case .ready(let url, _) = phase, Self.kind(url) == .web, !remote {
                    ToolbarItem(placement: .topBarTrailing) {
                        Button { remote = true } label: { Image(systemName: "globe") }
                            .accessibilityLabel(Text("Load from the web"))
                            .accessibilityIdentifier("file-remote")
                    }
                }
                if case .ready(let url, _) = phase {
                    ToolbarItem(placement: closes ? .topBarLeading : .topBarTrailing) {
                        ShareLink(item: url) { Image(systemName: "square.and.arrow.up") }
                            .accessibilityLabel(Text("Share"))
                            .accessibilityIdentifier("file-share")
                    }
                }
            }
            .task(id: file.id) { await load() }
            .alert(Text("Open \(link.map(SafeLinks.destination) ?? "")?"),
                   isPresented: Binding(get: { link != nil }, set: { if !$0 { link = nil } }), presenting: link) { url in
                Button("Open") { UIApplication.shared.open(url) }
                Button("Copy link") { UIPasteboard.general.string = url.absoluteString }
                Button("Cancel", role: .cancel) {}
            } message: { url in
                Text(verbatim: String(url.absoluteString.prefix(400)))
            }
    }

    @ViewBuilder private var content: some View {
        switch phase {
        case .loading(let have):
            VStack(spacing: 12) {
                Loader(size: 28)
                if have > 0 {
                    Text(verbatim: ByteCountFormatter.string(fromByteCount: Int64(have), countStyle: .file))
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }
            .accessibilityIdentifier("file-loading")
        case .failed(let message):
            ContentUnavailableView {
                Label(LocalizedStringKey("Can't open the file"), systemImage: "doc.questionmark")
            } description: {
                Text(verbatim: message)
            } actions: {
                Button("Try again") { Task { await load() } }
            }
            .accessibilityIdentifier("file-failed")
        case .ready(let url, let stale):
            VStack(spacing: 0) {
                if stale {
                    Label(LocalizedStringKey("Can't reach the computer · saved copy"), systemImage: "wifi.slash")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .padding(.vertical, 8)
                        .padding(.horizontal, 16)
                        .frame(maxWidth: .infinity)
                        .background(Palette.sunken)
                }
                Self.view(url, remote: remote) { link = $0 }
                    .accessibilityIdentifier("file-content")
            }
        }
    }

    private func load() async {
        if case .ready = phase {} else { phase = .loading(0) }
        do {
            let r = try await AgentFiles.load(file.path, in: file.session, backend: model.backend) { have in
                Task { @MainActor in
                    if case .loading = phase { phase = .loading(have) }
                }
            }
            phase = .ready(r.url, stale: r.stale)
        } catch is CancellationError {
        } catch {
            phase = .failed(error.userMessage)
        }
    }

    private enum Kind { case markdown, web, text, preview }

    private static func kind(_ url: URL) -> Kind {
        let ext = url.pathExtension.lowercased()
        if ["md", "markdown", "mdown", "mkd"].contains(ext) { return .markdown }
        if ["html", "htm", "xhtml"].contains(ext) { return .web }
        // Quick Look draws these well: tables, documents, PDF, pictures, sound and video.
        if ["csv", "tsv", "rtf", "svg"].contains(ext) { return .preview }
        let type = UTType(filenameExtension: ext)
        if let type, [.pdf, .image, .audiovisualContent, .spreadsheet, .presentation, .archive].contains(where: type.conforms) { return .preview }
        if let type, type.conforms(to: .text) || type.conforms(to: .sourceCode) || type.conforms(to: .json) { return .text }
        // Unknown to the phone ("Makefile", ".rs"): text when it reads as text.
        return TextFile.read(url) != nil ? .text : .preview
    }

    @ViewBuilder private static func view(_ url: URL, remote: Bool, link: @escaping (URL) -> Void) -> some View {
        switch kind(url) {
        case .markdown:
            ScrollView {
                MarkdownView(text: TextFile.read(url) ?? "")
                    .padding(16)
            }
            .environment(\.openURL, OpenURLAction { u in
                if SafeLinks.opens(u) { link(u) }
                return .handled
            })
        case .web:
            WebFile(url: url, link: link, remote: remote).ignoresSafeArea(edges: .bottom)
        case .text:
            TextFile(url: url).ignoresSafeArea(edges: .bottom)
        case .preview:
            QuickLookFile(url: url).ignoresSafeArea(edges: .bottom)
        }
    }
}

/// A text file, monospaced and wrapped, selectable; a UITextView keeps a big one quick.
private struct TextFile: UIViewRepresentable {
    let url: URL

    /// The file as text, if it is UTF-8 and not too big to show (5 MB).
    static func read(_ url: URL) -> String? {
        guard let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize, size <= 5 << 20,
              let data = try? Data(contentsOf: url) else { return nil }
        if data.prefix(8000).contains(0) { return nil }
        return String(data: data, encoding: .utf8)
    }

    func makeUIView(context: Context) -> UITextView {
        let v = UITextView()
        v.isEditable = false
        v.isSelectable = true
        v.alwaysBounceVertical = true
        v.backgroundColor = .clear
        v.textContainerInset = UIEdgeInsets(top: 16, left: 12, bottom: 32, right: 12)
        v.font = UIFont.monospacedSystemFont(ofSize: UIFont.preferredFont(forTextStyle: .footnote).pointSize, weight: .regular)
        v.adjustsFontForContentSizeCategory = true
        v.dataDetectorTypes = []
        return v
    }

    func updateUIView(_ v: UITextView, context: Context) {
        if context.coordinator.shown != url {
            context.coordinator.shown = url
            v.text = Self.read(url) ?? String(localized: "Not a text file.")
        }
    }

    func makeCoordinator() -> Shown { Shown() }
    final class Shown { var shown: URL? }
}

/// A page the agent made. Its scripts run (charts are drawn by them), but it stays within its
/// folder: nothing from the web loads unless you ask (a page could otherwise send what it shows
/// anywhere), and it can't go elsewhere by itself. A link you tap asks first, like links in the
/// chat.
struct WebFile: UIViewRepresentable {
    let url: URL
    let link: (URL) -> Void
    /// You asked for what it loads from the web.
    var remote = false

    /// Blocks every load that is not a file (or inline: `data:`, `blob:`, `about:`). One rule
    /// per scheme: WebKit's rule patterns take no `|`.
    static let localOnly = """
    [{"trigger":{"url-filter":".*"},"action":{"type":"block"}},
     {"trigger":{"url-filter":"^file:"},"action":{"type":"ignore-previous-rules"}},
     {"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}},
     {"trigger":{"url-filter":"^blob:"},"action":{"type":"ignore-previous-rules"}},
     {"trigger":{"url-filter":"^about:"},"action":{"type":"ignore-previous-rules"}}]
    """

    /// Rule lists don't cover WebRTC, which reaches any server it names: gone from every frame.
    static let noPeerConnections = """
    for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel", "RTCIceCandidate"]) {
      try { Object.defineProperty(window, name, { value: undefined, writable: false, configurable: false }); } catch (e) {}
    }
    """

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.userContentController.addUserScript(WKUserScript(source: Self.noPeerConnections, injectionTime: .atDocumentStart, forMainFrameOnly: false))
        let v = WKWebView(frame: .zero, configuration: config)
        v.navigationDelegate = context.coordinator
        // White under the page, as in Safari: a page without colours of its own has black
        // text, unreadable on the dark theme's background.
        v.isOpaque = true
        v.backgroundColor = .white
        v.scrollView.backgroundColor = .white
        return v
    }

    func updateUIView(_ v: WKWebView, context: Context) {
        let c = context.coordinator
        c.link = link
        if c.shown != url {
            c.shown = url
            c.remote = remote
            c.load(v)
        } else if c.remote != remote {
            c.remote = remote
            c.load(v)
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(link: link) }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate {
        var link: (URL) -> Void
        var shown: URL?
        var remote = false
        init(link: @escaping (URL) -> Void) { self.link = link }

        /// Loads the page, behind the rule against the web unless `remote`. The rule is in
        /// place before the page starts, or its first loads would get through.
        func load(_ v: WKWebView) {
            guard let url = shown else { return }
            let remote = remote
            guard !remote else {
                v.configuration.userContentController.removeAllContentRuleLists()
                v.loadFileURL(url, allowingReadAccessTo: url.deletingLastPathComponent())
                return
            }
            // The rule already in place (another page before) stays until the new one is.
            WKContentRuleListStore.default().compileContentRuleList(forIdentifier: "mau.local-only", encodedContentRuleList: WebFile.localOnly) { [weak self, weak v] list, _ in
                MainActor.assumeIsolated {
                    guard let self, let v, self.shown == url, self.remote == remote else { return }
                    // Without the rule the page is not opened: it could not be held in.
                    guard let list else {
                        v.loadHTMLString("<p style=\"font: -apple-system-body; padding: 16px\">\(String(localized: "Can't show this page."))</p>", baseURL: nil)
                        return
                    }
                    v.configuration.userContentController.removeAllContentRuleLists()
                    v.configuration.userContentController.add(list)
                    v.loadFileURL(url, allowingReadAccessTo: url.deletingLastPathComponent())
                }
            }
        }

        /// Whether the page may go to `url` by itself (a script, a form, a refresh, a frame):
        /// only to files in its own folder, or to inline content.
        static func stays(_ url: URL, within page: URL?) -> Bool {
            if ["about", "data", "blob"].contains(url.scheme?.lowercased() ?? "") { return true }
            guard url.isFileURL, let page else { return false }
            let folder = page.deletingLastPathComponent().standardizedFileURL.resolvingSymlinksInPath().path
            let target = url.standardizedFileURL.resolvingSymlinksInPath().path
            return target.hasPrefix(folder.hasSuffix("/") ? folder : folder + "/")
        }

        func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
            guard let url = action.request.url else {
                decisionHandler(.cancel)
                return
            }
            guard action.navigationType == .linkActivated else {
                decisionHandler(Self.stays(url, within: shown) ? .allow : .cancel)
                return
            }
            // An anchor on the page itself moves within it.
            if url.isFileURL, url.path == shown?.path {
                decisionHandler(.allow)
                return
            }
            decisionHandler(.cancel)
            if SafeLinks.opens(url) { link(url) }
        }
    }
}

/// Quick Look: PDF, tables, Office and iWork files, pictures, sound and video.
private struct QuickLookFile: UIViewControllerRepresentable {
    let url: URL

    func makeUIViewController(context: Context) -> QLPreviewController {
        let c = QLPreviewController()
        c.dataSource = context.coordinator
        return c
    }

    func updateUIViewController(_ c: QLPreviewController, context: Context) {
        if context.coordinator.url != url {
            context.coordinator.url = url
            c.reloadData()
        }
    }

    func makeCoordinator() -> Source { Source(url: url) }

    final class Source: NSObject, QLPreviewControllerDataSource {
        var url: URL
        init(url: URL) { self.url = url }
        func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }
        func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> any QLPreviewItem { url as NSURL }
    }
}
