import ActivityKit
import Foundation

/// Hands the Mac the tokens it needs to run the Live Activity: the app's push-to-start token,
/// and each running activity's update token (iOS wakes the app to deliver them).
@MainActor
enum LiveTokens {
    private static var started = false
    private static var watched: Set<String> = []

    static func start(_ model: AppModel) {
        sync(model)
        guard !started else { return }
        started = true
        if #available(iOS 17.2, *) {
            Task {
                for await data in Activity<MauAttributes>.pushToStartTokenUpdates {
                    model.registerLive(token: hex(data), start: true)
                }
            }
        }
        Task {
            for await activity in Activity<MauAttributes>.activityUpdates {
                // A new activity: the Mac started one with a push.
                if !watched.contains(activity.id) { Telemetry.shared.track(.liveActivityStarted) }
                watch(activity, model)
            }
        }
        for activity in Activity<MauAttributes>.activities { watch(activity, model) }
    }

    private static func watch(_ activity: Activity<MauAttributes>, _ model: AppModel) {
        guard watched.insert(activity.id).inserted else { return }
        Task {
            for await data in activity.pushTokenUpdates {
                model.registerLive(token: hex(data), start: false)
            }
        }
        Task {
            for await state in activity.activityStateUpdates where state == .dismissed || state == .ended {
                // Gone from the lock screen: the Mac starts a fresh one next time.
                if Activity<MauAttributes>.activities.allSatisfy({ $0.activityState != .active }) {
                    model.registerLive(token: "", start: false)
                }
            }
        }
    }

    /// On every connection: what the phone really shows. The Mac may think an activity still
    /// runs that iOS ended (an app update, a swipe while the app was not running, its 8 hours)
    /// and keep updating nothing for hours; or it restarted and lost the running one's token.
    private static func sync(_ model: AppModel) {
        let active = Activity<MauAttributes>.activities.filter { $0.activityState == .active }
        if active.isEmpty {
            model.registerLive(token: "", start: false)
        } else {
            for a in active { if let t = a.pushToken { model.registerLive(token: hex(t), start: false) } }
        }
    }

    private static func hex(_ d: Data) -> String { d.map { String(format: "%02x", $0) }.joined() }
}
