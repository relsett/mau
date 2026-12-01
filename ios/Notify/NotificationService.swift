import CryptoKit
import Foundation
@preconcurrency import UserNotifications

/// Gives a "needs your answer" notification the agent's own choices as buttons. Categories
/// are fixed per app, so each set of choices gets its own, registered just before display.
final class NotificationService: UNNotificationServiceExtension, @unchecked Sendable {
    private let lock = NSLock()
    private var handler: ((UNNotificationContent) -> Void)?
    /// What shows if time runs out before the buttons are ready: the opened text, no buttons.
    private var fallback: UNNotificationContent?

    override func didReceive(_ request: UNNotificationRequest, withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void) {
        guard let content = request.content.mutableCopy() as? UNMutableNotificationContent else {
            contentHandler(request.content)
            return
        }
        // The Mac sealed what the agent said; the relay and Apple saw only "Mau" and a status.
        // Anything that does not open was not sealed by our Mac (or by one this phone has left):
        // no text but "Mau", no buttons.
        let inner = PushKey.unseal(content.userInfo)
        content.title = inner?["title"] as? String ?? "Mau"
        content.body = inner?["body"] as? String ?? ""
        var info = content.userInfo
        var data = inner?["data"] as? [String: Any] ?? [:]
        // Still sealed as well: the app takes the session and question from the sealed part.
        if let e = PushKey.sealed(content.userInfo) { data["e"] = e }
        info["data"] = data
        content.userInfo = info
        if inner == nil { content.categoryIdentifier = "" }
        let ask = content.categoryIdentifier == "mau.ask"
        let fallback = content.mutableCopy() as? UNMutableNotificationContent
        // "mau.ask" itself has no buttons; without the choices' own category, none.
        if ask { fallback?.categoryIdentifier = "" }
        lock.withLock {
            handler = contentHandler
            self.fallback = fallback
        }
        guard ask, let choices = data["choices"] as? [[String: Any]], !choices.isEmpty else {
            deliver(content)
            return
        }
        let actions: [UNNotificationAction] = choices.prefix(4).compactMap { c in
            guard let key = c["key"] as? String, let label = c["label"] as? String else { return nil }
            let title = Self.short(label)
            let no = title.lowercased().hasPrefix("no") || title.lowercased().hasPrefix("нет")
            // An answer goes to the agent: only once the phone is unlocked.
            return UNNotificationAction(identifier: "choice.\(key)", title: title,
                                        options: no ? [.destructive, .authenticationRequired] : [.authenticationRequired])
        }
        let id = Self.categoryID(actions)
        let category = UNNotificationCategory(identifier: id, actions: actions, intentIdentifiers: [], options: [])
        Self.register(category) {
            content.categoryIdentifier = id
            self.deliver(content)
        }
    }

    /// Registering a category is a read, change and write of the app's whole set: two
    /// notifications arriving together each wrote back a set without the other's, and one lost
    /// its buttons. So one at a time in this process, keeping the categories registered in the
    /// last minutes (their notifications may not be on screen yet), and checking the write
    /// landed (the app may write its own set at the same moment).
    private static let queue = DispatchQueue(label: "mau.notify.categories")
    nonisolated(unsafe) private static var recent: [String: Date] = [:]

    private static func register(_ category: UNNotificationCategory, then done: @escaping @Sendable () -> Void) {
        queue.async {
            let now = Date()
            recent[category.identifier] = now
            recent = recent.filter { now.timeIntervalSince($0.value) < 600 }
            let fresh = Set(recent.keys)
            let finished = DispatchSemaphore(value: 0)
            let center = UNUserNotificationCenter.current()
            center.getDeliveredNotifications { delivered in
                // Question categories pile up: keep only those of notifications still on
                // screen, or about to be.
                let inUse = Set(delivered.map(\.request.content.categoryIdentifier)).union(fresh)
                center.getNotificationCategories { existing in
                    // One registered by a version before, under the same id, had other options.
                    var keep = existing.filter {
                        $0.identifier != category.identifier && (!$0.identifier.hasPrefix("mau.ask.") || inUse.contains($0.identifier))
                    }
                    keep.insert(category)
                    center.setNotificationCategories(keep)
                    // Reading them back makes sure the registration landed before the
                    // notification shows; written over meanwhile, it goes in once more.
                    center.getNotificationCategories { landed in
                        if landed.contains(where: { $0.identifier == category.identifier }) {
                            finished.signal()
                            return
                        }
                        center.setNotificationCategories(landed.union([category]))
                        center.getNotificationCategories { _ in finished.signal() }
                    }
                }
            }
            _ = finished.wait(timeout: .now() + 10)
            done()
        }
    }

    override func serviceExtensionTimeWillExpire() {
        if let fallback = lock.withLock({ fallback }) { deliver(fallback) }
    }

    /// Hands the content over, once.
    private func deliver(_ content: UNNotificationContent) {
        let handler = lock.withLock {
            defer { self.handler = nil }
            return self.handler
        }
        handler?(content)
    }

    /// The same buttons always make the same category (a stable digest, not `hashValue`, which
    /// changes with every process).
    static func categoryID(_ actions: [UNNotificationAction]) -> String {
        let spec = actions.map { "\($0.identifier)=\($0.title)" }.joined(separator: "\n")
        return "mau.ask." + SHA256.hash(data: Data(spec.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()
    }

    /// Claude's options are long ("Yes, and don't ask again for git commands in …").
    static func short(_ label: String) -> String {
        let flat = label.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return flat.count > 44 ? String(flat.prefix(43)) + "…" : flat
    }
}
