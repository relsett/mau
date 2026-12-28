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

extension AgentUsage {
    /// What the computer calls it, else the agent's own name.
    @MainActor var title: String { name.map(Catalog.shared.word) ?? Format.agent(agent) }

    /// The limit that runs out first.
    var tightest: Limit? { limits.max { $0.usedPct < $1.usedPct } }
}

extension Limit {
    /// "Gemini · Week", "5 hours".
    @MainActor var title: String {
        [scope, name.map(Catalog.shared.word) ?? LimitName.short(label)].compactMap { $0 }.joined(separator: " · ")
    }

    var leftPct: Double { 100 - min(max(usedPct, 0), 100) }

    /// "39%", or as the computer says it: "$6".
    var leftText: String { left ?? "\(Int(leftPct.rounded()))%" }
}

struct Meter: View {
    let title: Text
    /// How full the bar is, 0–100.
    let share: Double
    let color: Color
    let value: String
    var note: Text?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                title.font(.subheadline)
                Spacer()
                if let note { note.font(.caption).foregroundStyle(.secondary) }
                Text(verbatim: value).font(.subheadline.monospacedDigit().weight(.semibold))
            }
            GeometryReader { g in
                ZStack(alignment: .leading) {
                    Capsule().fill(Palette.quiet)
                    Capsule().fill(color)
                        .frame(width: max(8, g.size.width * min(max(share, 0), 100) / 100))
                }
            }
            .frame(height: 8)
        }
    }
}

/// What is left of each account at the top of the sessions list, by the limit that runs out
/// first: "Claude 39%  Codex 12%". Whatever the computer sends is drawn, in its order; more
/// than fits scrolls sideways. A tap opens them all.
struct LimitsLine: View {
    let usage: [AgentUsage]
    let open: () -> Void

    var body: some View {
        ScrollView(.horizontal) {
            Button(action: open) {
                HStack(spacing: 18) {
                    ForEach(usage, id: \.agent) { u in
                        if let l = u.tightest {
                            HStack(spacing: 6) {
                                UsageRing(used: l.leftPct, color: Usage.color(l.usedPct), size: 14)
                                Text(verbatim: u.title).foregroundStyle(.secondary)
                                Text(verbatim: l.leftText).monospacedDigit().fontWeight(.semibold).foregroundStyle(.primary)
                            }
                        }
                    }
                }
                .font(.footnote)
                .lineLimit(1)
                .padding(.horizontal, 20)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(Text("Left") + Text(verbatim: ": " + usage.compactMap { u in u.tightest.map { "\(u.title) \($0.leftText)" } }.joined(separator: ", ")))
            .accessibilityIdentifier("usage")
        }
        .scrollIndicators(.hidden)
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
    }
}

/// Every limit of every account, when it resets, and what the computer counts beside them.
struct LimitsView: View {
    let usage: [AgentUsage]
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                ForEach(usage, id: \.agent) { u in
                    Section {
                        ForEach(u.limits, id: \.label) { l in
                            Meter(title: Text(verbatim: l.title), share: l.leftPct, color: Usage.color(l.usedPct), value: l.leftText, note: Usage.resets(l.resetsMs))
                                .padding(.vertical, 2)
                                .accessibilityElement(children: .combine)
                                .accessibilityIdentifier("limit")
                        }
                        ForEach(u.counts, id: \.name) { c in
                            LabeledContent {
                                Text(c.value, format: .number.notation(.compactName)).monospacedDigit()
                            } label: {
                                Text(verbatim: Catalog.shared.word(c.name))
                            }
                            .font(.subheadline)
                        }
                    } header: {
                        Text(verbatim: u.title)
                    }
                }
            }
            .navigationTitle("Left")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }.accessibilityIdentifier("limits-done")
                }
            }
        }
        .presentationDetents([.medium, .large])
        .accessibilityIdentifier("limits")
    }
}
