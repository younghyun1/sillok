import SwiftUI

struct TaskLine: View {
    let model: Model
    @State private var snooze: SnoozeTarget?
    let row: TaskRow
    @State private var confirm = false

    var body: some View {
        HStack(spacing: 8) {
            if !model.selected.isEmpty {
                Button { model.pick(row.identity) } label: {
                    Image(systemName: model.selected.contains(row.identity) ? "checkmark.square.fill" : "square")
                        .frame(width: 44, height: 44)
                }.accessibilityLabel("Select \(row.title)")
            } else if !row.trashed {
                let complete = row.scheduled ? row.slot == nil && row.done > 0 : row.completed
                let action = row.scheduled ? (complete ? "Checked in" : "Check in") : (complete ? "Reopen" : "Complete")
                Button { model.toggle(row) } label: {
                    Image(systemName: complete ? "checkmark.circle.fill" : "circle")
                        .font(.title2).frame(width: 44, height: 44)
                }
                .accessibilityLabel("\(action) \(row.title)")
                .disabled(row.scheduled ? row.slot?.available != true : !row.editable)
            }
            Button {
                if !model.selected.isEmpty { model.pick(row.identity) }
                else if row.editable && !row.trashed { model.compose(row.identity) }
                else { model.history = row.identity }
            } label: {
                VStack(alignment: .leading, spacing: 4) {
                    Text(row.icon.isEmpty ? row.title : "\(row.icon) \(row.title)").font(.body.weight(.medium))
                    Text(subtitle).font(.caption).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            }.tint(.primary)
            Menu { options } label: {
                Image(systemName: "ellipsis").frame(width: 44, height: 44)
            }.accessibilityLabel("Actions for \(row.title)")
        }
        .buttonStyle(.borderless)
        .sheet(item: $snooze) { SnoozePicker(model: model, slot: $0.slot) }
        .listRowInsets(EdgeInsets(top: 6, leading: 4, bottom: 6, trailing: 4))
        .overlay(alignment: .leading) {
            if let color = row.accent {
                Capsule().fill(Color(red: Double(color >> 16) / 255, green: Double((color >> 8) & 255) / 255,
                                     blue: Double(color & 255) / 255)).frame(width: 3, height: 34)
            }
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            if row.editable { Button(row.trashed ? "Restore" : "Trash") { confirm = true }.tint(.orange) }
            Button("Activity") { model.history = row.identity }.tint(.sillokBlue)
        }
        .confirmationDialog(row.trashed ? "Restore this item?" : "Move to trash?",
                            isPresented: $confirm, titleVisibility: .visible) {
            if row.trashed {
                Button("Restore without reminders") { trash(false) }
                if row.scheduled { Button("Restore and enable reminders") { trash(true) } }
            } else { Button("Move to trash", role: .destructive) { trash(false) } }
        }
    }

    private var subtitle: String {
        var fields: [String] = []
        if let book = model.library?.archives.first(where: { $0.archive == row.identity.archive }) { fields.append(book.name) }
        if let slot = row.slot {
            let time = instant(slot.whenMs).formatted(date: .omitted, time: .shortened)
            fields.append(slot.status == "Snoozed" ? "Snoozed to \(time)" : time)
        }
        if let due = row.due { fields.append("Due \(due)") }
        fields.append(row.scheduled ? "\(row.done) done" : row.status)
        if row.muted { fields.append("Muted") }
        return fields.joined(separator: " · ")
    }

    @ViewBuilder private var options: some View {
        if let slot = row.slot, slot.available, !row.trashed {
            Button("Done") { model.check(slot, .done, amount: row.amount) }
            Button("Snooze…") { snooze = SnoozeTarget(slot: slot) }
            Button("Skip once") { model.check(slot, .skip, amount: row.amount) }
        }
        if row.alert && !row.trashed {
            Button(row.muted ? "Unmute on device" : "Mute on device") {
                model.run { try await model.core.mute(target: row.identity, muted: !row.muted) }
            }
        }
        if row.editable && !row.trashed {
            Button("Edit") { model.compose(row.identity) }
            Button("Select") { model.pick(row.identity) }
        }
        if row.objective {
            Button("Show children") { model.update { $0.archive = row.identity.archive; $0.parent = row.identity.item } }
        }
        Button("View trend") {
            model.update {
                $0 = Browse.initial()
                $0.section = .insights
                $0.archive = row.identity.archive
                $0.only = row.identity.item
            }
        }
        Button("Activity") { model.history = row.identity }
        if row.editable { Button(row.trashed ? "Restore" : "Move to trash") { confirm = true } }
    }

    private func trash(_ alerts: Bool) {
        model.run {
            try await model.core.trash(target: row.identity, restore: row.trashed,
                                       confirmAlarms: alerts, reason: "No longer needed")
        }
    }
}
