import Foundation

/// The phone as the watch's sessions and chats reach it: WatchConnectivity on the watch
/// (`ConnectivityPhone`), a stand-in in tests and in the watch's demo.
@MainActor
protocol WatchPhone: AnyObject {
    /// WatchConnectivity is up. At launch it comes a moment later: this waits that long.
    func activated() async -> Bool
    /// Sends and waits for the reply, `limit` at most. Throws `PhoneAppMissing` when Mau is not
    /// on the phone, anything else when the phone did not answer.
    func ask(_ m: WatchMessage, within limit: Duration) async throws -> WatchMessage?
}

/// Mau is not on the phone.
struct PhoneAppMissing: Error {}

/// The phone did not answer in time.
struct PhoneTimedOut: Error {}
