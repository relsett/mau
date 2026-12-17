import SwiftUI
import UIKit

/// One tab in the sessions bar: its stored key, visible label and test identifier.
struct SessionTabItem: Equatable {
    let value: String
    let title: String
    let accessibilityID: String
}

/// Native segmented control inside a horizontal scroll view: stretches to fill the screen
/// when tabs fit, scrolls sideways when they overflow, and keeps iOS 26's Liquid Glass
/// magnifying lens on press-and-drag across tabs (including edge auto-scroll).
struct SessionTabs: UIViewRepresentable {
    let items: [SessionTabItem]
    @Binding var selection: String

    func makeCoordinator() -> Coordinator {
        Coordinator(selection: $selection)
    }

    func makeUIView(context: Context) -> TabsScrollView {
        let view = TabsScrollView()
        view.onSelect = { [weak coordinator = context.coordinator] value in
            coordinator?.didSelect(value)
        }
        view.accessibilityIdentifier = "sessions-tab"
        view.update(items: items, selection: selection, animated: false)
        return view
    }

    func updateUIView(_ view: TabsScrollView, context: Context) {
        context.coordinator.selection = $selection
        let changed = view.currentSelection != selection
        view.update(items: items, selection: selection, animated: changed)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: TabsScrollView, context: Context) -> CGSize? {
        let width = proposal.width ?? uiView.bounds.width
        return CGSize(width: width > 0 ? width : 320, height: TabsScrollView.totalHeight)
    }

    @MainActor
    final class Coordinator {
        var selection: Binding<String>

        init(selection: Binding<String>) {
            self.selection = selection
        }

        func didSelect(_ value: String) {
            if selection.wrappedValue != value {
                selection.wrappedValue = value
            }
        }
    }
}

/// Horizontal scroll container around a native `UISegmentedControl`.
///
/// Gesture split:
/// - When tabs fit on screen, scrolling is disabled and any drag activates the Liquid Glass lens.
/// - When tabs overflow, `delaysContentTouches = true` lets an immediate horizontal swipe scroll
///   the strip natively; holding briefly (~150 ms) hands the touch to the segmented control, and
///   `touchesShouldCancel(in:)` returns `false` so dragging left/right glides the Liquid Glass
///   lens across segments (auto-scrolling near the viewport edges).
@MainActor
final class TabsScrollView: UIScrollView {
    static let controlHeight: CGFloat = 44
    static let verticalPadding: CGFloat = 4
    static let horizontalInset: CGFloat = 16
    static var totalHeight: CGFloat { controlHeight + verticalPadding * 2 }

    var onSelect: ((String) -> Void)?
    private(set) var items: [SessionTabItem] = []
    private(set) var currentSelection = ""

    private let segmented = LoupeSegmentedControl()
    private var lastLayoutWidth: CGFloat = 0
    private var segmentWidths: [CGFloat] = []
    private var pendingUpdate: (items: [SessionTabItem], selection: String)?
    private var autoScrollLink: CADisplayLink?
    private var autoScrollVelocity: CGFloat = 0
    private weak var activeTouch: UITouch?

