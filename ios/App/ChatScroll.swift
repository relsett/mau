import SwiftUI

// How the chat holds its end: it opens there, follows news while you are at the end, and leaves you
// be while you read further up.

/// Opens at the end, and while pinned there keeps the end in place as rows are measured and
/// grow. Not pinned (you read further up), size changes anchor nothing: news below must not
/// drag what you read.
struct StartAtBottom: ViewModifier {
    let pinned: Bool

    func body(content: Content) -> some View {
        if #available(iOS 18.0, *) {
            content
                .defaultScrollAnchor(.bottom, for: .initialOffset)
                .defaultScrollAnchor(pinned ? .bottom : nil, for: .sizeChanges)
        } else {
            content.defaultScrollAnchor(.bottom)
        }
    }
}

/// Whether the chat shows its end (iOS 18 reads the scroll geometry; 17 anchors at the bottom
/// and counts as there). Pinned, it goes back to the end whenever the layout leaves it short:
/// rows measured after a lazy estimate, news, the controls under it changing height. Never
/// while a finger is on the list, while it glides, or in the half second after: a tap is not
/// taken away and a swipe is not pulled back. A touch unpins it only if it moved the list;
/// reaching the end pins it again.
struct TrackBottom: ViewModifier {
    @Binding var atBottom: Bool
    @Binding var pinned: Bool
    @Binding var busy: Bool
    /// A jump to the end: what the finger did before no longer counts.
    var jumps: Int
    var follow: () -> Void
    @State private var edge: Edge?
    /// Where the list stood when the touch began.
    @State private var touchedAt: CGFloat?
    @State private var settle: Task<Void, Never>?

    private struct Edge: Equatable {
        var offset: CGFloat
        var visibleEnd: CGFloat
        var size: CGFloat
        /// What shows between the bars.
        var visibleHeight: CGFloat
        /// The end counts as shown when it is above the controls, not under their glass.
        var atEnd: Bool { visibleEnd >= size - 40 }
        /// Scrolled past the end: the controls under it got shorter (the field lost a line, the
        /// suggestions went, the keyboard went down) and left empty space below the last row.
        var pastEnd: Bool { size > visibleHeight && visibleEnd > size + 2 }
        /// Nothing at all on screen: the list stands below its own end.
        var blank: Bool { size > visibleHeight && visibleEnd - visibleHeight > size }
    }

    func body(content: Content) -> some View {
        if #available(iOS 18.0, *) {
            content
                .onChange(of: jumps) {
                    settle?.cancel()
                    touchedAt = nil
                }
                .onScrollGeometryChange(for: Edge.self) { geo in
                    Edge(offset: geo.contentOffset.y, visibleEnd: geo.visibleRect.maxY - geo.contentInsets.bottom,
                         size: geo.contentSize.height,
                         visibleHeight: geo.visibleRect.height - geo.contentInsets.top - geo.contentInsets.bottom)
                } action: { _, new in
                    if AppModel.tracing { AppModel.trace("geo off=\(Int(new.offset)) end=\(Int(new.visibleEnd)) size=\(Int(new.size)) vis=\(Int(new.visibleHeight)) atEnd=\(new.atEnd) pinned=\(pinned) busy=\(busy)") }
                    edge = new
                    if busy {
                        // The finger moved the list: it no longer holds the end (news is counted).
                        if let start = touchedAt, abs(new.offset - start) > 8, !new.atEnd, pinned { pinned = false; AppModel.trace("unpinned by finger") }
                        atBottom = new.atEnd || pinned
                    } else {
                        update(new)
                    }
                }
                .onScrollPhaseChange { old, phase in
                    AppModel.trace("phase \(old)->\(phase) busy=\(busy) pinned=\(pinned)")
                    if phase == .idle || phase == .animating {
                        guard busy else { return }
                        settle?.cancel()
                        settle = Task { @MainActor in
                            try? await Task.sleep(for: .milliseconds(500))
                            guard !Task.isCancelled else { return }
                            if let edge, let start = touchedAt, abs(edge.offset - start) > 8 { pinned = edge.atEnd }
                            AppModel.trace("settled pinned=\(pinned)")
                            touchedAt = nil
                            busy = false
                            if let edge { update(edge) }
                        }
                    } else {
                        // tracking, interacting, decelerating: the finger's.
                        settle?.cancel()
                        if !busy { touchedAt = edge?.offset }
                        busy = true
                    }
                }
        } else {
            content
        }
    }

    /// Nobody touches the list: pinned and short of the end, go there.
    private func update(_ e: Edge) {
        // Never an empty screen, whatever you were doing before: back to the end.
        if e.blank {
            follow()
            return
        }
        if e.atEnd {
            pinned = true
            atBottom = true
            if e.pastEnd { follow() }
        } else if pinned {
            atBottom = true
            follow()
        } else {
            atBottom = false
        }
    }
}
