import SwiftUI

// The agent's prose: Markdown, code, diffs, tables.

/// A command or a small diff: "+ " lines green, "- " lines red.
struct DiffAware: View {
    let text: String

    var body: some View {
        if DiffLines.isDiff(text) {
            DiffLines(text: text)
                .padding(10)
                .background(Palette.sunken, in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                .selectable()
        } else {
            CodeBlock(text: text, font: .caption.monospaced())
        }
    }
}

/// A diff's lines in their colours: added green, removed red, the rest quiet. Long lines
/// wrap: the chat moves only up and down.
struct DiffLines: View {
    let text: String
    var font: Font = .caption.monospaced()

    static func isDiff(_ text: String) -> Bool {
        text.split(separator: "\n").contains { $0.hasPrefix("+ ") || $0.hasPrefix("- ") || $0.hasPrefix("+") && $0.count > 1 }
    }

    /// A line's colour: in a diff added green, removed red, the rest quiet; else `plain`.
    static func color(_ line: Substring, diff: Bool, plain: Color = .primary) -> Color {
        guard diff else { return plain }
        return line.hasPrefix("+") ? Palette.added : line.hasPrefix("-") ? Palette.danger : Color.secondary
    }

    var body: some View {
        let diff = Self.isDiff(text)
        VStack(alignment: .leading, spacing: 1) {
            ForEach(Array(text.split(separator: "\n", omittingEmptySubsequences: false).enumerated()), id: \.offset) { _, line in
                Text(verbatim: String(line))
                    .font(font)
                    .foregroundStyle(Self.color(line, diff: diff))
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

struct CodeBlock: View {
    let text: String
    var font: Font = .callout.monospaced()
    var tint: Color?

    var body: some View {
        // Long lines wrap: the chat moves only up and down.
        Text(verbatim: text)
            .font(font)
            .foregroundStyle(tint ?? .primary)
            .selectable()
            .fixedSize(horizontal: false, vertical: true)
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
        .background(Palette.sunken, in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
    }
}

/// Text the reader can select and copy, unless the view around it offers its own menu
/// (a chat message: copy all of it): a selectable text takes the long press for itself.
extension EnvironmentValues {
    @Entry var selectsText = true
}

private struct Selectable: ViewModifier {
    @Environment(\.selectsText) private var on

    func body(content: Content) -> some View {
        if on { content.textSelection(.enabled) } else { content }
    }
}

extension View {
    func selectable() -> some View { modifier(Selectable()) }
}

// MARK: - Markdown (light block renderer: paragraphs, headings, lists, code, tables)

struct MarkdownView: View {
    let text: String
    /// Buttons for the commands the agent asks you to run (`! command`); nil: none.
    var run: RunCommands?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            ForEach(Markdown.blocks(text)) { block in
                VStack(alignment: .leading, spacing: 8) {
                    // A block that is only a command to run is its ▶ button: the same command
                    // above it again said nothing more.
                    if run == nil || !block.isCommand { kind(block) }
                    if let run, !block.run.isEmpty {
                        ForEach(block.run, id: \.self) { RunButton(command: $0, run: run) }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder private func kind(_ block: MDBlock) -> some View {
        switch block.kind {
        case .text(let s):
            Text(s).font(ChatFont.text).lineSpacing(ChatFont.lineSpacing).selectable()
        case .heading(let s):
            Text(s).font(ChatFont.heading)
        case .code(let s):
            CodeBlock(text: s, font: ChatFont.small)
        case .table(let header, let rows):
            MarkdownTable(header: header, rows: rows)
        }
    }
}

/// A Markdown table that fits the phone: up to three columns side by side, each as wide as
/// its words need; wider tables become one small card per row, the first cell its title.
struct MarkdownTable: View {
    let header: [AttributedString]
    let rows: [[AttributedString]]

    var body: some View {
        if header.count <= 3 {
            columns
        } else {
            cards
        }
    }

    private var columns: some View {
        let shares = Self.shares(header: header, rows: rows)
        return VStack(alignment: .leading, spacing: 0) {
            Columns(shares: shares, spacing: 12) {
                ForEach(header.indices, id: \.self) { i in
                    Text(header[i]).font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                }
            }
            .padding(.bottom, 6)
            ForEach(rows.indices, id: \.self) { r in
                Divider()
                Columns(shares: shares, spacing: 12) {
                    ForEach(rows[r].indices, id: \.self) { i in
                        Text(rows[r][i]).font(.subheadline).fontWeight(i == 0 && header.count > 1 ? .medium : nil)
                    }
                }
                .padding(.vertical, 7)
            }
        }
        .selectable()
    }

    private var cards: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(rows.indices, id: \.self) { r in
                VStack(alignment: .leading, spacing: 4) {
                    Text(rows[r][0]).font(.subheadline.weight(.semibold))
                    ForEach(1..<header.count, id: \.self) { i in
                        if !rows[r][i].characters.isEmpty {
                            (Text(header[i]).foregroundStyle(.secondary) + Text(verbatim: "  ") + Text(rows[r][i]))
                                .font(.subheadline)
                        }
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Palette.sunken, in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
            }
        }
        .selectable()
    }

    /// Each column's part of the width: by its longest cell, softened so a short column
    /// still gets room and a long one does not take it all.
    static func shares(header: [AttributedString], rows: [[AttributedString]]) -> [CGFloat] {
        let longest = header.indices.map { i in
            ([header[i]] + rows.map { $0[i] }).map { CGFloat($0.characters.count) }.max() ?? 1
        }
        let soft = longest.map { max(4, $0).squareRoot() }
        let total = soft.reduce(0, +)
        return soft.map { $0 / total }
    }
}

/// Side by side, each child given its share of the width; as tall as the tallest.
struct Columns: Layout {
    let shares: [CGFloat]
    let spacing: CGFloat

    private func widths(_ total: CGFloat, _ n: Int) -> [CGFloat] {
        let room = max(0, total - spacing * CGFloat(max(n - 1, 0)))
        return (0..<n).map { room * (shares.indices.contains($0) ? shares[$0] : 1 / CGFloat(n)) }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 320
        let w = widths(width, subviews.count)
        let height = subviews.indices.map { subviews[$0].sizeThatFits(ProposedViewSize(width: w[$0], height: nil)).height }.max() ?? 0
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let w = widths(bounds.width, subviews.count)
        var x = bounds.minX
        for i in subviews.indices {
            subviews[i].place(at: CGPoint(x: x, y: bounds.minY), proposal: ProposedViewSize(width: w[i], height: nil))
            x += w[i] + spacing
        }
    }
}

struct MDBlock: Identifiable {
    enum Kind {
        case text(AttributedString)
        case heading(AttributedString)
        case code(String)
        /// A table: its header cells, then each row's cells (as many as the header).
        case table([AttributedString], [[AttributedString]])
    }
    let id: Int
    let kind: Kind
    /// The commands in it the agent asks you to run in the session (see `RunCommand`).
    var run: [String] = []

    /// A code block that is nothing but a command to run.
    var isCommand: Bool {
        if case .code = kind { return !run.isEmpty }
        return false
    }
}

/// A command the agent asks you to run in the session yourself: "! command", which Claude
/// runs in its shell mode when it comes in as a message. A template ("! <command>") is not
/// one: it needs your words first.
/// What the run buttons of one message do: send a command, and whether it went already.
struct RunCommands {
    let done: (String) -> Bool
    let send: (String) -> Void
}

enum RunCommand {
    /// The command to send, as written ("! bin/deploy prod"); nil when `code` is not one.
    static func parse(_ code: String) -> String? {
        let s = code.trimmingCharacters(in: .whitespacesAndNewlines)
        guard s.hasPrefix("! "), s.dropFirst(2).contains(where: { !$0.isWhitespace }) else { return nil }
        // One command: a further line only where the one before goes on ("\\", "&&", "|");
        // anything else under it (the output it gives, a second command) is not sent with it.
        let lines = s.split(separator: "\n")
        for (line, next) in zip(lines, lines.dropFirst()) {
            let end = line.trimmingCharacters(in: .whitespaces)
            guard end.hasSuffix("\\") || end.hasSuffix("&&") || end.hasSuffix("|"),
                  !next.trimmingCharacters(in: .whitespaces).hasPrefix("!") else { return nil }
        }
        guard !isTemplate(s) else { return nil }
        return s
    }

    /// "<command>", "…", a lone "...", "YOUR_TOKEN": words still to fill in. A git range
    /// ("v2.3...v2.4") is not one.
    static func isTemplate(_ s: String) -> Bool {
        s.contains("…")
            || s.firstMatch(of: /<[^<>\s]+>/) != nil
            || s.firstMatch(of: /(^|[\s\/=])\.\.\.($|[\s\/])/) != nil
            || s.firstMatch(of: /\bYOUR_[A-Z0-9_]+\b/) != nil
    }

    /// The commands among a paragraph's `code` spans, each once.
    static func spans(_ a: AttributedString) -> [String] {
        var out: [String] = []
        for run in a.runs where run.inlinePresentationIntent?.contains(.code) == true {
            if let c = parse(String(a[run.range].characters)), !out.contains(c) { out.append(c) }
        }
        return out
    }
}

@MainActor
enum Markdown {
    private final class Parsed {
        let blocks: [MDBlock]
        init(_ blocks: [MDBlock]) { self.blocks = blocks }
    }

    /// Parsed messages; the least used go first when it is full or memory is short.
    private static let cache: NSCache<NSString, Parsed> = {
        let c = NSCache<NSString, Parsed>()
        c.countLimit = 400
        return c
    }()

    static func blocks(_ text: String) -> [MDBlock] {
        if let hit = cache.object(forKey: text as NSString) { return hit.blocks }
        let parsed = parse(text)
        cache.setObject(Parsed(parsed), forKey: text as NSString)
        return parsed
    }

    private static func inline(_ s: String) -> AttributedString {
        var a = (try? AttributedString(markdown: s, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
            ?? AttributedString(s)
        // `code` sits on a faint plate: the text is monospaced already, and blue is for what
        // you can press.
        for run in a.runs where run.inlinePresentationIntent?.contains(.code) == true {
            a[run.range].backgroundColor = Palette.quiet
            a[run.range].font = ChatFont.code
        }
        return a
    }

    /// "| a | b |" lines: a table when the second is the "|---|---|" rule, else as they are.
    private static func table(_ lines: [String]) -> MDBlock.Kind {
        let cells = lines.map(Self.cells)
        guard cells.count >= 2, !cells[0].isEmpty,
              cells[1].allSatisfy({ $0.wholeMatch(of: /:?-+:?/) != nil }) else {
            return .code(lines.joined(separator: "\n"))
        }
        let width = cells[0].count
        let fit = { (row: [String]) in (row + Array(repeating: "", count: max(0, width - row.count))).prefix(width).map(inline) }
        return .table(fit(cells[0]), cells.dropFirst(2).map(fit))
    }

    /// "| a | b \\| c |" → ["a", "b | c"].
    private static func cells(_ line: String) -> [String] {
        let pipe = "\u{1F}"
        var out = line.replacingOccurrences(of: "\\|", with: pipe)
            .split(separator: "|", omittingEmptySubsequences: false)
            .map { $0.replacingOccurrences(of: pipe, with: "|").trimmingCharacters(in: .whitespaces) }
        // The pipes at either end leave an empty cell outside the table.
        if out.first?.isEmpty == true { out.removeFirst() }
        if out.last?.isEmpty == true { out.removeLast() }
        return out
    }

    static func parse(_ text: String) -> [MDBlock] {
        var kinds: [MDBlock.Kind] = []
        var para: [String] = []
        var table: [String] = []
        var code: [String]?

        func flushPara() {
            if !para.isEmpty { kinds.append(.text(inline(para.joined(separator: "\n")))) }
            para = []
        }
        func flushTable() {
            if !table.isEmpty { kinds.append(Self.table(table)) }
            table = []
        }

        for sub in text.split(separator: "\n", omittingEmptySubsequences: false) {
            let line = String(sub)
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if var c = code {
                if trimmed.hasPrefix("```") {
                    kinds.append(.code(c.joined(separator: "\n")))
                    code = nil
                } else {
                    c.append(line)
                    code = c
                }
                continue
            }
            if trimmed.hasPrefix("```") { flushPara(); flushTable(); code = []; continue }
            if trimmed.hasPrefix("|") { flushPara(); table.append(trimmed); continue }
            flushTable()
            if trimmed.isEmpty { flushPara(); continue }
            // "# " to "###### ": a heading. "#123", "#!/bin/sh" or "#hashtag" stay text.
            let hashes = trimmed.prefix { $0 == "#" }.count
            if (1...6).contains(hashes), trimmed.dropFirst(hashes).first == " " {
                flushPara()
                kinds.append(.heading(inline(String(trimmed.dropFirst(hashes + 1)).trimmingCharacters(in: .whitespaces))))
                continue
            }
            if trimmed.hasPrefix("- ") || trimmed.hasPrefix("* ") {
                let indent = String(line.prefix { $0 == " " })
                para.append(indent + "• " + trimmed.dropFirst(2))
                continue
            }
            para.append(line)
        }
        // A fence still open: the message is cut short (or still coming), and so may its command be.
        let open = code != nil
        if let c = code { kinds.append(.code(c.joined(separator: "\n"))) }
        flushTable()
        flushPara()
        return kinds.enumerated().map { i, kind in
            switch kind {
            case .text(let a): MDBlock(id: i, kind: kind, run: RunCommand.spans(a))
            case .code(let c) where !(open && i == kinds.count - 1):
                MDBlock(id: i, kind: kind, run: RunCommand.parse(c).map { [$0] } ?? [])
            default: MDBlock(id: i, kind: kind)
            }
        }
    }

    /// The text as the chat shows it, without the marks: for copying a message.
    static func plain(_ text: String) -> String {
        blocks(text).map { block in
            switch block.kind {
            case .text(let a), .heading(let a): String(a.characters)
            case .code(let c): c
            case .table(let header, let rows):
                ([header] + rows).map { $0.map { String($0.characters) }.joined(separator: "\t") }.joined(separator: "\n")
            }
        }.joined(separator: "\n\n")
    }
}
