import SwiftUI

struct ReviewSheet: View {
    @Bindable var model: Model
    @Environment(\.dismiss) private var dismiss
    @State private var entries: [CompetingEdit]?
    @State private var before: Int64?

    var body: some View {
        NavigationStack {
            List {
                Text("Open the current task to make an edit. Marking a change as reviewed keeps its history and clears it on this device.")
                    .font(.callout).foregroundStyle(.secondary)
                if let entries {
                    if entries.isEmpty { Text("No changes waiting on this page") }
                    ForEach(entries, id: \.sequence) { row in
                        VStack(alignment: .leading, spacing: 8) {
                            let actor = row.mine ? "You" : "Another member"
                            Text("\(row.name) · \(actor) · \(instant(row.whenMs).formatted())")
                                .font(.caption).foregroundStyle(.secondary)
                            Text(row.label).font(.headline)
                            Text(row.proposed).textSelection(.enabled)
                            if let title = row.title { Text("Current title · \(title)").font(.callout) }
                            if let item = row.item {
                                Button("Open current task") {
                                    dismiss()
                                    model.compose(ItemRef(archive: row.archive, item: item, version: ""))
                                }.buttonStyle(.bordered)
                            }
                            Button("Mark reviewed") {
                                model.run {
                                    try await model.core.markReviewed(archive: row.archive, operation: row.operation)
                                    self.entries?.removeAll { $0.sequence == row.sequence }
                                }
                            }.buttonStyle(.borderless)
                        }
                    }
                    if entries.count == 20 { Button("Earlier changes") { before = entries.last?.sequence } }
                    if before != nil { Button("Latest changes") { before = nil } }
                } else { ProgressView() }
            }
            .navigationTitle("Changes to review")
            .toolbar { Button("Close") { dismiss() } }
            .task(id: "\(model.library?.generation ?? 0)-\(before ?? 0)") {
                do {
                    let result = try await model.core.conflicts(archive: model.query.archive, before: before)
                    if !Task.isCancelled { entries = result }
                } catch {
                    if !Task.isCancelled { model.report(error); dismiss() }
                }
            }
        }
    }
}
