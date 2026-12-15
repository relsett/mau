import SwiftUI
@preconcurrency import UserNotifications

@main
struct MauApp: App {
    @UIApplicationDelegateAdaptor private var delegate: AppDelegate
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(delegate.model)
                .tint(Palette.accent)
        }
        .onChange(of: scenePhase) { _, phase in
            switch phase {
            case .active: delegate.model.wake()
            case .background: delegate.model.didEnterBackground()
            default: break
            }
        }
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    let model = AppModel()

    func application(_ application: UIApplication,
                     didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        CatFrames.shared.warm()
        // First thing: a command from the watch is what may have launched us.
        WatchLink.shared.activate()
        // "Done" notifications take a reply; questions get their choices from the service
        // extension (Notify/). Both type into an agent: never from a locked phone.
        let reply = UNTextInputNotificationAction(
            identifier: "reply", title: String(localized: "Reply"), options: [.authenticationRequired],
            textInputButtonTitle: String(localized: "Send"), textInputPlaceholder: String(localized: "Message"))
        UNUserNotificationCenter.current().getNotificationCategories { existing in
            // Questions' categories from versions before let a locked phone answer: not any more.
            var all = Set(existing.filter { $0.identifier != "mau.reply" }.map { c in
                guard c.identifier.hasPrefix("mau.ask."),
                      c.actions.contains(where: { !$0.options.contains(.authenticationRequired) }) else { return c }
                let actions = c.actions.map {
                    UNNotificationAction(identifier: $0.identifier, title: $0.title, options: $0.options.union(.authenticationRequired))
                }
                return UNNotificationCategory(identifier: c.identifier, actions: actions, intentIdentifiers: [], options: c.options)
            })
            all.insert(UNNotificationCategory(identifier: "mau.reply", actions: [reply], intentIdentifiers: [], options: []))
            UNUserNotificationCenter.current().setNotificationCategories(all)
        }
        #if DEBUG
        LocalWhisper.debugTranscribe()
        #endif
        return true
    }

    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        model.didRegister(deviceToken: deviceToken)
    }

    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {}

    func applicationDidReceiveMemoryWarning(_ application: UIApplication) {
        model.memoryWarning()
    }

    // Completion handlers, called on the main thread: iOS asserts it does (the async forms of
    // these methods finish off the main thread, and opening a notification then crashed).
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
                                            willPresent notification: UNNotification,
                                            withCompletionHandler completionHandler: @escaping @Sendable (UNNotificationPresentationOptions) -> Void) {
        let session = PushKey.session(in: notification.request.content.userInfo)
        Task { @MainActor in
            let onScreen = session != nil && model.visible == session
            completionHandler(onScreen ? [] : [.banner, .list, .sound])
        }
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
                                            didReceive response: UNNotificationResponse,
                                            withCompletionHandler completionHandler: @escaping @Sendable () -> Void) {
        let info = response.notification.request.content.userInfo
        let action = response.actionIdentifier
        let typed = (response as? UNTextInputNotificationResponse)?.userText
        // Which session and which question: what the Mac sealed, not what the relay passed on.
        let session = PushKey.session(in: info)
        let data = PushKey.sealedData(in: info)
        let question = data?["question"] as? String
        let checkQuestion = data?["checkQuestion"] as? Bool == true
        Task { @MainActor in
            defer { completionHandler() }
            AppModel.trace("notification action \(action) session=\(session != nil) typed=\(typed != nil) state=\(UIApplication.shared.applicationState.rawValue)")
            guard let session else { return }
            if action.hasPrefix("choice.") {
                await model.answerFromNotification(session: session, key: String(action.dropFirst("choice.".count)), question: question)
            } else if action == "reply", let typed {
                await model.replyFromNotification(session: session, text: typed)
            } else if action == UNNotificationDefaultActionIdentifier {
                if checkQuestion && model.visible != session { model.store(session).checkQuestion = true }
                model.open(session, from: .notification)
            }
        }
    }
}
