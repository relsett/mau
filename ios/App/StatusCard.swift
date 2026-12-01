import SwiftUI

/// What the agent is doing, just above the composer: working (with Stop beside it), and
/// what it left running in the background, which a tap lists. The one place for Stop.
struct StatusCard: View {
    @Environment(AppModel.self) private var model
    let store: SessionStore
    let status: Status
    /// The plan, while the agent works on it: its step under "Working…", all of it on a tap.
    var plan: [PlanStep]?
    @State private var open = false
    @State private var watching: BgTask?

    static func shows(_ store: SessionStore, _ status: Status) -> Bool {
        status == .working || !(store.meta?.background ?? []).isEmpty || store.gone
    }

    private var tasks: [BgTask] { store.meta?.background ?? [] }
    private var working: Bool { status == .working && !store.gone }
    private var steps: [PlanStep]? { working ? plan : nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                if tasks.isEmpty && steps == nil {
                    line.frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                } else {
                    Button { withAnimation(.snappy) { open.toggle() } } label: {
                        HStack(spacing: 10) {
                            line
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.up")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                                .rotationEffect(.degrees(open ? 180 : 0))
                        }
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier(steps != nil ? "plan" : "background")
                }
                if working && !model.lost(store.id) { stop }
            }
            if open, let steps {
                PlanSteps(plan: steps)
                    .padding(.top, 2)
                    .padding(.bottom, tasks.isEmpty ? 10 : 6)
                    .padding(.trailing, 10)
            }
            if open && !tasks.isEmpty {
                TimelineView(.periodic(from: .now, by: 30)) { ctx in
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(tasks.enumerated()), id: \.offset) { _, t in
                            Divider()
                            // A subagent opens its chat; a command or a watcher, its output.
                            Group {
                                if t.kind == "agent" && !t.call.isEmpty {
                                    NavigationLink(value: "\(store.id)#\(t.call)") { row(t, now: ctx.date) }
                                } else {
                                    Button { watching = t } label: { row(t, now: ctx.date) }
                                        .disabled(t.output == nil)
                                }
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("background-task")
                        }
                    }
                }
                .padding(.trailing, 10)
                .accessibilityIdentifier("background-tasks")
            }
        }
        .padding(.leading, 16)
        .padding(.trailing, 6)
        .glassCard()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(working ? "working" : "status")
        // Opened for the plan while it worked: the turn over, the card starts folded again.
        .onChange(of: steps == nil) { _, none in if none { open = false } }
        .sheet(item: Binding(get: { watching.map(Watched.init) }, set: { watching = $0?.task })) { w in
            TaskOutputView(task: w.task, store: store)
        }
    }

    /// One sign and a few words: "Working 42s · 2 in background".
    @ViewBuilder private var line: some View {
        HStack(spacing: 10) {
            if store.gone {
                Image(systemName: "moon.zzz").foregroundStyle(.secondary)
                Text("Session ended").foregroundStyle(.secondary)
            } else if working && model.lost(store.id) {
                Circle().fill(Color.secondary.opacity(0.5)).frame(width: 8, height: 8)
                Text("Cut off while working").foregroundStyle(.secondary)
            } else {
                MovingCat(moment: .reading, size: 36)
                if let steps {
                    VStack(alignment: .leading, spacing: 1) {
                        words.lineLimit(1)
                        Text(verbatim: PlanSteps.current(steps))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                } else {
                    words
                }
            }
        }
        .font(.subheadline)
        .lineLimit(2)
    }

    private var words: Text {
        let bg: Text? = tasks.isEmpty ? nil
            : tasks.count == 1 ? Text("In the background") + Text(verbatim: " · \(tasks[0].text)")
            : Text("\(tasks.count) in background")
        guard working else { return (bg ?? Text("")).foregroundColor(.primary) }
        // Our own words, not the agent's status line: it is in English and changes every second.
        let doing = store.stopping ? Text("Stopping…") : Text("Working…")
        guard let bg else { return doing.foregroundColor(.primary) }
        return doing.foregroundColor(.primary) + Text(verbatim: " · ").foregroundColor(.secondary) + bg.foregroundColor(.secondary)
    }

    private var stop: some View {
        Button {
            Haptic.tap(.rigid)
            model.stop(store)
        } label: {
            Group {
                if store.stopping { Loader(size: 14, color: Palette.danger) } else { Text("Stop") }
            }
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(Palette.danger)
            .padding(.horizontal, 16)
            .frame(minWidth: 64, minHeight: 34)
            .background(Palette.quiet, in: Capsule())
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(store.stopping)
        .accessibilityLabel("Stop")
        .accessibilityIdentifier("stop")
    }

    private struct Watched: Identifiable {
        let task: BgTask
        var id: String { task.call + task.text }
    }

    private func row(_ t: BgTask, now: Date) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: Self.icon(t.kind))
                .font(.footnote)
                .foregroundStyle(.secondary)
                .frame(width: 20)
            Text(verbatim: t.text)
                .font(.subheadline)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 6)
            Text(verbatim: Self.elapsed(t.sinceMs, now: now))
                .font(.footnote.monospacedDigit())
                .foregroundStyle(.secondary)
            Image(systemName: "chevron.right")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.tertiary)
        }
        .frame(minHeight: 44)
        .contentShape(Rectangle())
    }

    static func icon(_ kind: String) -> String {
        switch kind {
        case "agent": "person.2"
        case "monitor": "eye"
        default: "terminal"
        }
    }

    /// "3 min", "1 h 20 min".
    static func elapsed(_ ms: Int64, now: Date) -> String {
        let secs = max(0, now.timeIntervalSince1970 - Double(ms) / 1000)
        let units: Set<Duration.UnitsFormatStyle.Unit> = secs < 3600 ? [.minutes] : [.hours, .minutes]
        return Duration.seconds(secs).formatted(.units(allowed: units, width: .abbreviated))
    }
}
