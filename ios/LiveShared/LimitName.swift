import SwiftUI

// Shared by the app, the Live Activity and the watch (project.yml lists this file for each).

/// A plan limit's window in words: "5h", "7d" as the Mac names them.
enum LimitName {
    /// "5h" → "5h" / "5ч", "7d" → "7d" / "7д": the shortest that still says which window.
    static func short(_ label: String) -> String {
        guard let unit = label.last, let n = Int(label.dropLast()) else { return label }
        switch unit {
        case "h": return String(localized: "\(n)h")
        case "d": return String(localized: "\(n)d")
        default: return label
        }
    }
}

/// How much of a limit is used, as a small ring: full at 100%, starting at the top.
struct UsageRing: View {
    let used: Double
    let color: Color
    var track: Color = Color.primary.opacity(0.15)
    var size: CGFloat = 10

    var body: some View {
        ZStack {
            Circle().stroke(track, lineWidth: 2)
            Circle().trim(from: 0, to: max(0.02, min(used, 100) / 100))
                .stroke(color, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}
