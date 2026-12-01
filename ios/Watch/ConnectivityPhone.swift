import Foundation
import WatchConnectivity

/// The real phone, over WatchConnectivity.
@MainActor
final class ConnectivityPhone: WatchPhone {
    func activated() async -> Bool {
        await Self.activated()
    }

    func ask(_ m: WatchMessage, within limit: Duration) async throws -> WatchMessage? {
        try await Self.ask(m.dictionary, within: limit)
    }

    /// WatchConnectivity is up (it activates a moment after launch).
    static func activated() async -> Bool {
        for _ in 0..<30 {
            if WCSession.default.activationState == .activated { return true }
            try? await Task.sleep(for: .milliseconds(100))
        }
        return WCSession.default.activationState == .activated
    }

    /// Sends and waits for the reply, `limit` at most: WatchConnectivity may take long to give
    /// up, and the screens' polling must not stall on it.
    nonisolated private static func ask(_ d: [String: Any], within limit: Duration) async throws -> WatchMessage? {
        nonisolated(unsafe) let message = d
        let reply = Reply()
        return try await withCheckedThrowingContinuation { (c: CheckedContinuation<WatchMessage?, Error>) in
            reply.wait(c, timeout: Task {
                try? await Task.sleep(for: limit)
                if !Task.isCancelled { reply.resume(.failure(PhoneTimedOut())) }
            })
            WCSession.default.sendMessage(message, replyHandler: { reply.resume(.success(WatchMessage($0))) },
                                          errorHandler: { error in
                let missing = (error as? WCError)?.code == .companionAppNotInstalled
                reply.resume(.failure(missing ? PhoneAppMissing() : error))
            })
        }
    }

    /// The reply or the time limit, whichever comes first.
    private final class Reply: @unchecked Sendable {
        private let lock = NSLock()
        private var c: CheckedContinuation<WatchMessage?, Error>?
        private var timeout: Task<Void, Never>?

        func wait(_ c: CheckedContinuation<WatchMessage?, Error>, timeout: Task<Void, Never>) {
            lock.withLock {
                self.c = c
                self.timeout = timeout
            }
        }

        func resume(_ result: Result<WatchMessage?, Error>) {
            let (c, timeout) = lock.withLock { () -> (CheckedContinuation<WatchMessage?, Error>?, Task<Void, Never>?) in
                defer { self.c = nil; self.timeout = nil }
                return (self.c, self.timeout)
            }
            timeout?.cancel()
            c?.resume(with: result)
        }
    }
}
