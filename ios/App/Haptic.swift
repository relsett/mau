import UIKit

/// A tap you can feel for the actions that reach the agent: sending, answering, stopping.
enum Haptic {
    static func tap(_ style: UIImpactFeedbackGenerator.FeedbackStyle = .light) {
        UIImpactFeedbackGenerator(style: style).impactOccurred()
    }
}
