import SwiftUI

/// A background command's or watcher's output as Claude Code writes it, live: its last lines
/// every second, with how long it has run.
struct TaskOutputView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let task: BgTask
    let store: SessionStore
    @State private var text: String?
    @State private var failed: String?

    /// Still in the session's background list.
    private var running: Bool { store.meta?.background.contains { $0.call == task.call } ?? false }

    var body: some View {
        NavigationStack {
            ScrollView {
                Group {
                    if let text, !text.isEmpty {
                        Text(verbatim: text)
                            .font(.caption.monospaced())
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .accessibilityIdentifier("task-output")
                    } else if let failed {
                        Text(verbatim: failed).font(.footnote).foregroundStyle(.secondary)
                    } else if text != nil {
                        // Some tasks only wait and print at the end: say what they wait on.
                        VStack(alignment: .leading, spacing: 10) {
                            Text("No output").font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                            if let command = task.command {
                                Text(verbatim: command)
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .padding(10)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .background(Palette.sunken, in: RoundedRectangle(cornerRadius: Radius.inner, style: .continuous))
                                    .accessibilityIdentifier("task-command")
                            }
                        }
                    } else {
                        Loader(size: 22).frame(maxWidth: .infinity, minHeight: 120)
                    }
                }
                .padding(16)
            }
            .defaultScrollAnchor(.bottom)
            .safeAreaInset(edge: .top, spacing: 0) {
                HStack(spacing: 10) {
                    if running {
                        Loader(size: 14)
                        Text(timerInterval: Date(timeIntervalSince1970: Double(task.sinceMs) / 1000)...Date.distantFuture, countsDown: false)
                            .font(.footnote.monospacedDigit().weight(.semibold))
                            .foregroundStyle(.primary)
                    } else {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(Palette.added)
                        Text("Finished").font(.footnote.weight(.semibold))
                    }
                    Spacer()
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 8)
                .background(.bar)
            }
            .navigationTitle(Text(verbatim: task.text))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
        .task {
            guard let path = task.output else { return }
            while !Task.isCancelled {
                do {
                    text = try await model.taskOutput(path)
                    failed = nil
                } catch {
                    failed = error.userMessage
                }
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }
}
