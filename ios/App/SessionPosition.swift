import SwiftUI

/// A list is replaced when its tab or computer changes. Keep a few rows, rather than a
/// content offset: a new reply can insert a whole section while the chat is open.
@MainActor
final class SessionPositions {
    struct Page: Hashable {
        let tab: String
        let host: String
        let searching: Bool
    }

    enum Row: Hashable {
        case session(String, String?, group: String? = nil)
        case group(String)

        init(_ s: SessionInfo, in group: String? = nil) {
            self = .session(s.id, s.instance, group: group)
        }

        var workspace: String? {
            guard case .session(_, _, let group) = self else { return nil }
            return group
        }
    }

    struct Mark {
        let row: Row
        let offset: CGFloat
    }

    /// A newly mounted List can report idle at offset zero before its first layout.
    /// Only a gesture or the glide following it can replace the saved position.
    struct Gesture {
        private(set) var scrolling = false

        mutating func shouldSave(_ phase: ScrollPhase) -> Bool {
            let wasScrolling = scrolling
            scrolling = phase == .tracking || phase == .interacting || phase == .decelerating
            return phase == .decelerating || (phase == .idle && wasScrolling)
        }
    }

    private var marks: [Page: [Mark]] = [:]

    func save(_ page: Page, _ rows: [Mark]) {
        guard !page.searching else { return }
        marks[page] = rows
    }

    func target(_ page: Page, in rows: [Row]) -> Mark? {
        guard let saved = marks[page] else { return nil }
        // When the first visible session moves to Working, prefer a neighbour in the
        // same workspace. Folding the workspace leaves its header as the anchor.
        if let group = saved.first?.row.workspace, rows.contains(.group(group)) {
            return saved.first { $0.row.workspace == group && rows.contains($0.row) }
                ?? Mark(row: .group(group), offset: 0)
        }
        return saved.first { rows.contains($0.row) }
    }
}

/// List can scroll to a row, but scrollTo(.top) loses the part of its neighbour still
/// showing above it. Measure the actual gap to the bar after List has laid the rows out.
@MainActor private final class VisibleSessions {
    let markers = NSHashTable<Marker>.weakObjects()
    var gesture = SessionPositions.Gesture()
    var scrolling: Bool { gesture.scrolling }

    final class Marker: UIView {
        var row: SessionPositions.Row?

        var scroll: UIScrollView? {
            var parent = superview
            while let view = parent {
                if let list = view as? UIScrollView { return list }
                parent = view.superview
            }
            return nil
        }

        func offset(in list: UIScrollView) -> CGFloat {
            convert(bounds, to: list).minY - list.bounds.minY - list.adjustedContentInset.top
        }
    }

    func marks() -> [SessionPositions.Mark] {
        let visible = markers.allObjects.compactMap { marker -> SessionPositions.Mark? in
            guard let row = marker.row, let list = marker.scroll, marker.window != nil else { return nil }
            let y = marker.offset(in: list)
            guard y >= 0, y < list.bounds.height - list.adjustedContentInset.top - list.adjustedContentInset.bottom else { return nil }
            return .init(row: row, offset: y)
        }
        // A pinned section header stays at the top even hundreds of rows into its space.
        return visible.sorted { a, b in
            switch (a.row, b.row) {
            case (.session, .group): true
            case (.group, .session): false
            default: a.offset < b.offset
            }
        }
    }

    func align(_ mark: SessionPositions.Mark) -> Bool {
        guard let marker = markers.allObjects.first(where: { $0.row == mark.row && $0.window != nil }),
              let list = marker.scroll, !list.isTracking, !list.isDecelerating else { return false }
        let minY = -list.adjustedContentInset.top
        let maxY = list.contentSize.height + list.adjustedContentInset.bottom - list.bounds.height
        let y = max(minY, min(maxY, list.contentOffset.y + marker.offset(in: list) - mark.offset))
        if abs(list.contentOffset.y - y) > 1 { list.contentOffset.y = y }
        return true
    }
}

private extension EnvironmentValues {
    @Entry var visibleSessions: VisibleSessions?
}

private struct SessionMarker: UIViewRepresentable {
    let row: SessionPositions.Row
    @Environment(\.visibleSessions) private var visible

    func makeUIView(context: Context) -> VisibleSessions.Marker {
        let marker = VisibleSessions.Marker()
        marker.isUserInteractionEnabled = false
        return marker
    }

    func updateUIView(_ marker: VisibleSessions.Marker, context: Context) {
        marker.row = row
        visible?.markers.add(marker)
    }
}

extension View {
    func sessionAnchor(_ row: SessionPositions.Row) -> some View {
        background(SessionMarker(row: row)).id(row)
    }
}

struct KeepSessionPosition: ViewModifier {
    @Environment(AppModel.self) private var model
    let page: SessionPositions.Page
    let rows: [SessionPositions.Row]
    @State private var visible = VisibleSessions()
    @State private var restoring = false

    func body(content: Content) -> some View {
        ScrollViewReader { reader in
            content
                .environment(\.visibleSessions, visible)
                .onScrollPhaseChange { old, phase, context in
                    let wasScrolling = visible.scrolling
                    if visible.gesture.shouldSave(phase) {
                        let geo = context.geometry
                        let atTop = geo.contentOffset.y + geo.contentInsets.top <= 1
                        model.list.positions.save(page, atTop ? [] : visible.marks())
                    } else if old == .animating, phase == .idle, !restoring {
                        // A status-bar tap glides to the top as .animating -> .idle.
                        let geo = context.geometry
                        if geo.contentOffset.y + geo.contentInsets.top <= 1 {
                            model.list.positions.save(page, [])
                        }
                    }
                    if wasScrolling != visible.scrolling { model.freezeList(visible.scrolling) }
                }
                .onDisappear {
                    if visible.scrolling {
                        // A tab can be tapped while the list still glides.
                        let marks = visible.marks()
                        if !marks.isEmpty { model.list.positions.save(page, marks) }
                        visible.gesture = .init()
                        model.freezeList(false)
                    }
                }
                .onChange(of: page.searching) { _, searching in
                    if searching, let first = rows.first {
                        reader.scrollTo(first, anchor: .top)
                    }
                }
                .task(id: rows) {
                    guard !visible.scrolling, let target = model.list.positions.target(page, in: rows) else { return }
                    restoring = true
                    defer { restoring = false }
                    await Task.yield()
                    guard !Task.isCancelled, !visible.scrolling, !visible.align(target) else { return }
                    reader.scrollTo(target.row, anchor: .center)
                    // The jump lays out the destination on the next pass. Stop on any touch.
                    for _ in 0..<5 {
                        try? await Task.sleep(for: .milliseconds(16))
                        if Task.isCancelled || visible.scrolling || visible.align(target) { break }
                    }
                }
        }
    }
}
