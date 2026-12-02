import SwiftUI

/// The session's title with one quiet line under it: how the link stands when it is not
/// fine, else the model, Claude's mode when it is not the usual one, and how full the context
/// is. It is the title menu (as in Notes or Files): the session's files and its settings.
struct SessionHeader: View {
    let title: String
    let store: SessionStore
    let agent: String
    var link: LinkState = .fine
    /// The room between the back button and the other edge: a long title stops there.
    var maxWidth: CGFloat = .infinity
    @State private var showDetails = false
    @State private var showFiles = false

    var body: some View {
        Menu {
            Button { showFiles = true } label: {
                Label("Show files", systemImage: "doc.on.doc")
            }
            .accessibilityIdentifier("session-files")
            Button { showDetails = true } label: {
                Label("Session settings", systemImage: "slider.horizontal.3")
            }
            .accessibilityIdentifier("session-settings")
        } label: {
            VStack(spacing: 1) {
                HStack(spacing: 4) {
                    Text(verbatim: title)
                        .font(.headline)
                        .lineLimit(1)
                        .foregroundStyle(.primary)
                    Image(systemName: "chevron.down.circle.fill")
                        .font(.footnote)
                        .symbolRenderingMode(.hierarchical)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
                Group {
                    if link != .fine {
                        LinkLabel(state: link)
                    } else if let line = Self.line(store.meta, modes: Catalog.shared.agent(agent, on: HostID.split(store.id).host)?.modes ?? []) {
                        line.accessibilityIdentifier("meta-line")
                    }
                }
                .font(.caption.weight(.medium))
                .foregroundStyle(.secondary)
                .lineLimit(1)
            }
            .frame(maxWidth: maxWidth, minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("session-header")
        .sheet(isPresented: $showDetails) {
            SessionSettings(title: title, store: store, agent: agent)
                .presentationDetents([.medium, .large])
        }
        .sheet(isPresented: $showFiles) { SessionFilesView(store: store) }
    }

    /// "Opus 5.5 · Plan · 42%": the mode when it is not the agent's usual one (the first of
    /// `modes`); the context turns orange, then red, as it fills.
    @MainActor static func line(_ meta: Meta?, modes: [Named]) -> Text? {
        guard let meta else { return nil }
        var parts: [Text] = []
        if let m = meta.model { parts.append(Text(verbatim: m)) }
        if let mode = meta.mode, mode != modes.first?.id, let m = modes.first(where: { $0.id == mode }) {
            parts.append(Text(verbatim: Catalog.shared.word(m.name)))
        }
        if let c = meta.contextPct {
            let pct = Text(verbatim: "\(Int(c.rounded()))%")
            parts.append(c >= 75 ? pct.foregroundColor(Usage.color(c)) : pct)
        }
        guard var line = parts.first else { return nil }
        for p in parts.dropFirst() { line = line + Text(verbatim: " · ") + p }
        return line
    }
}
