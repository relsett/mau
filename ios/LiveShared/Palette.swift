import SwiftUI
import UIKit

/// Mau's colours, one set for the app and the Live Activity. Blue is only for what you press
/// and for your own messages; the one warm colour means "you are needed".
enum Palette {
    /// What you press, and your messages.
    static let accent = dynamic(light: 0x1F57E8, dark: 0x5485FF)
    /// The accent under white words (your messages, the main button): deeper in the dark, where
    /// the accent itself is light enough to read on the page but too light for white on it.
    static let fill = dynamic(light: 0x1F57E8, dark: 0x3366F0)
    /// The agent waits for you; a limit is close.
    static let attention = dynamic(light: 0xE07A12, dark: 0xFF9F43)
    /// Something failed; Stop; a removed line.
    static let danger = dynamic(light: 0xE5484D, dark: 0xFF6369)
    /// An added line, a finished task.
    static let added = dynamic(light: 0x2B9A5A, dark: 0x4CC38A)

    /// The page under everything.
    static let page = dynamic(light: 0xECEDF1, dark: 0x111113)
    /// A card on the page: a session, the agent's message.
    static let surface = dynamic(light: 0xFFFFFF, dark: 0x1F1F22)
    /// Set into a surface or the page: code, steps, a quiet button.
    static let sunken = dynamic(light: 0xE3E5EA, dark: 0x19191C)

    /// A quiet button or a block set into glass.
    static let quiet = Color.primary.opacity(0.07)

    private static func dynamic(light: UInt32, dark: UInt32) -> Color {
        Color(UIColor { $0.userInterfaceStyle == .dark ? UIColor(hex: dark) : UIColor(hex: light) })
    }
}

/// Two corner radii: inside a card, and the card itself. Everything else is a capsule.
enum Radius {
    static let inner: CGFloat = 12
    static let card: CGFloat = 18
}

private extension UIColor {
    convenience init(hex: UInt32) {
        self.init(red: CGFloat(hex >> 16 & 0xFF) / 255, green: CGFloat(hex >> 8 & 0xFF) / 255,
                  blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
    }
}
