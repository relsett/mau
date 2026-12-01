import CryptoKit
import SwiftUI
import UniformTypeIdentifiers

/// Files the agents wrote or named on the Mac (a report, a page, a PDF), found in their
/// messages and edits, fetched when opened and kept in Caches. The Mac hands over only files
/// the session's transcript names (host/src/files.rs).
@MainActor
enum AgentFiles {
    /// Protected like the cached chats: what an agent wrote can be private.
    static let dir: URL = PrivateFolder.prepare(
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("agent-files"))

    /// What an agent makes for you to read, as opposed to the code it works on: these get a
    /// card under the message (code still opens from its link).
    static let documents: Set<String> = [
        "md", "markdown", "html", "htm", "pdf", "csv", "tsv", "txt", "log", "rtf", "svg", "ipynb",
        "docx", "doc", "xlsx", "xls", "pptx", "ppt", "pages", "numbers",
        "mp4", "mov", "m4a", "mp3", "wav", "zip",
    ]
    /// Shown whole under the message already (`RemoteThumbs`).
    static let pictures: Set<String> = ["png", "jpg", "jpeg", "gif", "webp", "heic"]

    /// [label](target), the target maybe in <…>, maybe with a "title".
    private static let link = try! NSRegularExpression(pattern: #"\[[^\]\n]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"\n]*")?\s*\)"#)
    /// `code`: a path in it counts whether absolute or relative.
    private static let code = try! NSRegularExpression(pattern: #"`([^`\n]+)`"#)
    private static let codePath = try! NSRegularExpression(pattern: #"^(?:~/|\.{0,2}/)?[\w@+.-]+(?:/[\w@+. -]+)*\.[A-Za-z0-9]{1,8}(?::\d+(?::\d+)?)?$"#)
    /// An absolute or "~/" path anywhere in the text.
    private static let bare = try! NSRegularExpression(
        pattern: #"(?<![\w.~/:])((?:~/|/)[^\s`'"()<>\[\]{}|*]+?\.[A-Za-z0-9]{1,8})(?=$|[\s`'"()<>\[\],;:!?*]|\.(?:\s|$))"#)
    private static var found: [String: [String]] = [:]

    static func ext(_ path: String) -> String { (path as NSString).pathExtension.lowercased() }
    static func name(_ path: String) -> String { (path as NSString).lastPathComponent }

    /// The documents and pictures a message names (`documents`, `pictures`), as written (no
    /// line numbers), in order, without repeats.
    static func named(in text: String) -> [String] {
        if let known = found[text] { return known }
        let ns = text as NSString
        let all = NSRange(location: 0, length: ns.length)
        var out: [String] = []
        func add(_ raw: String) {
            guard let p = target(raw), documents.contains(ext(p)) || pictures.contains(ext(p)), !out.contains(p) else { return }
            out.append(p)
        }
        for m in link.matches(in: text, range: all) { add(ns.substring(with: m.range(at: 1))) }
        for m in code.matches(in: text, range: all) {
            let inner = ns.substring(with: m.range(at: 1)).trimmingCharacters(in: .whitespaces)
            if codePath.firstMatch(in: inner, range: NSRange(location: 0, length: (inner as NSString).length)) != nil { add(inner) }
        }
        for m in bare.matches(in: text, range: all) { add(ns.substring(with: m.range(at: 1))) }
        if found.count > 2000 { found.removeAll() }
        found[text] = out
        return out
    }

    /// The documents a message names that get a card (pictures show whole instead).
    static func cards(in text: String) -> [String] {
        named(in: text).filter { !pictures.contains(ext($0)) }
    }

    /// The file a link in an agent's message points at, as the agent wrote it, without a line
    /// number ("/a/b.py:12", "#L3-L9"); nil for web links, mail and anchors.
    static func target(_ raw: String) -> String? {
        var s = raw.trimmingCharacters(in: .whitespaces)
        if s.lowercased().hasPrefix("file://") {
            guard let path = URL(string: s)?.path, !path.isEmpty else { return nil }
            s = path
        } else {
            if s.isEmpty || s.hasPrefix("#") || s.contains("://") { return nil }
            // "mailto:", "tel:", an app's link; but "README.md:12" is a file and a line.
            if let colon = s.firstIndex(of: ":"),
               s[..<colon].wholeMatch(of: /[A-Za-z][A-Za-z0-9+.-]*/) != nil,
               s[s.index(after: colon)...].wholeMatch(of: /\d+(:\d+)?(-\d+)?/) == nil {
                return nil
            }
            s = s.removingPercentEncoding ?? s
        }
        if let r = s.firstMatch(of: /#L\d+(?:C\d+)?(?:-L?\d+(?:C\d+)?)?$/) { s.removeSubrange(r.range) }
        if let r = s.firstMatch(of: /:\d+(?::\d+)?(?:-\d+)?$/) { s.removeSubrange(r.range) }
        return s.isEmpty || s.hasSuffix("/") ? nil : s
    }

    /// The file a tapped link names, nil when it is not one.
    static func target(_ url: URL) -> String? { target(url.absoluteString) }

    /// `path` as a full path, for showing and for telling one file from another: a relative
    /// one against the session's folder.
    static func full(_ path: String, cwd: String?) -> String {
        if path.hasPrefix("/") || path.hasPrefix("~/") { return path }
        guard let cwd, !cwd.isEmpty else { return path }
        return ((cwd as NSString).appendingPathComponent(path) as NSString).standardizingPath
    }

    // MARK: - The copies here

    /// Relative paths mean something else in each session; full ones are the same file anywhere.
    private static func folder(_ session: String, _ path: String) -> URL {
        let parent = session.split(separator: "#").first.map(String.init) ?? session
        let key = path.hasPrefix("/") ? path : parent + "\n" + path
        let hash = SHA256.hash(data: Data(key.utf8)).prefix(12).map { String(format: "%02x", $0) }.joined()
        return dir.appendingPathComponent(hash, isDirectory: true)
    }

    private static let stamp = ".modified"
    private static let part = ".part"

    /// The copy here, if there is one, and when the Mac last changed it (Unix ms).
    static func cached(_ path: String, in session: String) -> (url: URL, modifiedMs: Int64)? {
        let f = folder(session, path)
        guard let names = try? FileManager.default.contentsOfDirectory(atPath: f.path),
              let name = names.first(where: { $0 != stamp && $0 != part }),
              let ms = (try? String(contentsOf: f.appendingPathComponent(stamp), encoding: .utf8)).flatMap({ Int64($0) })
        else { return nil }
        return (f.appendingPathComponent(name), ms)
    }

    /// What the Mac says of the file now, for the cards: asked once per launch.
    private static var known: [String: RemoteFile] = [:]
    private static var unknown: Set<String> = []

    static func info(_ path: String, in session: String, backend: any Backend) async -> RemoteFile? {
        let key = folder(session, path).lastPathComponent
        if let f = known[key] { return f }
        if unknown.contains(key) { return nil }
        do {
            let f = try await backend.fileInfo(path, in: session)
            known[key] = f
            return f
        } catch {
            // Offline or a Mac without files: ask again next time.
            if case MauError.Rejected = error { unknown.insert(key) }
            return nil
        }
    }

    /// The file here, fetched again only when the Mac's copy changed. `stale`: the Mac could
    /// not be asked, this is the copy from before.
    static func load(_ path: String, in session: String, backend: any Backend, progress: @escaping @Sendable (UInt64) -> Void) async throws -> (url: URL, stale: Bool) {
        let fm = FileManager.default
        let f = folder(session, path)
        PrivateFolder.prepare(f)
        let old = cached(path, in: session)
        let tmp = f.appendingPathComponent(part)
        try? fm.removeItem(at: tmp)
        let file: RemoteFile
        do {
            file = try await backend.fetchFile(path, in: session, have: old?.modifiedMs, dest: tmp.path, progress: CopyProgress(progress))
        } catch {
            // Unreachable: the copy from before. The Mac's own refusal (the file is gone) stands.
            let refused: Bool = if case MauError.Rejected = error { true } else { false }
            if let old, !refused, !(error is CancellationError) { return (old.url, true) }
            throw error
        }
        let key = f.lastPathComponent
        known[key] = file
        unknown.remove(key)
        if let old, old.modifiedMs == file.modifiedMs { return (old.url, false) }
        for name in (try? fm.contentsOfDirectory(atPath: f.path)) ?? [] where name != part {
            try? fm.removeItem(at: f.appendingPathComponent(name))
        }
        let dest = f.appendingPathComponent(name(file.path).isEmpty ? name(path) : name(file.path))
        try fm.moveItem(at: tmp, to: dest)
        try String(file.modifiedMs).write(to: f.appendingPathComponent(stamp), atomically: true, encoding: .utf8)
        return (dest, false)
    }

    /// An SF Symbol for the kind of file.
    static func symbol(_ path: String) -> String {
        let e = ext(path)
        switch e {
        case "md", "markdown", "txt", "log", "rtf", "doc", "docx", "pages": return "doc.text"
        case "html", "htm": return "globe"
        case "pdf": return "doc.richtext"
        case "csv", "tsv", "xls", "xlsx", "numbers": return "tablecells"
        case "ppt", "pptx": return "rectangle.on.rectangle"
        case "mp4", "mov": return "film"
        case "m4a", "mp3", "wav": return "waveform"
        case "zip": return "doc.zipper"
        default: return pictures.contains(e) ? "photo" : "doc"
        }
    }
}

/// A file to open: the path as the agent wrote it, in its session.
struct AgentFile: Identifiable, Hashable {
    let session: String
    let path: String
    var id: String { session + "\n" + path }
}

/// The files of a session: those its agent wrote, and the documents it named, latest first.
@MainActor
enum SessionFiles {
    struct Entry: Identifiable {
        /// As the agent wrote it: what the Mac is asked for.
        let path: String
        /// The full path.
        let full: String
        /// Written or edited by the agent, not only named.
        var wrote: Bool
        var atMs: Int64
        /// When it last came up, counted through the chat.
        var last: Int
        var id: String { full }
    }

    static func of(_ items: [ChatItem], cwd: String?) -> [Entry] {
        var byPath: [String: Entry] = [:]
        var seq = 0
        func add(_ path: String, wrote: Bool, _ item: ChatItem) {
            let full = AgentFiles.full(path, cwd: cwd)
            seq += 1
            if var e = byPath[full] {
                e.wrote = e.wrote || wrote
                e.atMs = item.atMs
                e.last = seq
                byPath[full] = e
            } else {
                byPath[full] = Entry(path: path, full: full, wrote: wrote, atMs: item.atMs, last: seq)
            }
        }
        for item in items {
            switch item.role {
            case .tool:
                guard let t = item.tool, t.state == .done else { continue }
                for f in t.files { add(f, wrote: true, item) }
            case .assistant:
                for p in AgentFiles.named(in: item.text) { add(p, wrote: false, item) }
            default: continue
            }
        }
        return byPath.values.sorted { $0.last > $1.last }
    }
}

extension View {
    /// Shows `file`, when set, in a sheet of its own.
    func agentFileSheet(_ file: Binding<AgentFile?>) -> some View {
        sheet(item: file) { f in
            NavigationStack { FileViewer(file: f, closes: true) }
        }
    }
}

/// The documents a message names, as cards under it; one shows once the Mac has it (or the
/// phone has a copy), and a tap opens it.
struct FileCards: View {
    let session: String
    let paths: [String]
    @State private var open: AgentFile?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(paths.prefix(8), id: \.self) { p in
                FileCard(session: session, path: p) { open = AgentFile(session: session, path: p) }
            }
        }
        .agentFileSheet($open)
    }
}

private struct FileCard: View {
    @Environment(AppModel.self) private var model
    let session: String
    let path: String
    let tap: () -> Void
    @State private var file: RemoteFile?
    @State private var here = false

    var body: some View {
        Group {
            if file != nil || here {
                Button(action: tap) {
                    HStack(spacing: 10) {
                        Image(systemName: AgentFiles.symbol(path))
                            .font(.body)
                            .foregroundStyle(Palette.accent)
                            .frame(width: 24)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(verbatim: AgentFiles.name(path))
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(.primary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                            if let file {
                                Text(verbatim: ByteCountFormatter.string(fromByteCount: Int64(file.size), countStyle: .file))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                    }
                    .padding(.horizontal, 12)
                    .frame(minHeight: 48)
                    .frame(maxWidth: 320, alignment: .leading)
                    .background(Palette.surface, in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                    .contentShape(RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("file-card")
                .padding(.top, 6)
            } else {
                // Something to appear, so the Mac is asked.
                Color.clear.frame(width: 1, height: 0)
            }
        }
        .task(id: path) {
            here = AgentFiles.cached(path, in: session) != nil
            file = await AgentFiles.info(path, in: session, backend: model.backend)
        }
    }
}

/// Every file of the session, a tap opens one.
struct SessionFilesView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let store: SessionStore
    /// Whether the Mac has each file the agent only named.
    @State private var there: [String: Bool] = [:]

    var body: some View {
        let cwd = model.info(store.id.split(separator: "#").first.map(String.init) ?? store.id)?.cwd
        let all = SessionFiles.of(store.items, cwd: cwd)
        // What the agent wrote is there; a path it only named, once the Mac has such a file.
        let files = all.filter { $0.wrote || there[$0.id] == true }
        NavigationStack {
            List(files) { f in
                NavigationLink(value: AgentFile(session: store.id, path: f.path)) {
                    HStack(spacing: 12) {
                        Image(systemName: AgentFiles.symbol(f.path))
                            .foregroundStyle(Palette.accent)
                            .frame(width: 24)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: AgentFiles.name(f.path))
                                .font(.body)
                                .lineLimit(1)
                                .truncationMode(.middle)
                            Text(verbatim: Self.folder(f.full, cwd: cwd))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.head)
                        }
                        Spacer(minLength: 4)
                        if f.wrote {
                            Image(systemName: "pencil")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .accessibilityLabel(Text("Written by the agent"))
                        }
                    }
                }
                .accessibilityIdentifier("session-file")
            }
            .overlay {
                if files.isEmpty {
                    ContentUnavailableView("No files", systemImage: "doc")
                }
            }
            .task(id: all.map(\.id)) {
                for f in all where !f.wrote && there[f.id] == nil {
                    let here = AgentFiles.cached(f.path, in: store.id) != nil
                    there[f.id] = here ? true : await AgentFiles.info(f.path, in: store.id, backend: model.backend) != nil
                }
            }
            .navigationDestination(for: AgentFile.self) { FileViewer(file: $0) }
            .navigationTitle(Text("Files"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }

    /// The file's folder: from the session's folder's name when inside it ("app/out"), else
    /// the whole path.
    static func folder(_ full: String, cwd: String?) -> String {
        let dir = (full as NSString).deletingLastPathComponent
        guard let cwd, !cwd.isEmpty else { return dir }
        let name = (cwd as NSString).lastPathComponent
        if dir == cwd { return name }
        if dir.hasPrefix(cwd + "/") { return name + "/" + dir.dropFirst(cwd.count + 1) }
        return dir
    }
}
