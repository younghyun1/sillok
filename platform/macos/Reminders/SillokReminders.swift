import AppKit
import UserNotifications

/// The signed status item has no vault access. Its only input is an inherited pipe.
struct Registration: Decodable, Sendable {
    let op: String
    var handle: UUID?
    var strong: Bool?
    var fire: Int64?
    var sensitive: Bool?
    var title: String?
    var wake: Int64?
    var muted: Bool?
    var service: String?
}

@main
@MainActor
final class SillokReminders: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    private let center = UNUserNotificationCenter.current()
    private let piped = CommandLine.arguments.dropFirst().first == "--pipe"
    private lazy var status = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private var live = Set<String>()
    private var service = "Local only"
    private var screenLocked = false
    private var muted = false
    private var lastCatchUp = ContinuousClock.now - .seconds(30)
    private var wake: Int64?

    static func main() {
        let app = NSApplication.shared
        let delegate = SillokReminders()
        app.setActivationPolicy(.accessory)
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        center.delegate = self
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard piped else {
            // A notification action may start this bundle without its original pipe.
            Task {
                try? await Task.sleep(for: .seconds(15))
                NSApplication.shared.terminate(nil)
            }
            return
        }
        let actions = [("done", "Done"), ("snooze", "Snooze"), ("skip", "Skip")].map {
            UNNotificationAction(identifier: $0.0, title: $0.1, options: [])
        }
        let privateActions = actions.map {
            UNNotificationAction(identifier: $0.identifier, title: $0.title, options: [.authenticationRequired])
        }
        center.setNotificationCategories([
            UNNotificationCategory(identifier: "REMINDER", actions: actions, intentIdentifiers: [], options: [.customDismissAction]),
            UNNotificationCategory(identifier: "PRIVATE", actions: privateActions, intentIdentifiers: [], options: [.customDismissAction])
        ])
        status.button?.image = NSImage(systemSymbolName: "checklist", accessibilityDescription: "Sillok")
        rebuildMenu()
        observeSession()
        Task.detached {
            while let line = readLine() {
                guard line.utf8.count <= 2048, let command = try? JSONDecoder().decode(Registration.self, from: Data(line.utf8)) else {
                    await self.emit(["event": "fault"])
                    continue
                }
                await self.dispatch(command)
            }
            await self.close()
        }
    }

    private func observeSession() {
        let distributed = DistributedNotificationCenter.default()
        for name in ["com.apple.screenIsLocked", "com.apple.screenIsUnlocked"] {
            distributed.addObserver(self, selector: #selector(screen(_:)), name: Notification.Name(name), object: nil)
        }
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(refresh), name: NSWorkspace.didWakeNotification, object: nil)
        for name in [Notification.Name.NSSystemTimeZoneDidChange, Notification.Name.NSSystemClockDidChange] {
            NotificationCenter.default.addObserver(self, selector: #selector(refresh), name: name, object: nil)
        }
    }

    private func rebuildMenu() {
        let menu = NSMenu()
        let text: String
        if let wake, !muted {
            let date = Date(timeIntervalSince1970: Double(wake) / 1000)
            text = "Next " + date.formatted(date: .abbreviated, time: .shortened)
        } else {
            text = muted ? "Reminders muted" : "No pending reminders"
        }
        menu.addItem(withTitle: text, action: nil, keyEquivalent: "")
        menu.addItem(withTitle: service, action: nil, keyEquivalent: "")
        for (label, action) in [
            ("Open Today", #selector(open)),
            (muted ? "Resume reminders" : "Mute here", #selector(mute)),
            ("Lock vault and quit helper (stops reminders)", #selector(lock))
        ] {
            menu.addItem(withTitle: label, action: action, keyEquivalent: "").target = self
        }
        status.menu = menu
    }

    @objc private func open() { emit(["event": "open"]) }
    @objc private func mute() { emit(["event": "mute"]) }
    @objc private func lock() { emit(["event": "quit"]) }
    @objc private func refresh() { emit(["event": "reconcile"]) }
    @objc private func screen(_ note: Notification) {
        screenLocked = note.name.rawValue == "com.apple.screenIsLocked"
        emit(["event": "screen", "locked": screenLocked])
    }

    private func dispatch(_ request: Registration) async {
        switch request.op {
        case "state":
            muted = request.muted ?? false
            service = request.service ?? "Sync unavailable"
            wake = request.wake
            rebuildMenu()
        case "cancel":
            guard let id = request.handle?.uuidString else { return }
            withdraw([id])
            live.remove(id)
            emit(["event": "withdrawn", "handle": id])
        case "send", "test":
            await deliver(request)
        case "close":
            close()
        default:
            emit(["event": "fault"])
        }
    }

    private func deliver(_ request: Registration) async {
        let id = request.handle?.uuidString
        var accepted = false
        do {
            let granted = try await center.requestAuthorization(options: [.alert, .sound])
            if granted && (live.count < 128 || id.map { live.contains($0) } == true) {
                let content = UNMutableNotificationContent()
                content.title = "Sillok"
                let preview = !screenLocked && request.sensitive == false ? request.title : nil
                content.body = id == nil ? "Test notification received." : (preview ?? "A reminder is due.")
                content.categoryIdentifier = id == nil ? "TEST" : (request.sensitive == true ? "PRIVATE" : "REMINDER")
                content.threadIdentifier = "sillok"
                let late = request.fire.map { Date(timeIntervalSince1970: Double($0) / 1000).timeIntervalSinceNow < -60 } ?? false
                let quiet = late && lastCatchUp.duration(to: .now) < .seconds(30)
                content.interruptionLevel = quiet ? .passive : (request.strong == true ? .timeSensitive : .active)
                if !quiet { content.sound = .default }
                if late && !quiet { lastCatchUp = .now }
                let trigger = request.fire.flatMap { fire -> UNNotificationTrigger? in
                    let date = Date(timeIntervalSince1970: Double(fire) / 1000)
                    guard date > Date() else { return nil }
                    return UNTimeIntervalNotificationTrigger(timeInterval: max(1, date.timeIntervalSinceNow), repeats: false)
                }
                try await center.add(UNNotificationRequest(identifier: id ?? "TEST", content: content, trigger: trigger))
                if let id { live.insert(id) }
                accepted = true
            }
        } catch {
            emit(["event": "fault"])
        }
        if let id {
            emit(["event": "submitted", "handle": id, "ok": accepted])
        } else if !accepted {
            emit(["event": "fault"])
        }
    }

    private func withdraw(_ ids: [String]) {
        center.removePendingNotificationRequests(withIdentifiers: ids)
        center.removeDeliveredNotifications(withIdentifiers: ids)
    }

    private func close() {
        withdraw(Array(live) + ["TEST"])
        NSApplication.shared.terminate(nil)
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler done: @escaping @Sendable (UNNotificationPresentationOptions) -> Void
    ) {
        done(notification.request.content.interruptionLevel == .passive ? [.list] : [.banner, .sound])
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler done: @escaping @Sendable () -> Void
    ) {
        let id = response.notification.request.identifier
        let action = response.actionIdentifier
        Task { @MainActor in
            defer {
                done()
                if !self.piped { NSApplication.shared.terminate(nil) }
            }
            guard let uuid = UUID(uuidString: id) else { return }
            let known = self.live.remove(id) != nil
            if action == UNNotificationDefaultActionIdentifier {
                if self.piped && known { self.open() } else { await self.activate(nil) }
                return
            }
            let click = action == UNNotificationDismissActionIdentifier ? "dismiss" : action
            guard ["done", "skip", "snooze", "dismiss"].contains(click) else { return }
            if self.piped && known {
                self.emit(["event": "action", "handle": id, "click": click])
            } else {
                let command = click == "dismiss" ? "stop" : click
                await self.activate("sillok://reminder/\(uuid.uuidString.lowercased())/\(command)")
            }
        }
    }

    /// Resolve the opaque routing marker in the paired binary. Never open URLs in a browser.
    private func activate(_ uri: String?) async {
        let program = Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("sillok-desktop")
        let accepted = await Task.detached {
            let process = Process()
            process.executableURL = program
            process.arguments = uri.map { ["--activate", $0] } ?? []
            do {
                try process.run()
                guard uri != nil else { return true }
                process.waitUntilExit()
                return process.terminationStatus == 0
            } catch {
                return false
            }
        }.value
        if !accepted {
            let alert = NSAlert()
            alert.messageText = "Reminder could not be updated."
            alert.informativeText = "Open Sillok and check Today."
            alert.runModal()
        }
    }

    private func emit(_ value: [String: Any]) {
        do {
            var line = try JSONSerialization.data(withJSONObject: value)
            line.append(10)
            try FileHandle.standardOutput.write(contentsOf: line)
        } catch {
            close()
        }
    }
}
