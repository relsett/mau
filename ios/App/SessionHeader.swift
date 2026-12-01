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
                    } else if let line = Self.line(store.meta) {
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

    /// "Opus 5.5 · Plan · 42%": the context turns orange, then red, as it fills.
    static func line(_ meta: Meta?) -> Text? {
        guard let meta else { return nil }
        var parts: [Text] = []
        if let m = meta.model { parts.append(Text(verbatim: m)) }
        if let mode = meta.mode, mode != "default", let name = ClaudeMode(rawValue: mode)?.title { parts.append(Text(name)) }
        if let c = meta.contextPct {
            let pct = Text(verbatim: "\(Int(c.rounded()))%")
            parts.append(c >= 75 ? pct.foregroundColor(Usage.color(c)) : pct)
        }
        guard var line = parts.first else { return nil }
        for p in parts.dropFirst() { line = line + Text(verbatim: " · ") + p }
        return line
    }
}

/// Claude Code's permission modes, in its Shift+Tab order.
enum ClaudeMode: String, CaseIterable, Identifiable {
    case `default`, acceptEdits, plan, auto
    var id: String { rawValue }

    var title: LocalizedStringKey {
        switch self {
        case .default: "Ask"
        case .acceptEdits: "Edits"
        case .plan: "Plan"
        case .auto: "Auto"
        }
    }
}
