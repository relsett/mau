import SwiftUI
import UIKit

/// Mau's cat, the app icon's character: one picture for each moment. Light and dark are the
/// asset catalog's (the light one's white parts are greyer, so they hold on a light page).
enum Cat: String {
    /// The first screen.
    case hello = "CatHello"
    /// A question waits for you.
    case waiting = "CatWaiting"
    /// Something did not go.
    case error = "CatError"
    /// Nothing here yet.
    case thinking = "CatThinking"
    /// The computer does not answer.
    case asleep = "CatAsleep"
}

/// A still cat, as big as asked. A picture beside words that say what it means is hidden from
/// VoiceOver; one that stands for words (a status) says them.
struct CatImage: View {
    let cat: Cat
    var size: CGFloat
    var label: Text?

    var body: some View {
        Image(cat.rawValue)
            .resizable()
            .scaledToFit()
            .frame(width: size, height: size)
            .accessibilityHidden(label == nil)
            .accessibilityLabel(label ?? Text(verbatim: ""))
    }
}

/// The cat in motion, one sheet of frames per moment (24 a second):
/// - reading: it reads word by word and line by line and blinks at the end of a page, while the
///   agent works (144 frames);
/// - dozing: it waited, nods off, ears drooping, and wakes with a start, while a reply waits to
///   be read (168 frames).
/// The frames turn on a layer, like the spinner: no SwiftUI body runs per frame, the turn is
/// kept across the app going to the background, and put back if it is ever missing when the
/// view is on screen. The layer is one of its own under the view's: a list's
/// `prepareForReuse` strips the animations of every view in a cell, also of a card it
/// redraws in place on screen (a session that finished, in Recent), and nothing would put the
/// turn back there. Still with Reduce Motion, or when the status is only
/// the last thing the Mac said.
struct MovingCat: View {
    enum Moment: String {
        case reading = "CatReading"
        case dozing = "CatDozing"

        /// The sheet's columns; the rows follow from the frames.
        var columns: Int { self == .reading ? 12 : 14 }
        var count: Int { self == .reading ? 144 : 168 }
    }

    var moment: Moment
    var size: CGFloat
    var still = false
    /// Where in its turn the cat starts (0…1): cats side by side don't nod in step.
    var phase = 0.0
    var label: Text?
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        FramesView(frames: CatFrames.shared.frames(moment, dark: scheme == .dark),
                   moving: !still && !reduceMotion, phase: phase)
            .frame(width: size, height: size)
            .accessibilityElement()
            .accessibilityHidden(label == nil)
            .accessibilityLabel(label ?? Text(verbatim: ""))
    }
}

/// The cats' frames, cut from their sheets row by row: only the appearance the phone is in, and
/// always off the main thread (two sheets are some 20 MB of pixels). A cat whose frames are not
/// cut yet is empty for that moment and shows up when they are.
@MainActor @Observable
final class CatFrames {
    static let shared = CatFrames()

    private var dark: Bool?
    private var cut: [MovingCat.Moment: [CGImage]] = [:]

    /// The moment's frames for this appearance, or none while they are being cut.
    func frames(_ moment: MovingCat.Moment, dark: Bool) -> [CGImage] {
        guard self.dark == dark else {
            // Asked from a view's body: the switch waits until the update is over.
            Task { self.warm(dark: dark) }
            return []
        }
        return cut[moment] ?? []
    }

    /// Cuts both cats for the appearance the phone is in, in the background; the other
    /// appearance's frames are let go.
    func warm(dark: Bool = UIScreen.main.traitCollection.userInterfaceStyle == .dark) {
        guard self.dark != dark else { return }
        self.dark = dark
        cut = [:]
        let style: UIUserInterfaceStyle = dark ? .dark : .light
        Task.detached(priority: .userInitiated) {
            let made = [MovingCat.Moment.reading, .dozing].map { ($0, Self.make($0, style)) }
            await MainActor.run {
                guard self.dark == dark else { return }
                for (moment, frames) in made { self.cut[moment] = frames }
            }
        }
    }

    private nonisolated static func make(_ moment: MovingCat.Moment, _ style: UIUserInterfaceStyle) -> [CGImage] {
        let traits = UITraitCollection(userInterfaceStyle: style)
        guard let sheet = UIImage(named: moment.rawValue, in: nil, compatibleWith: traits),
              // Decoded once into memory here: frames cut from the catalog's lazy image would
              // decode the whole sheet again as they show.
              let decoded = sheet.preparingForDisplay()?.cgImage ?? sheet.cgImage else { return [] }
        let columns = moment.columns
        let side = decoded.width / columns
        return (0..<moment.count).compactMap { i in
            decoded.cropping(to: CGRect(x: (i % columns) * side, y: (i / columns) * side, width: side, height: side))
        }
    }
}

private struct FramesView: UIViewRepresentable {
    let frames: [CGImage]
    let moving: Bool
    let phase: Double

    func makeUIView(context: Context) -> FramesLayerView { FramesLayerView() }

    func updateUIView(_ view: FramesLayerView, context: Context) {
        view.show(frames, moving: moving, phase: phase)
    }

    /// As big as SwiftUI asks, not as big as the frames.
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: FramesLayerView, context: Context) -> CGSize? {
        CGSize(width: proposal.width ?? 0, height: proposal.height ?? 0)
    }
}

final class FramesLayerView: UIView {
    private var frames: [CGImage] = []
    private var moving = false
    private var phase = 0.0
    private static let key = "frames"
    /// The frames, on a layer UIKit does not clear the animations of (see `MovingCat`).
    private let turnLayer = CALayer()

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = .clear
        turnLayer.contentsGravity = .resizeAspect
        layer.addSublayer(turnLayer)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    /// The turn is on (for the tests).
    var turning: Bool { turnLayer.animation(forKey: Self.key) != nil }

    func show(_ frames: [CGImage], moving: Bool, phase: Double) {
        guard frames.first !== self.frames.first || moving != self.moving || phase != self.phase else { return play() }
        self.frames = frames
        self.moving = moving
        self.phase = phase
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        turnLayer.contents = frames.first
        CATransaction.commit()
        turnLayer.removeAnimation(forKey: Self.key)
        play()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        play()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        turnLayer.frame = bounds
        CATransaction.commit()
        play()
    }

    /// The turn, put on whenever it is missing and the view is on screen.
    private func play() {
        guard window != nil, moving, frames.count > 1, turnLayer.animation(forKey: Self.key) == nil else { return }
        let turn = CAKeyframeAnimation(keyPath: "contents")
        turn.values = frames
        turn.calculationMode = .discrete
        turn.duration = Double(frames.count) / 24
        turn.timeOffset = phase * turn.duration
        turn.repeatCount = .infinity
        turn.isRemovedOnCompletion = false
        turnLayer.add(turn, forKey: Self.key)
    }
}
