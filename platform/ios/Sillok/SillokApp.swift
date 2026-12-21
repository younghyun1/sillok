import SwiftUI
import UserNotifications

@main
struct SillokApp: App {
    @UIApplicationDelegateAdaptor(Receivers.self) private var receivers
    @Environment(\.scenePhase) private var scene
    @State private var model = Model.shared

    private var weekCalendar: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.locale = .autoupdatingCurrent
        calendar.firstWeekday = 2
        return calendar
    }

    var body: some Scene {
        WindowGroup {
            Root(model: model)
                .environment(\.calendar, weekCalendar)
                .tint(.sillokBlue)
                .privacySensitive()
                .overlay {
                    if scene != .active {
                        Color(uiColor: .systemBackground).ignoresSafeArea()
                            .overlay(Image("Book").resizable().frame(width: 88, height: 88))
                    }
                }
                .onChange(of: scene, initial: true) { _, value in
                    if value == .active { model.enter() }
                    if value == .background { model.leave() }
                }
                .onReceive(NotificationCenter.default.publisher(for: UIApplication.significantTimeChangeNotification)) { _ in
                    if scene == .active { model.enter() }
                }
        }
    }
}

@MainActor
final class Receivers: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    func application(_ application: UIApplication,
                     didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        Delivery.register()
        if UserDefaults.standard.bool(forKey: "wake") { application.registerForRemoteNotifications() }
        return true
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter,
                                willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        notification.request.content.interruptionLevel == .passive ? [.list] : [.list, .banner, .sound]
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let model = Model.shared
        let action: AlarmAction
        switch response.actionIdentifier {
        case "done": action = .done
        case "snooze": action = .snooze
        case "skip": action = .skip
        case UNNotificationDismissActionIdentifier: action = .dismiss
        default: model.showTimeline = true; return
        }
        let handle = response.notification.request.identifier
        do {
            guard try await model.restore() else { return }
            try await model.core.respond(handle: handle, action: action)
            try await model.install()
            if !model.foreground && response.actionIdentifier != UNNotificationDismissActionIdentifier {
                _ = await model.pull()
            }
        } catch {
            model.report(error)
        }
    }

    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
        let model = Model.shared
        model.token = token.map { String(format: "%02x", $0) }.joined()
        model.run { try await model.register() }
    }

    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
        Model.shared.issue = "Apple could not register this device for background updates."
    }

    func application(_ application: UIApplication, didReceiveRemoteNotification userInfo: [AnyHashable: Any]) async -> UIBackgroundFetchResult {
        let model = Model.shared
        guard model.wake else { return .noData }
        do {
            guard try await model.restore() else { return .noData }
            return await model.pull() ? .newData : .noData
        } catch { return .failed }
    }
}
