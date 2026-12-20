import SwiftUI

struct Timeline: View {
    let model: Model
    @State private var snooze: SnoozeTarget?
    var body: some View {
        List {
            if let page = model.page {
                if page.timeline.isEmpty { Text("No times on this day.").foregroundStyle(.secondary) }
                ForEach(Array(page.timeline.enumerated()), id: \.offset) { _, tick in
                    HStack(alignment: .top) {
                        Text(instant(tick.whenMs), style: .time).font(.subheadline.monospacedDigit()).foregroundStyle(.sillokBlue)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(tick.label)
                            if let slot = tick.slot { Text(slot.status).font(.caption).foregroundStyle(.secondary) }
                        }
                        Spacer()
                        if let slot = tick.slot {
                            let amount = page.rows.first { $0.identity.archive == tick.archive && $0.identity.item == tick.item }?.amount ?? 1
                            Menu {
                                if slot.available {
                                    Button("Done") { model.check(slot, .done, amount: amount) }
                                    Button("Snooze…") { snooze = SnoozeTarget(slot: slot) }
                                    Button("Skip") { model.check(slot, .skip, amount: amount) }
                                }
                                if slot.recorded { Button("Undo") { model.check(slot, .undo, amount: amount) } }
                            } label: { Image(systemName: "ellipsis.circle").frame(width: 44, height: 44) }
                            .accessibilityLabel("Actions for \(tick.label)")
                        }
                    }
                }
                if page.condensed || page.cursor != nil { Text("Showing times for this page only.").font(.caption) }
            }
        }
        .listStyle(.insetGrouped)
        .sheet(item: $snooze) { SnoozePicker(model: model, slot: $0.slot) }
        .simultaneousGesture(DragGesture(minimumDistance: 50).onEnded { value in
            let delta = value.translation
            if abs(delta.width) > 2 * abs(delta.height) { model.shift(delta.width < 0 ? 1 : -1) }
        })
        .sillokErrors(model)
    }
}

struct Revisions: View {
    let model: Model
    let target: ItemRef
    @State private var before: Int64?
    @State private var rows: [Revision] = []
    var body: some View {
        NavigationStack {
            List {
                ForEach(rows, id: \.cursor) { row in
                    VStack(alignment: .leading) {
                        Text(instant(row.whenMs).formatted() + " · " + String(row.author.prefix(8))).font(.caption)
                        Text(row.label)
                        if row.conflict { Text("Conflicting change").foregroundStyle(.orange) }
                    }
                }
                if rows.count == 128 { Button("Older changes") { before = rows.last?.cursor } }
                if before != nil { Button("Latest") { before = nil } }
            }
            .navigationTitle("Activity")
            .task(id: before) {
                do { rows = try await model.core.history(target: target, before: before) }
                catch { model.report(error) }
            }
            .sillokErrors(model)
        }
    }
}
