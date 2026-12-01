import ActivityKit
import SwiftUI
import WidgetKit

@main
struct MauLiveBundle: WidgetBundle {
    var body: some Widget { MauLive() }
}

/// The lock screen on the iPhone, a smaller summary on the watch's Smart Stack.
private struct LiveContent: View {
    @Environment(\.activityFamily) private var family
    let rows: [MauAttributes.Row]
    let usage: [MauAttributes.Usage]
    let stale: Bool

    var body: some View {
        switch family {
        case .small: LiveWatch(rows: rows, stale: stale)
        default: LiveLockScreen(rows: rows, usage: usage, stale: stale)
        }
    }
}

/// Agents on the lock screen and in the Dynamic Island: who works, who waits for you.
struct MauLive: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: MauAttributes.self) { context in
            // A tap opens the first session: the one that waits for you, when one does.
            LiveContent(rows: context.state.rows, usage: context.state.usage ?? [], stale: context.isStale)
                .activityBackgroundTint(nil)
                .widgetURL(context.state.rows.first.flatMap { LiveLink.url(session: $0.id) })
        } dynamicIsland: { context in
            let rows = context.state.rows
            let first = rows.first
            return DynamicIsland {
                // Beside the camera only what is short: the state, and how long or "Answer".
                DynamicIslandExpandedRegion(.leading) {
                    if let first { LiveDot(status: first.status).padding(.leading, 6) }
                }
                DynamicIslandExpandedRegion(.trailing, priority: 1) {
                    if let first { LiveSince(row: first, stale: context.isStale).fixedSize().padding(.trailing, 6) }
                }
                // Below, the whole width: the name, what it asks, the others, the limits.
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(alignment: .leading, spacing: 8) {
                        if let first {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(verbatim: PushKey.text(first.title))
                                    .font(.subheadline.weight(.semibold))
                                    .lineLimit(2)
                                if let d = first.detail.map(PushKey.text), !d.isEmpty {
                                    Text(verbatim: d)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(2)
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        ForEach(rows.dropFirst().prefix(2)) { LiveRow(row: $0, stale: context.isStale) }
                        if let usage = context.state.usage, !usage.isEmpty { LiveUsage(usage: usage) }
                    }
                    .padding(.horizontal, 6)
                }
            } compactLeading: {
                LiveDot(status: first?.status ?? "done")
            } compactTrailing: {
                if let first { LiveSince(row: first, width: 46, stale: context.isStale) }
            } minimal: {
                LiveDot(status: first?.status ?? "done")
            }
            .widgetURL(first.flatMap { LiveLink.url(session: $0.id) })
        }
        .supplementalActivityFamilies([.small])
    }
}
