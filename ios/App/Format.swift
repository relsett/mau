import Foundation

/// Small presentation helpers shared by the screens.
enum Format {
    /// Agent titles carry a status glyph in front ("✳ Fix login", "⠂ Fix login"); the row
    /// already shows status, so drop anything before the first letter or digit.
    static func title(_ raw: String) -> String {
        let trimmed = raw.drop { !$0.isLetter && !$0.isNumber }
        let s = String(trimmed).trimmingCharacters(in: .whitespacesAndNewlines)
        return s.isEmpty ? raw.trimmingCharacters(in: .whitespacesAndNewlines) : s
    }

    static func folder(_ path: String) -> String {
        let name = (path as NSString).lastPathComponent
        return name.isEmpty ? path : name
    }

    /// "/Users/me/src/app" → "~/src/app" (the Mac's home, not the phone's).
    static func shortPath(_ path: String) -> String {
        guard let m = path.firstMatch(of: /^\/(Users|home)\/[^\/]+/) else { return path }
        return "~" + path[m.range.upperBound...]
    }

    static func agent(_ raw: String) -> String {
        switch raw.lowercased() {
        case "claude": "Claude"
        case "codex": "Codex"
        case "omp": "Oh My Pi"
        default: raw.prefix(1).uppercased() + raw.dropFirst()
        }
    }

    static func age(_ ms: Int64, now: Date = .now) -> String {
        guard ms > 0 else { return "" }
        let date = Date(timeIntervalSince1970: TimeInterval(ms) / 1000)
        let secs = now.timeIntervalSince(date)
        if secs < 60 { return String(localized: "now") }
        // "5 min", "2 hr", "3 days": how long ago, without "ago" (the relative style says
        // "-1 ч" in Russian).
        let unit: Duration.UnitsFormatStyle.Unit
        switch secs {
        case ..<3600: unit = .minutes
        case ..<86_400: unit = .hours
        case ..<(7 * 86_400): unit = .days
        default: return date.formatted(.dateTime.day().month(.abbreviated))
        }
        return Duration.seconds(secs).formatted(.units(allowed: [unit], width: .abbreviated, maximumUnitCount: 1, fractionalPart: .hide(rounded: .down)))
    }

    static func slashCommands(agent: String) -> [String] {
        switch agent.lowercased() {
        case "codex": ["/new", "/compact", "/model", "/status", "/review", "/init", "/approvals"]
        default: ["/clear", "/compact", "/model", "/resume", "/cost", "/context", "/review", "/init"]
        }
    }
}

extension SessionInfo {
    /// What the list sorts by: the last message, else the last output.
    var sortMs: Int64 { lastMessageMs > 0 ? lastMessageMs : activityMs }
}
