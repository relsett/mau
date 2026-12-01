import SwiftUI

/// The privacy policy on the project's site, in the app's language where there is one.
var privacyPolicyURL: URL {
    let page = Bundle.main.preferredLocalizations.first == "ru" ? "privacy-ru.html" : "privacy.html"
    return URL(string: "https://relsett.github.io/mau/\(page)")!
}

/// Mau's own license and the third-party notices (THIRD_PARTY_NOTICES from the repository root,
/// bundled at build time). The file is a few hundred KB, so it is shown in lazily built pieces
/// of a few dozen lines, each one selectable.
struct LicensesView: View {
    @Environment(\.dismiss) private var dismiss
    /// Pushed in Settings: Done closes Settings' sheet.
    var done: (() -> Void)?
    @State private var blocks: [Block]?

    static let source = URL(string: "https://github.com/relsett/mau")!
    static let agpl = URL(string: "https://www.gnu.org/licenses/agpl-3.0.html")!

    struct Block: Identifiable, Sendable {
        let id: Int
        /// Nil: a rule line of the file (==== or ----), drawn as a divider.
        let text: String?
    }

    var body: some View {
        SheetOrPage(page: done != nil) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    header
                    if let blocks {
                        ForEach(blocks) { block in
                            if let text = block.text {
                                Text(verbatim: text)
                                    .font(.system(.caption2, design: .monospaced))
                                    .textSelection(.enabled)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            } else {
                                Divider().padding(.vertical, 6)
                            }
                        }
                    } else {
                        ProgressView().frame(maxWidth: .infinity).padding(.top, 24)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 24)
            }
            .navigationTitle("Licenses")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { if let done { done() } else { dismiss() } }
                        .accessibilityIdentifier("licenses-done")
                }
            }
        }
        .task {
            guard blocks == nil else { return }
            blocks = await Task.detached(priority: .userInitiated) { Self.load() }.value
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Mau is free software: you can redistribute it and modify it under the GNU Affero General Public License, version 3 or later, with an additional permission for the App Store.")
                .font(.subheadline)
            Link(destination: Self.agpl) { Text(verbatim: "GNU AGPL v3") }
                .font(.subheadline)
            Link("Source code", destination: Self.source)
                .font(.subheadline)
                .accessibilityIdentifier("licenses-source")
            Text("Third-party software")
                .font(.headline)
                .padding(.top, 14)
        }
        .padding(.vertical, 12)
    }

    /// The bundled notices in pieces: runs of about 40 lines, cut at a blank line where one
    /// comes soon enough, and a divider for each rule line.
    nonisolated static func load(bundle: Bundle = .main) -> [Block] {
        guard let url = bundle.url(forResource: "THIRD_PARTY_NOTICES", withExtension: nil),
              let text = try? String(contentsOf: url, encoding: .utf8) else {
            return [Block(id: 0, text: "THIRD_PARTY_NOTICES is missing from this build.")]
        }
        return blocks(of: text)
    }

    nonisolated static func blocks(of text: String, linesPerBlock: Int = 40) -> [Block] {
        var blocks: [Block] = []
        var lines: [Substring] = []
        /// `trim`: next to a divider, whose padding is gap enough. Between two pieces a trailing
        /// blank line stays, as the gap between their paragraphs.
        func flush(trim: Bool) {
            if trim {
                while lines.first?.allSatisfy(\.isWhitespace) == true { lines.removeFirst() }
                while lines.last?.allSatisfy(\.isWhitespace) == true { lines.removeLast() }
            }
            if !lines.isEmpty { blocks.append(Block(id: blocks.count, text: lines.joined(separator: "\n"))) }
            lines.removeAll(keepingCapacity: true)
        }
        for line in text.split(separator: "\n", omittingEmptySubsequences: false) {
            if line.count >= 20, let first = line.first, first == "=" || first == "-", line.allSatisfy({ $0 == first }) {
                flush(trim: true)
                blocks.append(Block(id: blocks.count, text: nil))
            } else {
                lines.append(line)
                let blank = line.allSatisfy(\.isWhitespace)
                if lines.count >= linesPerBlock && (blank || lines.count >= linesPerBlock * 3) { flush(trim: false) }
            }
        }
        flush(trim: true)
        return blocks
    }
}
