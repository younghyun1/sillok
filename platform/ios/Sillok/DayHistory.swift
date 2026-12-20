import SwiftUI

/// Repeated edits share the same current inspector, but each has its own event identity.
private struct DayRow: Identifiable {
    let id: String
    let tick: Moment
    let event: Activity

    init?(_ tick: Moment) {
        guard let activity = tick.activity else { return nil }
        id = tick.archive + activity.operation
        self.tick = tick
        event = activity
    }
}

struct DayHistory: View {
    let model: Model
    let library: LibraryState
    let page: Agenda

    var body: some View {
        List {
            if page.timeline.isEmpty {
                ContentUnavailableView("No activity on this day", systemImage: "clock",
                    description: Text("Choose another date or switch to All items."))
            }
            ForEach(page.timeline.compactMap(DayRow.init)) { row in
                let tick = row.tick
                let event = row.event
                let name = library.archives.first(where: { $0.archive == tick.archive })?.name ?? "Unavailable"
                let actor = event.author == library.account ? "You" : "Member"
                Button {
                    model.history = ItemRef(archive: tick.archive, item: tick.item, version: event.version)
                } label: {
                    HStack(alignment: .top, spacing: 12) {
                        Text(instant(tick.whenMs), style: .time).monospacedDigit().foregroundStyle(.tint)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(tick.label)
                            Text("\(name) · \(actor)").font(.caption).foregroundStyle(.secondary)
                            if event.conflict { Text("Conflicting edit").font(.caption).bold() }
                        }
                    }.multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                }.buttonStyle(.plain)
            }
            if !page.timeline.isEmpty {
                Text("Showing current titles. Tap an item to review its changes.").font(.footnote)
            }
            if let next = page.cursor { Button("Earlier") { model.update { $0.cursor = next } } }
            if model.query.cursor != nil { Button("Most recent") { model.update { $0.cursor = nil } } }
        }
        .listStyle(.insetGrouped)
        .contentMargins(.top, 6, for: .scrollContent)
    }
}
