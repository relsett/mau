import SwiftUI

// The plan limits and the context, as the app shows them.

enum Usage {
    static func color(_ used: Double) -> Color {
        used >= 90 ? Palette.danger : used >= 75 ? Palette.attention : Palette.accent
    }

    /// "14:00" today, "Fri 01:00" later.
    static func resets(_ ms: Int64) -> Text? {
        guard ms > 0 else { return nil }
        let date = Date(timeIntervalSince1970: Double(ms) / 1000)
        let sameDay = Calendar.current.isDate(date, inSameDayAs: .now)
        let when = sameDay ? date.formatted(.dateTime.hour().minute()) : date.formatted(.dateTime.weekday(.abbreviated).hour().minute())
        return Text("resets \(when)")
    }
}

extension LimitName {
    /// "7d" → "the weekly limit" / "недельного лимита", "5h" → "the 5-hour limit" / "лимита на
    /// 5 часов": the limit inside a sentence.
    static func phrase(_ label: String) -> String {
        guard let unit = label.last, let n = Int(label.dropLast()) else { return String(localized: "the \(label) limit") }
        switch unit {
        case "h": return String(localized: "the \(n)-hour limit")
        case "d": return n == 7 ? String(localized: "the weekly limit") : String(localized: "the \(n)-day limit")
        default: return String(localized: "the \(label) limit")
        }
    }
}

struct Meter: View {
    let title: Text
    let used: Double
    let note: Text?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                title.font(.subheadline)
                Spacer()
                if let note { note.font(.caption).foregroundStyle(.secondary) }
                Text(verbatim: "\(Int(used.rounded()))%").font(.subheadline.monospacedDigit().weight(.semibold))
            }
            GeometryReader { g in
                ZStack(alignment: .leading) {
                    Capsule().fill(Palette.quiet)
                    Capsule().fill(Usage.color(used))
                        .frame(width: max(8, g.size.width * min(max(used, 0), 100) / 100))
                }
            }
            .frame(height: 8)
        }
    }
}

/// The accounts' limits at the top of the sessions list, only once one runs low (75%):
/// "Codex has used 88% of the weekly limit · resets Sun 01:00".
struct LimitsLine: View {
    let usage: [AgentUsage]

    static func shows(_ usage: [AgentUsage]) -> Bool {
        usage.contains { $0.limits.contains { $0.usedPct >= 75 } }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(usage, id: \.agent) { u in
                ForEach(u.limits.filter { $0.usedPct >= 75 }, id: \.label) { l in
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Image(systemName: "gauge.with.dots.needle.67percent")
                            .foregroundStyle(Usage.color(l.usedPct))
                        // One text, so a long line wraps as a sentence, not in columns.
                        Text("\(Format.agent(u.agent)) has used \(Text(verbatim: "\(Int(l.usedPct.rounded()))%").foregroundColor(Usage.color(l.usedPct)).bold()) of \(LimitName.phrase(l.label))")
                            + (Usage.resets(l.resetsMs).map { Text(verbatim: " · ") + $0 } ?? Text(verbatim: ""))
                    }
                }
            }
        }
        .font(.footnote)
        .foregroundStyle(.secondary)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("usage")
    }
}
