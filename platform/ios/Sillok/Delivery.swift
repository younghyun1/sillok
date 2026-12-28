import Foundation
import UserNotifications

struct Coverage {
    var allowed = false
    var alarms = false
    var through: Date?
    var limited = false
    var failures = 0
}

/// Serialize a full diff across actor suspension points, including a concurrent Lock Vault.
actor Delivery {
    static let category = "SILLOK_REMINDER"
    static let restricted = "SILLOK_PRIVATE"
    private var lastCatchUp = ContinuousClock.now - .seconds(30)
    private let center = UNUserNotificationCenter.current()
    private var running: Task<Coverage, Error>?
    private var sequence: UInt64 = 0

    static func register() {
        let choices = [("done", "Done"), ("snooze", "Snooze 10 min"), ("skip", "Skip")].map {
            UNNotificationAction(identifier: $0.0, title: $0.1, options: [])
        }
        let privateChoices = choices.map {
            UNNotificationAction(identifier: $0.identifier, title: $0.title, options: [.authenticationRequired])
        }
        UNUserNotificationCenter.current().setNotificationCategories([
            UNNotificationCategory(identifier: restricted, actions: privateChoices, intentIdentifiers: [], options: [.customDismissAction]),
            UNNotificationCategory(identifier: category, actions: choices, intentIdentifiers: [], options: [.customDismissAction])
        ])
    }

    func clear() async throws {
        sequence &+= 1
        running?.cancel()
        _ = await running?.result
        running = nil
        center.removeAllPendingNotificationRequests()
        center.removeAllDeliveredNotifications()
        if #available(iOS 26.0, *), StrongAlerts.authorized {
            var failed = false
            for id in try StrongAlerts.scheduled() {
                do { try StrongAlerts.remove(id) } catch { failed = true }
            }
            if failed { throw Fault.Failed }
        }
    }

    func reconcile(_ core: Mobile) async throws -> Coverage {
        sequence &+= 1
        let current = sequence
        let previous = running
        let task = Task {
            _ = await previous?.result
            try Task.checkCancellation()
            return try await self.apply(core)
        }
        running = task
        defer { if sequence == current { running = nil } }
        return try await task.value
    }

    private func apply(_ core: Mobile) async throws -> Coverage {
        var report = Coverage()
        let settings = await center.notificationSettings()
        report.allowed = [.authorized, .provisional, .ephemeral].contains(settings.authorizationStatus)
        var alarms: Set<UUID> = []
        if #available(iOS 26.0, *), StrongAlerts.authorized {
            report.alarms = true
            alarms = try StrongAlerts.scheduled()
        }
        let pending = Dictionary(uniqueKeysWithValues: await center.pendingNotificationRequests().map { ($0.identifier, $0.content) })
        let queue = try await core.horizon(limit: report.allowed || report.alarms ? 48 : 0)
        report.limited = queue.limited
        let desired = Set(queue.alerts.map(\.handle))
        center.removePendingNotificationRequests(withIdentifiers: Array(Set(pending.keys).subtracting(desired)))
        center.removeDeliveredNotifications(withIdentifiers: queue.cancel)
        var removed: [String] = []
        for handle in queue.cancel {
            if #available(iOS 26.0, *), let id = UUID(uuidString: handle), alarms.contains(id) {
                do { try StrongAlerts.remove(id) }
                catch { report.failures += 1; continue }
            }
            removed.append(handle)
        }
        var confirmed: [String] = []
        for entry in queue.alerts {
            try Task.checkCancellation()
            let date = instant(entry.fireMs)
            do {
                if #available(iOS 26.0, *), report.alarms, entry.strong,
                   let id = UUID(uuidString: entry.handle), date > Date() {
                    if !alarms.contains(id) { try await StrongAlerts.submit(id, date: date) }
                    if pending[entry.handle] != nil {
                        center.removePendingNotificationRequests(withIdentifiers: [entry.handle])
                    }
                } else if report.allowed {
                    try await notify(entry, date: date, existing: pending[entry.handle])
                    if entry.strong { report.failures += 1 }
                } else {
                    report.failures += 1
                    continue
                }
                confirmed.append(entry.handle)
                report.through = date
            } catch {
                report.failures += 1
                // A system alarm limit or denial should still permit a generic notification.
                if report.allowed {
                    do {
                        try await notify(entry, date: date, existing: pending[entry.handle])
                        confirmed.append(entry.handle)
                        report.through = date
                    } catch { report.failures += 1 }
                }
            }
        }
        try Task.checkCancellation()
        try await core.acknowledge(accepted: confirmed, removed: removed)
        return report
    }

    private func notify(_ entry: Alarm, date: Date, existing: UNNotificationContent?) async throws {
        let handle = entry.handle
        let body = entry.title ?? "A reminder is due"
        let category = entry.sensitive ? Self.restricted : Self.category
        if existing?.body == body && existing?.categoryIdentifier == category { return }
        let content = UNMutableNotificationContent()
        content.title = "Sillok"
        content.body = body
        content.threadIdentifier = "sillok"
        content.categoryIdentifier = category
        let late = date.timeIntervalSinceNow < -60
        let quiet = late && lastCatchUp.duration(to: .now) < .seconds(30)
        content.interruptionLevel = quiet ? .passive : .active
        if !quiet { content.sound = .default }
        if late && !quiet { lastCatchUp = .now }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .gmt
        var parts = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)
        parts.timeZone = .gmt
        let trigger = date.timeIntervalSinceNow > 1 ? UNCalendarNotificationTrigger(dateMatching: parts, repeats: false) : nil
        try await center.add(UNNotificationRequest(identifier: handle, content: content, trigger: trigger))
    }
}
