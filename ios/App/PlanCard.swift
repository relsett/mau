import SwiftUI

/// The agent's plan, above the composer while steps remain: one line with the current step;
/// a tap shows them all.
struct PlanCard: View {
    let plan: [PlanStep]
    @State private var open = false

    static func shows(_ plan: [PlanStep]?) -> Bool {
        guard let plan, !plan.isEmpty else { return false }
        return plan.contains { $0.state != .done }
    }

    var body: some View {
        let done = plan.filter { $0.state == .done }.count
        let current = plan.first { $0.state == .active } ?? plan.first { $0.state == .pending }
        VStack(alignment: .leading, spacing: 8) {
            Button { withAnimation(.snappy) { open.toggle() } } label: {
                HStack(spacing: 10) {
                    Text(verbatim: "\(done)/\(plan.count)")
                        .font(.subheadline.monospacedDigit().weight(.semibold))
                        .foregroundStyle(.secondary)
                    Text(verbatim: current?.text ?? "")
                        .font(.subheadline)
                        .lineLimit(1)
                        .foregroundStyle(.primary)
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.up")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .rotationEffect(.degrees(open ? 180 : 0))
                }
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("plan")
            if open {
                PlanSteps(plan: plan)
                    .padding(.bottom, 10)
            }
        }
        .padding(.horizontal, 16)
        .glassCard()
    }
}

/// Every step of the plan, ticked off as they are done.
struct PlanSteps: View {
    let plan: [PlanStep]

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            ForEach(Array(plan.enumerated()), id: \.offset) { _, step in
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Image(systemName: step.state == .done ? "checkmark.circle.fill" : step.state == .active ? "circle.dotted" : "circle")
                        .font(.footnote)
                        .foregroundStyle(step.state == .active ? Color.primary : Color.secondary)
                    Text(verbatim: step.text)
                        .font(.footnote)
                        .foregroundStyle(step.state == .done ? .secondary : .primary)
                        .strikethrough(step.state == .done, color: .secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .accessibilityIdentifier("plan-steps")
    }

    /// "1/4 · Move colours to tokens": how far it is, and the step now.
    static func current(_ plan: [PlanStep]) -> String {
        let done = plan.filter { $0.state == .done }.count
        let now = plan.first { $0.state == .active } ?? plan.first { $0.state == .pending }
        return "\(done)/\(plan.count) · \(now?.text ?? "")"
    }
}
