import Foundation

/// How the phone's link to the Mac stands, as the phone tells the watch (`WatchSessions.link`).
enum MacLink: String, Sendable {
    case fine
    /// The phone is on its way to the Mac.
    case connecting
    /// Connected; the list is the phone's copy until the Mac sends its own.
    case updating
    /// The phone's last try to reach the Mac failed (the Mac asleep, no network, the relay
    /// down): it tries again.
    case offline
    /// The Mac has not answered for a while: the list may be old.
    case lost
    /// The phone is not paired with a Mac (or the Mac forgot it).
    case unpaired
}

/// What the watch knows of the way to the sessions: the phone, and the phone's link to the Mac.
/// Decides the one line the watch says about it, so that a single missed answer (the phone's
/// app still waking up) does not read as "iPhone is not reachable".
struct WatchReach: Equatable, Sendable {
    enum Problem: Equatable, Sendable {
        /// The phone did not answer.
        case phoneAway
        /// Mau is not on the phone.
        case notInstalled
        /// The phone answered with this.
        case phoneSays(String)
    }

    /// What to say, if anything.
    enum Line: Equatable, Sendable {
        /// Nothing to show yet, and nothing wrong yet: a spinner.
        case waiting
        case phoneAway
        case notInstalled
        case phoneSays(String)
        case mac(MacLink)
    }

    /// Asks in a row that the phone did not answer.
    private(set) var failures = 0
    private(set) var problem: Problem?

    /// Missed answers in a row before the watch says the phone is away.
    static let patience = 2

    mutating func succeeded() {
        failures = 0
        problem = nil
    }

    /// Misses count in a row of one kind: what the phone said before is not a miss.
    mutating func failed(_ p: Problem) {
        failures = p == problem ? failures + 1 : 1
        problem = p
    }

    /// `hasList`: there is a list to show (from the last answer or what the phone left).
    /// `mac`: the link the phone reported with it.
    func line(hasList: Bool, mac: MacLink?) -> Line? {
        switch problem {
        case .phoneSays(let text): return .phoneSays(text)
        case .notInstalled: return .notInstalled
        case .phoneAway where failures >= Self.patience: return .phoneAway
        case .phoneAway, nil: break
        }
        if let mac, mac != .fine { return .mac(mac) }
        return hasList ? nil : .waiting
    }
}

extension WatchReach.Line {
    /// Something is wrong (as against on its way).
    var isProblem: Bool {
        switch self {
        case .waiting, .mac(.connecting), .mac(.updating): false
        default: true
        }
    }
}
