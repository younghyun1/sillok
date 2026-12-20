import AlarmKit
import AppIntents
import SwiftUI

@available(iOS 26.0, *)
private struct Metadata: AlarmMetadata {
    let handle: String
}

/// Stopping an alarm does not imply the chore was completed. The secondary action opens Sillok.
@available(iOS 26.0, *)
struct OpenReminder: LiveActivityIntent {
    static let title: LocalizedStringResource = "Open Sillok"
    static let openAppWhenRun = true
    func perform() async throws -> some IntentResult { .result() }
}

@available(iOS 26.0, *)
enum StrongAlerts {
    static var authorized: Bool { AlarmManager.shared.authorizationState == .authorized }

    static func request() async throws -> Bool {
        try await AlarmManager.shared.requestAuthorization() == .authorized
    }

    static func scheduled() throws -> Set<UUID> {
        Set(try AlarmManager.shared.alarms.map(\.id))
    }

    static func remove(_ id: UUID) throws {
        try AlarmManager.shared.cancel(id: id)
    }

    static func submit(_ handle: UUID, date: Date) async throws {
        let open = AlarmButton(text: "Open", textColor: .white, systemImageName: "arrow.up.right")
        let alert: AlarmPresentation.Alert
        if #available(iOS 26.1, *) {
            alert = .init(title: "Sillok reminder", secondaryButton: open, secondaryButtonBehavior: .custom)
        } else {
            let stop = AlarmButton(text: "Stop", textColor: .white, systemImageName: "stop.fill")
            alert = .init(title: "Sillok reminder", stopButton: stop, secondaryButton: open, secondaryButtonBehavior: .custom)
        }
        let attributes = AlarmAttributes(
            presentation: AlarmPresentation(alert: alert),
            metadata: Metadata(handle: handle.uuidString),
            tintColor: Color.cyan
        )
        let config = AlarmManager.AlarmConfiguration<Metadata>.alarm(
            schedule: .fixed(date), attributes: attributes, secondaryIntent: OpenReminder()
        )
        _ = try await AlarmManager.shared.schedule(id: handle, configuration: config)
    }
}
