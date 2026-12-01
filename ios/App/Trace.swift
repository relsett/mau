import Foundation
import UIKit

// Debug tooling: with MAU_TRACE=1, timed events, taps and what the app costs go to
// Documents/trace.txt.

extension AppModel {
    /// MAU_TRACE=1: timestamped events in Documents/trace.txt, to time a return to the app
    /// or follow the chat's scrolling on the phone (read it with devicectl). Written in batches:
    /// a write per scroll frame would itself make the list stutter.
    static func trace(_ event: @autoclosure () -> String) {
        guard tracing else { return }
        let line = "\(Date().formatted(.dateTime.hour().minute().second().secondFraction(.fractional(3)))) \(event())\n"
        Tracer.shared.add(line)
    }

    nonisolated static let tracing = ProcessInfo.processInfo.environment["MAU_TRACE"] == "1"
}

/// Collects trace lines and appends them to Documents/trace.txt about once a second.
private final class Tracer: @unchecked Sendable {
    static let shared = Tracer()
    private let lock = NSLock()
    private var pending = ""
    private var scheduled = false
    private let queue = DispatchQueue(label: "trace")
    private let url = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].appendingPathComponent("trace.txt")

    /// When the main thread last answered the heartbeat.
    private var mainSeen = Date()
    private var beat: DispatchSourceTimer?

    private init() {
        guard AppModel.tracing else { return }
        // Each launch starts the log over: it is read after a run, and one that grew over many
        // took devicectl minutes to copy.
        try? FileManager.default.removeItem(at: url)
        let t = DispatchSource.makeTimerSource(queue: queue)
        t.schedule(deadline: .now() + 1, repeating: 1)
        t.setEventHandler { [weak self] in self?.heartbeat() }
        t.resume()
        beat = t
    }

    private var cpuAt = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
    private var wallAt = DispatchTime.now().uptimeNanoseconds

    /// The process's memory as iOS counts it against its limit.
    private static func footprint() -> Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let r = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) }
        }
        return r == KERN_SUCCESS ? Double(info.phys_footprint) / 1_048_576 : 0
    }

    /// Once a second: what the app costs (CPU of one core, memory), and a line when the main
    /// thread has not answered for a while (a hang).
    private func heartbeat() {
        lock.lock()
        let lag = Date().timeIntervalSince(mainSeen)
        lock.unlock()
        let cpu = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID), wall = DispatchTime.now().uptimeNanoseconds
        let pct = Double(cpu - cpuAt) / Double(max(1, wall - wallAt)) * 100
        (cpuAt, wallAt) = (cpu, wall)
        add("\(Date().formatted(.dateTime.hour().minute().second())) res cpu=\(String(format: "%.1f", pct))% mem=\(String(format: "%.0f", Self.footprint()))MB\n")
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.lock.lock(); self.mainSeen = Date(); self.lock.unlock()
        }
        let t = Date().formatted(.dateTime.hour().minute().second().secondFraction(.fractional(3)))
        if lag > 1.5 { add("\(t) main thread silent for \(String(format: "%.0f", lag - 1)) s\n") }
        flush()
    }

    func add(_ line: String) {
        lock.lock()
        pending += line
        let start = !scheduled
        scheduled = true
        lock.unlock()
        if start && beat == nil { queue.asyncAfter(deadline: .now() + 0.5) { self.flush() } }
    }

    private func flush() {
        lock.lock()
        let text = pending
        pending = ""
        scheduled = false
        lock.unlock()
        let data = Data(text.utf8)
        if let h = try? FileHandle(forWritingTo: url) {
            h.seekToEndOfFile()
            h.write(data)
            try? h.close()
        } else {
            try? data.write(to: url)
        }
    }
}

/// MAU_TRACE=1: every tap in the window, with the views it hit, into the trace.
@MainActor final class TapTrace: NSObject, UIGestureRecognizerDelegate {
    static let shared = TapTrace()

    static func install() {
        guard AppModel.tracing else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
            for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                for window in scene.windows {
                    let tap = UITapGestureRecognizer(target: shared, action: #selector(tapped(_:)))
                    tap.cancelsTouchesInView = false
                    tap.delaysTouchesEnded = false
                    tap.delegate = shared
                    window.addGestureRecognizer(tap)
                }
            }
        }
    }

    @objc private func tapped(_ g: UITapGestureRecognizer) {
        guard let window = g.view as? UIWindow else { return }
        let p = g.location(in: window)
        var chain: [String] = []
        var v = window.hitTest(p, with: nil)
        while let view = v, chain.count < 8 {
            chain.append(String(describing: type(of: view)))
            v = view.superview
        }
        AppModel.trace("touch \(Int(p.x)),\(Int(p.y)) hit \(chain.joined(separator: " < "))")
    }

    nonisolated func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }
}