    override init(frame: CGRect) {
        super.init(frame: frame)
        showsHorizontalScrollIndicator = false
        showsVerticalScrollIndicator = false
        alwaysBounceVertical = false
        alwaysBounceHorizontal = false
        canCancelContentTouches = true
        delaysContentTouches = true
        // Let the elevated Liquid Glass lens bloom slightly beyond the 52 pt strip without clipping.
        clipsToBounds = false
        contentInsetAdjustmentBehavior = .never
        contentInset = UIEdgeInsets(top: 0, left: Self.horizontalInset, bottom: 0, right: Self.horizontalInset)

        segmented.apportionsSegmentWidthsByContent = false
        segmented.addTarget(self, action: #selector(valueChanged), for: .valueChanged)
        segmented.onTrackingMove = { [weak self] touch in
            self?.handleLoupeMove(touch: touch)
        }
        segmented.onTrackingEnd = { [weak self] in
            self?.finishLoupeTracking()
        }
        addSubview(segmented)
        applyTypography()
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self, UITraitLayoutDirection.self]) { (self: Self, _) in
            self.applyTypography()
            self.relayoutSegments(scrollSelected: !self.segmented.isActivelyTracking, animated: false)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func willMove(toWindow newWindow: UIWindow?) {
        super.willMove(toWindow: newWindow)
        if newWindow == nil { stopAutoScroll() }
    }

    override func touchesShouldCancel(in view: UIView) -> Bool {
        // Once the hold delay passed and the segmented control began tracking its lens,
        // keep the drag on the lens instead of letting the scroll view hijack it.
        if view === segmented || view.isDescendant(of: segmented) {
            return false
        }
        return super.touchesShouldCancel(in: view)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if abs(bounds.width - lastLayoutWidth) > 0.5, bounds.width > 0 {
            let first = lastLayoutWidth == 0
            lastLayoutWidth = bounds.width
            relayoutSegments(scrollSelected: first || !segmented.isActivelyTracking, animated: false)
        }
    }

    func update(items: [SessionTabItem], selection: String, animated: Bool) {
        if segmented.isActivelyTracking {
            // Defer list-driven SwiftUI updates until the finger lifts so live updates never
            // tear down segments or snap the Liquid Glass lens mid-drag.
            pendingUpdate = (items, selection)
            return
        }
        applyUpdate(items: items, selection: selection, animated: animated)
    }

    private func applyUpdate(items: [SessionTabItem], selection: String, animated: Bool, forceScroll: Bool = false) {
        let itemsChanged = self.items != items
        let selectionChanged = currentSelection != selection
        self.items = items
        currentSelection = selection

        if itemsChanged {
            rebuildSegments()
            relayoutSegments(scrollSelected: false, animated: false)
        }

        let targetIndex = items.firstIndex { $0.value == selection } ?? UISegmentedControl.noSegment
        if segmented.selectedSegmentIndex != targetIndex {
            segmented.selectedSegmentIndex = targetIndex
            segmented.layoutIfNeeded()
        }
        if itemsChanged || selectionChanged {
            applySegmentAccessibilityIdentifiers()
        }
        if itemsChanged || selectionChanged || forceScroll {
            scrollSelectedToVisible(animated: animated && !itemsChanged)
        }
    }

    private func finishLoupeTracking() {
        stopAutoScroll()
        if let pending = pendingUpdate {
            pendingUpdate = nil
            // Keep the tab the user just dragged to if it still exists in the latest list.
            let target = pending.items.contains(where: { $0.value == currentSelection })
                ? currentSelection
                : pending.selection
            applyUpdate(items: pending.items, selection: target, animated: true, forceScroll: true)
            if target != pending.selection { onSelect?(target) }
        } else {
            scrollSelectedToVisible(animated: true)
        }
    }

    private func applyTypography() {
        let font = UIFontMetrics(forTextStyle: .body)
            .scaledFont(for: .systemFont(ofSize: 16, weight: .semibold), maximumPointSize: 22)
        segmented.setTitleTextAttributes([
            .font: font,
            .foregroundColor: UIColor.secondaryLabel,
        ], for: .normal)
        segmented.setTitleTextAttributes([
            .font: font,
            .foregroundColor: UIColor.label,
        ], for: .selected)
    }

    private func rebuildSegments() {
        stopAutoScroll()
        segmented.removeAllSegments()
        for (index, item) in items.enumerated() {
            segmented.insertSegment(withTitle: item.title, at: index, animated: false)
        }
    }

    private func relayoutSegments(scrollSelected: Bool, animated: Bool) {
        guard !items.isEmpty else {
            stopAutoScroll()
            segmentWidths = []
            segmented.frame = .zero
            contentSize = .zero
            isScrollEnabled = false
            contentOffset = CGPoint(x: -contentInset.left, y: 0)
            return
        }
        let font = (segmented.titleTextAttributes(for: .selected)?[.font] as? UIFont)
            ?? UIFont.systemFont(ofSize: 16, weight: .semibold)
        let natural: [CGFloat] = items.map { item in
            let textWidth = ceil((item.title as NSString).size(withAttributes: [.font: font]).width)
            return max(44, textWidth + 28)
        }
        let available = max(0, bounds.width - Self.horizontalInset * 2)
        let widths = TabRowLayout.widths(natural: natural, available: available, spacing: 0)
        segmentWidths = widths

        for (index, width) in widths.enumerated() {
            segmented.setWidth(width, forSegmentAt: index)
        }
        let totalWidth = widths.reduce(0, +)
        segmented.frame = CGRect(x: 0, y: Self.verticalPadding, width: totalWidth, height: Self.controlHeight)
        segmented.layoutIfNeeded()
        contentSize = CGSize(width: totalWidth, height: Self.totalHeight)

        let overflows = totalWidth > available + 0.5
        isScrollEnabled = overflows
        // When everything fits, skip the hold delay so any touch+drag pops the lens right away.
        delaysContentTouches = overflows
        if !overflows {
            stopAutoScroll()
            let minOffset = -contentInset.left
            if abs(contentOffset.x - minOffset) > 0.5 {
                setContentOffset(CGPoint(x: minOffset, y: 0), animated: animated)
            }
        } else if scrollSelected {
            scrollSelectedToVisible(animated: animated)
        } else {
            clampContentOffset()
        }

        applySegmentAccessibilityIdentifiers()
    }

    private func clampContentOffset() {
        guard bounds.width > 0 else { return }
        let minOffset = -contentInset.left
        let maxOffset = max(minOffset, contentSize.width - bounds.width + contentInset.right)
        let clamped = max(minOffset, min(maxOffset, contentOffset.x))
        if abs(clamped - contentOffset.x) > 0.5 {
            contentOffset.x = clamped
        }
    }

    private func applySegmentAccessibilityIdentifiers() {
        // Each segment holds one UILabel; resolve its enclosing accessibility element (falling
        // back to the label's parent) and map left-to-right to each item's test identifier.
        let segmentViews = findSegmentViews(in: segmented)
            .sorted { $0.convert($0.bounds, to: segmented).minX < $1.convert($1.bounds, to: segmented).minX }
        guard segmentViews.count == items.count else { return }
        let ordered = effectiveUserInterfaceLayoutDirection == .rightToLeft ? items.reversed() : items
        for (view, item) in zip(segmentViews, ordered) {
            view.accessibilityIdentifier = item.accessibilityID
        }
    }

    private func findSegmentViews(in root: UIView) -> [UIView] {
        var found: [UIView] = []
        var seen = Set<ObjectIdentifier>()
        func targetView(for label: UILabel) -> UIView? {
            var candidate = label.superview
            var current = candidate
            while let view = current, view !== segmented {
                if view.isAccessibilityElement {
                    candidate = view
                    break
                }
                current = view.superview
            }
            guard let target = candidate, target !== segmented else { return nil }
            return target
        }
        func walk(_ view: UIView) {
            if let label = view as? UILabel {
                if let target = targetView(for: label) {
                    let id = ObjectIdentifier(target)
                    if seen.insert(id).inserted { found.append(target) }
                }
                return
            }
            for sub in view.subviews { walk(sub) }
        }
        walk(root)
        return found
    }

    private func scrollSelectedToVisible(animated: Bool) {
        guard !segmented.isActivelyTracking else { return }
        let index = segmented.selectedSegmentIndex
        guard index >= 0, index < segmentWidths.count, bounds.width > 0 else { return }
        let minOffset = -contentInset.left
        let maxOffset = max(minOffset, contentSize.width - bounds.width + contentInset.right)
        guard maxOffset > minOffset else {
            if abs(contentOffset.x - minOffset) > 0.5 {
                setContentOffset(CGPoint(x: minOffset, y: 0), animated: animated)
            }
            return
        }
        let segX: CGFloat = if effectiveUserInterfaceLayoutDirection == .rightToLeft {
            segmentWidths.dropFirst(index + 1).reduce(0, +)
        } else {
            segmentWidths.prefix(index).reduce(0, +)
        }
        let segCenter = segX + segmentWidths[index] / 2
        let target = max(minOffset, min(maxOffset, segCenter - bounds.width / 2))
        if abs(contentOffset.x - target) > 0.5 {
            setContentOffset(CGPoint(x: target, y: 0), animated: animated)
        }
    }

    @objc private func valueChanged() {
        let index = segmented.selectedSegmentIndex
        guard index >= 0, index < items.count else { return }
        let value = items[index].value
        currentSelection = value
        onSelect?(value)
        if !segmented.isActivelyTracking {
            scrollSelectedToVisible(animated: true)
        }
    }

    // MARK: Edge auto-scroll while dragging the Liquid Glass lens

    private func handleLoupeMove(touch: UITouch) {
        guard isScrollEnabled else {
            stopAutoScroll()
            return
        }
        activeTouch = touch

        let xInViewport = touch.location(in: self).x - contentOffset.x
        let edgeZone: CGFloat = 48
        let maxSpeed: CGFloat = 340

        if xInViewport < edgeZone {
            let ratio = max(0, min(1, (edgeZone - xInViewport) / edgeZone))
            autoScrollVelocity = -maxSpeed * ratio
            startAutoScrollIfNeeded()
        } else if xInViewport > bounds.width - edgeZone {
            let ratio = max(0, min(1, (xInViewport - (bounds.width - edgeZone)) / edgeZone))
            autoScrollVelocity = maxSpeed * ratio
            startAutoScrollIfNeeded()
        } else {
            stopAutoScroll()
        }
    }

    private func startAutoScrollIfNeeded() {
        guard autoScrollLink == nil else { return }
        let proxy = DisplayLinkProxy(target: self)
        let link = CADisplayLink(target: proxy, selector: #selector(DisplayLinkProxy.tick(_:)))
        link.add(to: .main, forMode: .common)
        autoScrollLink = link
    }

    private func stopAutoScroll() {
        autoScrollLink?.invalidate()
        autoScrollLink = nil
        autoScrollVelocity = 0
        activeTouch = nil
    }

    fileprivate func stepAutoScroll(_ link: CADisplayLink) {
        guard isScrollEnabled, segmented.isActivelyTracking, autoScrollVelocity != 0 else {
            stopAutoScroll()
            return
        }
        let minOffset = -contentInset.left
        let maxOffset = max(minOffset, contentSize.width - bounds.width + contentInset.right)
        let dt = CGFloat(max(0, min(link.targetTimestamp - link.timestamp, 1.0 / 30.0)))
        guard dt > 0 else { return }
        let next = max(minOffset, min(maxOffset, contentOffset.x + autoScrollVelocity * dt))
        if abs(next - contentOffset.x) > 0.25 {
            contentOffset.x = next
            if let touch = activeTouch {
                segmented.nudgeTracking(touch: touch)
            }
        } else {
            stopAutoScroll()
        }
    }
}

/// Weak-target trampoline so `CADisplayLink` can never retain `TabsScrollView`.
@MainActor
private final class DisplayLinkProxy: NSObject {
    weak var target: TabsScrollView?

    init(target: TabsScrollView) {
        self.target = target
    }

    @objc func tick(_ link: CADisplayLink) {
        if let target {
            target.stepAutoScroll(link)
        } else {
            link.invalidate()
        }
    }
}

/// Thin `UISegmentedControl` subclass that tracks active touch/lens sessions cleanly and reports
/// finger position to its scroll container so dragging near an edge auto-scrolls offscreen tabs.
@MainActor
private final class LoupeSegmentedControl: UISegmentedControl {
    private(set) var isActivelyTracking = false
    var onTrackingMove: ((UITouch) -> Void)?
    var onTrackingEnd: (() -> Void)?

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        isActivelyTracking = true
        super.touchesBegan(touches, with: event)
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesMoved(touches, with: event)
        if isActivelyTracking, let touch = touches.first {
            onTrackingMove?(touch)
        }
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesEnded(touches, with: event)
        endActiveTracking()
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesCancelled(touches, with: event)
        endActiveTracking()
    }

    override func beginTracking(_ touch: UITouch, with event: UIEvent?) -> Bool {
        let begin = super.beginTracking(touch, with: event)
        if begin { isActivelyTracking = true }
        return begin
    }

    override func continueTracking(_ touch: UITouch, with event: UIEvent?) -> Bool {
        let keep = super.continueTracking(touch, with: event)
        if keep { onTrackingMove?(touch) }
        return keep
    }

    override func endTracking(_ touch: UITouch?, with event: UIEvent?) {
        super.endTracking(touch, with: event)
        endActiveTracking()
    }

    override func cancelTracking(with event: UIEvent?) {
        super.cancelTracking(with: event)
        endActiveTracking()
    }

    func nudgeTracking(touch: UITouch) {
        _ = super.continueTracking(touch, with: nil)
    }

    private func endActiveTracking() {
        guard isActivelyTracking else { return }
        isActivelyTracking = false
        onTrackingEnd?()
    }
}
