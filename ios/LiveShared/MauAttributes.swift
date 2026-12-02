import ActivityKit
import Foundation

/// The Live Activity the Mac runs by push: the agents that work or wait for you. Field names
/// match the content-state the Mac sends (host/src/push.rs `Row`).
struct MauAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        var rows: [Row]
        /// The accounts' limits (absent from older Macs).
        var usage: [Usage]?
    }

    struct Usage: Codable, Hashable {
        /// The agent's id ("claude"); its name is the app's (`AgentNames`).
        var agent: String
        /// "5h", "7d".
        var label: String
        /// 0–100.
        var used: Double
    }

    struct Row: Codable, Hashable, Identifiable {
        var id: String
        var title: String
        /// "working", "blocked" or "done".
        var status: String
        var detail: String?
        /// Unix seconds since it is in this status.
        var since: Double

        var sinceDate: Date { Date(timeIntervalSince1970: since) }
    }
}
