import SwiftUI
import UIKit

/// Something is on its way: a short arc that fades into its own tail and turns at an even
/// pace. The arc is drawn once and Core Animation turns it in the render server: no body runs
/// per frame (a clock-driven SwiftUI version cost a working chat a fifth of a core at 120 Hz),
/// and the turn never drags the layout along or stutters when the view moves.
struct Loader: View {
    var size: CGFloat = 16
    var color: Color = .secondary

    var body: some View {
        Spinner(color: UIColor(color), lineWidth: max(1.5, size * 0.13))
            .frame(width: size, height: size)
            .accessibilityElement()
            .accessibilityLabel(Text("Loading"))
    }
}

private struct Spinner: UIViewRepresentable {
    let color: UIColor
    let lineWidth: CGFloat

    func makeUIView(context: Context) -> SpinnerView { SpinnerView() }

    func updateUIView(_ view: SpinnerView, context: Context) {
        view.color = color
        view.lineWidth = lineWidth
    }
}

final class SpinnerView: UIView {
    private let turning = CALayer()
    private let gradient = CAGradientLayer()
    private let arc = CAShapeLayer()
    private static let period: CFTimeInterval = 1.1
    private static let sweep: CGFloat = 0.72

    var color: UIColor = .secondaryLabel { didSet { if color != oldValue { paint() } } }
    var lineWidth: CGFloat = 2 { didSet { if lineWidth != oldValue { setNeedsLayout() } } }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = .clear
        gradient.type = .conic
        gradient.startPoint = CGPoint(x: 0.5, y: 0.5)
        gradient.endPoint = CGPoint(x: 1, y: 0.5)
        gradient.locations = [0, NSNumber(value: Double(Self.sweep))]
        arc.fillColor = nil
        arc.strokeColor = UIColor.black.cgColor
        arc.lineCap = .round
        gradient.mask = arc
        turning.addSublayer(gradient)
        layer.addSublayer(turning)
        paint()
        // Light and dark resolve the colour anew.
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: SpinnerView, _: UITraitCollection) in view.paint() }
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        turning.frame = bounds
        gradient.frame = bounds
        arc.frame = bounds
        let r = (min(bounds.width, bounds.height) - lineWidth) / 2
        let center = CGPoint(x: bounds.midX, y: bounds.midY)
        arc.lineWidth = lineWidth
        arc.path = UIBezierPath(arcCenter: center, radius: max(0, r), startAngle: 0, endAngle: .pi * 2 * Self.sweep, clockwise: true).cgPath
        CATransaction.commit()
        spin()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        spin()
    }

    private func paint() {
        let c = color.resolvedColor(with: traitCollection)
        gradient.colors = [c.withAlphaComponent(0).cgColor, c.cgColor]
    }

    /// The turn, added once and kept across the app going to the background and back.
    private func spin() {
        guard window != nil, turning.animation(forKey: "turn") == nil else { return }
        let turn = CABasicAnimation(keyPath: "transform.rotation.z")
        turn.fromValue = 0
        turn.toValue = Double.pi * 2
        turn.duration = Self.period
        turn.repeatCount = .infinity
        turn.isRemovedOnCompletion = false
        turning.add(turn, forKey: "turn")
    }
}
