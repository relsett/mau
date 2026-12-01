import Foundation

/// A recorded reply on its way to the phone, two ways at once: as a file the system hands over
/// whenever it can (a backup, started first), and straight away, tried again and again while
/// the watch app runs. Whichever lands first; the phone takes a take once (by its id), and once
/// it is through straight away the file is called off. The phone and the watch app ship in one
/// bundle, so every phone that gets both knows to take it once.
///
/// A single failed try used to leave it to the file at once, and the file waits for Mau to be
/// opened on the phone: "Open Mau on iPhone" with the phone right there. A take often ends on a
/// pause, the wrist already down, when watchOS calls the phone out of reach for a moment.
@MainActor
struct TakeDelivery {
    enum Outcome: Equatable {
        /// The phone took it straight away; the file is called off.
        case direct
        /// Left to the file, which waits for the phone.
        case file
        /// Dropped on the watch: the file is called off too.
        case dropped
        /// Neither: no file could be made and the phone never took it.
        case lost
    }

    /// The phone answers now.
    var reachable: () -> Bool
    /// One message, sent straight away; returns once the phone has it.
    var send: (WatchMessage) async throws -> Void
    /// Starts the file; returns how to call it off, nil when there is no file.
    var backup: (Data, WatchMessage) -> (() -> Void)?
    /// Between tries.
    var retry: Duration = .seconds(1)
    /// Every this many tries, sent even while the phone seems out of reach: reachability lags,
    /// and a message wakes the phone's app.
    var blindEvery = 3
    /// Not through straight away after this long: it is said to wait for the phone.
    var patience: Duration = .seconds(15)
    /// Straight away is tried this long; the file goes on waiting after.
    var limit: Duration = .seconds(60)

    /// `waiting` is called once, when patience runs out with a file on its way. `wanted` false
    /// (dropped on the watch) stops the tries and calls the file off; `callOff` hands the
    /// caller the way to call it off itself meanwhile.
    func run(_ audio: Data, id: String, session: String?, waiting: () -> Void, wanted: () -> Bool,
             callOff hand: (@escaping () -> Void) -> Void = { _ in }) async -> Outcome {
        let callOff = backup(audio, WatchMessage(op: .audio, id: id, session: session))
        if let callOff { hand(callOff) }
        let size = WatchMessage.partSize
        let count = max(1, (audio.count + size - 1) / size)
        let clock = ContinuousClock()
        let start = clock.now
        var said = false
        var tries = 0
        while wanted() {
            tries += 1
            if reachable() || tries % blindEvery == 0 {
                do {
                    for i in 0..<count {
                        let chunk = audio.subdata(in: (i * size)..<min(audio.count, (i + 1) * size))
                        try await send(WatchMessage(op: .audio, id: id, part: i, parts: count, data: chunk, session: session))
                    }
                    callOff?()
                    return .direct
                } catch {}
            }
            let waited = clock.now - start
            if !said, waited >= patience, callOff != nil {
                said = true
                waiting()
            }
            if waited >= limit {
                guard callOff != nil else { return .lost }
                if !said { waiting() }
                return .file
            }
            try? await Task.sleep(for: retry)
        }
        callOff?()
        return .dropped
    }
}
