import SwiftUI

struct SnoozeTarget: Identifiable {
    let id = UUID()
    let slot: Occurrence
}

struct SnoozePicker: View {
    let model: Model
    let slot: Occurrence
    @Environment(\.dismiss) private var dismiss
    @State private var range: DelayRange?
    @State private var until = Date()
    @State private var saving = false
    @State private var issue = ""

    var body: some View {
        NavigationStack {
            Form {
                if !issue.isEmpty { Text(issue).foregroundStyle(.red) }
                if let range {
                    Section("Snooze this reminder") {
                        if range.constrained {
                            Text("Longer delays stop at the next schedule boundary, \(instant(range.throughMs).formatted()).")
                        } else { Text("Choose a time within one week.") }
                        ForEach([5, 10, 30], id: \.self) { minutes in
                            let at = range.afterMs + Int64(minutes) * 60_000
                            if at < range.throughMs {
                                Button("\(minutes) min · \(instant(at).formatted(date: .omitted, time: .shortened))") { save(at) }
                            }
                        }
                        if range.throughMs <= range.afterMs + 1_800_000 {
                            Button("Until \(instant(range.throughMs).formatted(date: .omitted, time: .shortened))") {
                                save(range.throughMs)
                            }
                        }
                    }
                    DatePicker("Custom time", selection: $until, in: instant(range.afterMs)...instant(range.throughMs))
                    Button("Snooze until then") { save(Int64((until.timeIntervalSince1970 * 1000).rounded())) }
                } else if issue.isEmpty { ProgressView("Checking the schedule…") }
            }
            .disabled(saving)
            .navigationTitle("Snooze").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
            .task {
                do {
                    let bounds = try await model.core.snoozeRange(token: slot.token)
                    until = instant(min(bounds.throughMs, bounds.afterMs + 600_000))
                    range = bounds
                } catch {
                    issue = "This time can no longer be snoozed."
                }
            }
        }
        .presentationDetents([.medium, .large])
    }

    private func save(_ ms: Int64) {
        guard !saving, let range, ms > range.afterMs, instant(ms) > Date(), ms <= range.throughMs else {
            issue = "Choose a future time in the displayed range."
            return
        }
        saving = true
        let token = slot.token
        model.run { [model] in
            defer { saving = false }
            do {
                let id = try await model.core.snoozeUntil(token: token, untilMs: ms)
                guard model.open else { return }
                model.feedback = Feedback(title: "Snoozed until \(instant(ms).formatted(date: .omitted, time: .shortened))") { [weak model] in
                    guard let model else { return }
                    model.run { _ = try await model.core.record(token: token, change: .undo, amount: 1, undo: id) }
                }
                dismiss()
            } catch { issue = "The reminder changed. Close this sheet and try again." }
        }
    }
}
