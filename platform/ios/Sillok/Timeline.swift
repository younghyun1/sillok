import SwiftUI

struct Timeline: View {
    let model: Model
    @State private var snooze: SnoozeTarget?
    @State private var history: HistoryTarget?
    @State private var activity = false

    private var upcoming: Bool { model.query.section == .upcoming }

    var body: some View {
        List {
            if !upcoming {
                Picker("Timeline view", selection: $activity) {
                    Text("Planned").tag(false)
                    Text("Activity").tag(true)
                }
                .pickerStyle(.segmented)
            }
            if let page = model.page {
                let ticks = page.timeline.filter { ($0.slot == nil) == (activity && !upcoming) }
                if ticks.isEmpty {
                    Text(activity && !upcoming ? "No changes on this day." : "No scheduled times.")
                        .foregroundStyle(.secondary)
                }
                ForEach(ticks.indices, id: \.self) { index in
                    moment(ticks[index])
                }
                if page.condensed || page.cursor != nil { Text("Showing times for this page only.").font(.caption) }
            }
        }
        .listStyle(.insetGrouped)
        .onChange(of: model.query.section, initial: true) { _, section in activity = section == .history }
        .sheet(item: $snooze) { SnoozePicker(model: model, slot: $0.slot) }
        .sheet(item: $history) { Revisions(model: model, target: $0.item) }
        .simultaneousGesture(DragGesture(minimumDistance: 50).onEnded { value in
            let delta = value.translation
            if abs(delta.width) > 2 * abs(delta.height) { model.shift(delta.width < 0 ? 1 : -1) }
        })
        .sillokErrors(model)
    }

    private func caption(_ tick: Moment, _ slot: Occurrence) -> String {
        let delayed = slot.whenMs != tick.whenMs
        guard let at = delayed ? slot.whenMs : tick.actualMs else { return slot.status }
        let date = instant(at)
        let sameDay = Calendar.current.isDate(date, inSameDayAs: instant(tick.whenMs))
        let time = date.formatted(date: sameDay ? .omitted : .abbreviated, time: .shortened)
        return delayed ? "Snoozed until \(time)" : "\(slot.status) at \(time)"
    }

    private func moment(_ tick: Moment) -> some View {
        let time = instant(tick.whenMs).formatted(date: upcoming ? .abbreviated : .omitted, time: .shortened)
        return HStack(alignment: .top) {
            Button {
                history = HistoryTarget(item: ItemRef(archive: tick.archive, item: tick.item, version: tick.finished ?? ""))
            } label: {
                VStack(alignment: .leading, spacing: 4) {
                    Text(time).font(.subheadline.monospacedDigit()).foregroundStyle(Color.sillokBlue)
                    Text(tick.label).foregroundStyle(.primary)
                    if let slot = tick.slot {
                        Text(caption(tick, slot)).font(.caption).foregroundStyle(.secondary)
                    }
                }
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            }
            .buttonStyle(.borderless)
            .accessibilityHint("Opens item history")
            if let slot = tick.slot, slot.available || tick.canUndo {
                Menu {
                    if slot.available {
                        Button("Done") { model.check(slot, .done, amount: slot.amount) }
                        Button("Snooze…") { snooze = SnoozeTarget(slot: slot) }
                        Button("Skip") { model.check(slot, .skip, amount: slot.amount) }
                    }
                    if tick.canUndo { Button("Undo") { model.check(slot, .undo, amount: slot.amount) } }
                } label: { Image(systemName: "ellipsis.circle").frame(width: 44, height: 44) }
                .accessibilityLabel("Actions for \(tick.label) at \(time)")
            }
        }
    }
}

struct Revisions: View {
    let model: Model
    let target: ItemRef
    @State private var path = PagePath<Int64>()
    @State private var size: UInt16 = 16
    @State private var page: RevisionPage?
    @State private var retry = 0
    @State private var failed = false

    private struct Window: Hashable {
        let before: Int64?
        let size: UInt16
        let retry: Int
    }

    private var window: Window { Window(before: path.current, size: size, retry: retry) }

    var body: some View {
        NavigationStack {
            List {
                ForEach(page?.rows ?? [], id: \.cursor) { row in
                    VStack(alignment: .leading) {
                        let actor = row.author == model.library?.account ? "You" : row.author
                        Text(instant(row.whenMs).formatted() + " · " + actor).font(.caption)
                        Text(row.label)
                        if row.conflict { Text("Conflicting change").foregroundStyle(.orange) }
                    }
                }
                if let page {
                    PageControls(number: path.number, previous: !path.prior.isEmpty, next: page.next != nil) { direction in
                        path.go(direction, next: page.next)
                    }
                    PageSize(size: Binding(get: { size }, set: { value in
                        guard size != value else { return }
                        size = value
                        path = PagePath()
                    }))
                } else if failed {
                    Button("Retry") { retry += 1 }
                } else {
                    ProgressView()
                }
            }
            .id(window)
            .navigationTitle("Activity")
            .task(id: window) {
                page = nil
                failed = false
                do {
                    let result = try await model.core.historyPage(target: target, before: path.current, limit: size)
                    try Task.checkCancellation()
                    page = result
                } catch is CancellationError { return }
                catch {
                    if !Task.isCancelled {
                        failed = true
                        model.report(error)
                    }
                }
            }
            .sillokErrors(model)
        }
    }
}
