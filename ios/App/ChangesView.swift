import SwiftUI

/// The files the agent changed since your last message.
enum TurnChanges {
    struct File: Identifiable {
        let path: String
        let edits: [ChatItem]
        var id: String { path }
        var name: String { (path as NSString).lastPathComponent }
    }

    static func of(_ items: [ChatItem]) -> [File] {
        let start = (items.lastIndex { $0.role == .user }).map { $0 + 1 } ?? 0
        var order: [String] = []
        var edits: [String: [ChatItem]] = [:]
        for item in items[start...] {
            guard let t = item.tool, t.state == .done else { continue }
            for f in t.files {
                if edits[f] == nil { order.append(f) }
                edits[f, default: []].append(item)
            }
        }
        return order.map { File(path: $0, edits: edits[$0] ?? []) }
    }
}

/// "3 files changed" above the composer; a tap lists them with their diffs.
struct ChangesCard: View {
    let store: SessionStore
    let files: [TurnChanges.File]
    @State private var open = false

    var body: some View {
        Button { open = true } label: {
            HStack(spacing: 10) {
                Image(systemName: "pencil.and.list.clipboard")
                    .font(.subheadline)
                    .foregroundStyle(Palette.accent)
                Text("\(files.count) files changed")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Palette.accent)
                Text(verbatim: files.map(\.name).joined(separator: ", "))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 16)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
            .glassCard()
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("changes")
        .sheet(isPresented: $open) { ChangesView(store: store) }
    }
}

/// Every file changed this turn, each with its edits as diffs.
struct ChangesView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let store: SessionStore

    var body: some View {
        let files = TurnChanges.of(store.items)
        NavigationStack {
            List {
                ForEach(files) { f in
                    Section {
                        ForEach(f.edits, id: \.idx) { e in
                            EditLines(edit: e, store: store, first: e.idx == f.edits.first?.idx)
                        }
                    } header: {
                        // The file as it is now, whole.
                        NavigationLink(value: AgentFile(session: store.id, path: f.path)) {
                            HStack(spacing: 6) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(verbatim: f.name).font(.subheadline.weight(.semibold)).foregroundStyle(.primary).textCase(nil)
                                    Text(verbatim: f.path).font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.head).textCase(nil)
                                }
                                Spacer(minLength: 0)
                                Image(systemName: "doc.text.magnifyingglass").font(.subheadline).foregroundStyle(Palette.accent)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("changed-file-open")
                    }
                }
            }
            .environment(\.defaultMinListRowHeight, 0)
            .navigationDestination(for: AgentFile.self) { FileViewer(file: $0) }
            .navigationTitle(Text("\(files.count) files changed"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }
}

/// One edit's diff, a list row per line so only what is on screen is drawn, and the first
/// `cap` lines until asked for more: a file written whole can be tens of thousands of lines.
private struct EditLines: View {
    @Environment(AppModel.self) private var model
    let edit: ChatItem
    let store: SessionStore
    /// The file's first edit: no gap above it.
    let first: Bool
    @State private var shown = Self.cap

    static let cap = 2_000

    var body: some View {
        let text = edit.detail ?? edit.text
        let lines = text.split(separator: "\n", omittingEmptySubsequences: false)
        let diff = edit.detail != nil && DiffLines.isDiff(text)
        ForEach(0..<min(lines.count, shown), id: \.self) { i in
            Text(verbatim: String(lines[i]))
                .font(.caption.monospaced())
                .foregroundStyle(DiffLines.color(lines[i], diff: diff, plain: .secondary))
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .listRowInsets(EdgeInsets(top: i == 0 && !first ? 14 : 0, leading: 16, bottom: 0, trailing: 16))
                .listRowSeparator(.hidden)
                // A clipped edit is fetched whole once it shows (by its first line only).
                .task { if i == 0 && edit.clipped { model.loadFull(edit.idx, in: store) } }
        }
        if lines.count > shown {
            Button { shown += Self.cap } label: {
                Text("\(lines.count - shown) more lines")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(Palette.accent)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .listRowSeparator(.hidden)
            .accessibilityIdentifier("more-lines")
        }
    }
}
