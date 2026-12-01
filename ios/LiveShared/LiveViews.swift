import SwiftUI

/// What the Live Activity shows (the widget extension; the app uses it for demo screenshots).
struct LiveLockScreen: View {
    let rows: [MauAttributes.Row]
    var usage: [MauAttributes.Usage] = []
    /// No word from the Mac for a while: what it shows may be over.
    var stale = false

    var body: some View {
        VStack(spacing: 6) {
            // iOS gives the lock screen about 160 points: titles get two lines only when few.
            ForEach(rows.prefix(3)) { row in
                LiveRow(row: row, titleLines: rows.count >= 3 ? 1 : 2, stale: stale)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 7)
                    .background(Color.primary.opacity(0.07), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            }
            if !usage.isEmpty {
                LiveUsage(usage: usage)
                    .padding(.top, 2)
            }
        }
        .padding(12)
    }
}

/// On the watch's Smart Stack: how many work and wait, the first two, the limits.
/// On the watch's Smart Stack (about 160–205 by 70–90 points): how many work and wait, then
/// the first two by name. The limits stay on the iPhone: they do not fit beside the names.
struct LiveWatch: View {
    let rows: [MauAttributes.Row]
    var stale = false

    var body: some View {
        let working = rows.filter { $0.status == "working" }.count
        let waiting = rows.filter { $0.status == "blocked" }.count
        if rows.count == 1, let row = rows.first {
            // One session: what it does, and its whole name.
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    LiveDot(status: row.status)
                    switch row.status {
                    case "working": Text("Working")
                    case "blocked": Text("Answer").foregroundStyle(Palette.attention)
                    default: Text("Done")
                    }
                    Spacer(minLength: 2)
                    if row.status == "working" && !stale {
                        Text(timerInterval: row.sinceDate...Date.distantFuture, countsDown: false)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.trailing)
                            .frame(width: 52, alignment: .trailing)
                    }
                }
                .font(.headline)
                Text(verbatim: PushKey.text(row.title))
                    .font(.footnote)
                    .lineLimit(2)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        } else {
            several(working: working, waiting: waiting)
        }
    }

    private func several(working: Int, waiting: Int) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 10) {
                if waiting > 0 { count(waiting, status: "blocked") }
                if working > 0 { count(working, status: "working") }
                if working == 0 && waiting == 0 {
                    Label { Text("Done") } icon: { LiveDot(status: "done") }
                        .font(.headline)
                }
                Spacer(minLength: 0)
            }
            ForEach(rows.prefix(2)) { row in
                HStack(spacing: 6) {
                    Circle().fill(Self.color(row.status)).frame(width: 6, height: 6)
                    Text(verbatim: PushKey.text(row.title))
                        .lineLimit(1)
                    Spacer(minLength: 2)
                    if row.status == "working" && !stale {
                        Text(timerInterval: row.sinceDate...Date.distantFuture, countsDown: false)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.trailing)
                            .frame(width: 38, alignment: .trailing)
                    }
                }
                .font(.footnote)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func count(_ n: Int, status: String) -> some View {
        HStack(spacing: 4) {
            LiveDot(status: status)
            Text(verbatim: "\(n)")
        }
        .font(.headline.monospacedDigit())
    }

    static func color(_ status: String) -> Color {
        switch status {
        case "working": .secondary
        case "blocked": Palette.attention
        default: Palette.added
        }
    }
}

/// One session: what it is, what it needs, how long.
struct LiveRow: View {
    let row: MauAttributes.Row
    var titleLines = 1
    var stale = false

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            LiveDot(status: row.status)
                .padding(.top, 1)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: PushKey.text(row.title))
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(titleLines)
                if let d = row.detail.map(PushKey.text), !d.isEmpty {
                    Text(verbatim: d)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 6)
            LiveSince(row: row, stale: stale)
        }
    }
}

/// The limits in one quiet line: "Claude 5h 34% · Week 61%".
struct LiveUsage: View {
    let usage: [MauAttributes.Usage]

    var body: some View {
        let agents = usage.reduce(into: [String]()) { if !$0.contains($1.agent) { $0.append($1.agent) } }
        HStack(spacing: 14) {
            ForEach(agents, id: \.self) { agent in
                HStack(spacing: 6) {
                    Text(verbatim: agent == "codex" ? "Codex" : "Claude")
                        .font(.caption2.weight(.semibold))
                    ForEach(usage.filter { $0.agent == agent }, id: \.label) { u in
                        HStack(spacing: 3) {
                            UsageRing(used: u.used, color: u.used >= 90 ? Palette.danger : u.used >= 75 ? Palette.attention : Color.secondary)
                            Text(verbatim: "\(LimitName.short(u.label)) \(Int(u.used.rounded()))%")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
            Spacer(minLength: 0)
        }
        .lineLimit(1)
        .minimumScaleFactor(0.8)
        .padding(.horizontal, 4)
    }
}

struct LiveSince: View {
    let row: MauAttributes.Row
    /// What a running timer may take.
    var width: CGFloat = 62
    /// No word from the Mac for a while: a timer would count on for a turn that may be over.
    var stale = false

    var body: some View {
        switch row.status {
        case "working" where stale:
            Text(verbatim: "…").font(.subheadline).foregroundStyle(.secondary)
                .frame(width: width, alignment: .trailing)
        case "working":
            // A timer text takes all the width it is offered (room for its longest form):
            // held to what "1:23:45" needs, the name gets the rest.
            Text(timerInterval: row.sinceDate...Date.distantFuture, countsDown: false)
                .font(.subheadline.monospacedDigit())
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.trailing)
                .frame(width: width, alignment: .trailing)
        case "blocked":
            Text("Answer").font(.subheadline.weight(.semibold)).foregroundStyle(Palette.attention)
        default:
            Text("Done").font(.subheadline).foregroundStyle(.secondary)
        }
    }
}

struct LiveDot: View {
    let status: String

    var body: some View {
        switch status {
        case "working":
            // The app's arc, standing still: a Live Activity cannot turn it.
            Circle()
                .trim(from: 0, to: 0.72)
                .stroke(Color.secondary, style: StrokeStyle(lineWidth: 2, lineCap: .round))
                .rotationEffect(.degrees(-90))
                .frame(width: 13, height: 13)
                .padding(2)
                .accessibilityElement()
                .accessibilityLabel(Text("Working"))
        case "blocked":
            Image(systemName: "questionmark.circle.fill").foregroundStyle(Palette.attention)
                .accessibilityLabel(Text("Waiting for you"))
        default:
            Image(systemName: "checkmark.circle.fill").foregroundStyle(Palette.added)
                .accessibilityLabel(Text("Done"))
        }
    }
}
