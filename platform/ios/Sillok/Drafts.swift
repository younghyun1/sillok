import SwiftUI

struct DraftMenu: View {
    let model: Model
    let library: LibraryState
    @State private var rows: [SavedEdit] = []
    @State private var remove: SavedEdit?

    var body: some View {
        Section {
            ForEach(rows, id: \.slot) { value in
                Button {
                    model.run {
                        let form = try await model.core.resumeDraft(archive: value.archive, slot: value.slot)
                        guard model.open && model.showAdd && !Task.isCancelled else { return }
                        model.showAdd = false
                        model.editor = form
                    }
                } label: {
                    VStack(alignment: .leading) {
                        Text(value.title.isEmpty ? "Untitled" : value.title).lineLimit(1)
                        let name = library.archives.first(where: { $0.archive == value.archive })?.name ?? ""
                        let stamp = Date(timeIntervalSince1970: Double(value.modifiedMs) / 1_000)
                        Text("\(name) · \(stamp.formatted(.dateTime.month().day().hour().minute()))")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }.swipeActions {
                    Button("Discard", role: .destructive) { remove = value }
                }
            }
        } header: {
            if !rows.isEmpty { Text("Drafts on this device") }
        }
        .task(id: library.generation) {
            do { rows = try await model.core.drafts() }
            catch { if !Task.isCancelled { model.report(error) } }
        }
        .confirmationDialog("Discard this draft?", isPresented: Binding(get: { remove != nil }, set: { if !$0 { remove = nil } }),
                            titleVisibility: .visible, presenting: remove) { row in
            Button("Discard", role: .destructive) {
                model.run {
                    try await model.core.discardDraft(archive: row.archive, slot: row.slot)
                    rows.removeAll { $0.slot == row.slot }
                }
            }
        }
    }
}

struct ReviewEdit: View {
    let model: Model
    @Binding var draft: Composer
    @State private var review: EditReview?
    @State private var copying = false

    var body: some View {
        Section {
            HStack {
                Button("Compare changes") {
                    let current = draft
                    model.run {
                        let value = try await model.core.compareEdit(draft: current)
                        if draft == current && !Task.isCancelled { review = value }
                    }
                }
                Spacer()
                Button("Private copy") { copying = true }
            }.buttonStyle(.borderless)
            if let value = review {
                if value.changes.isEmpty {
                    Text("No newer edits on this device.")
                } else {
                    ForEach(value.changes, id: \.self) { line in Text(line).font(.callout) }
                    Text(value.overlap ? "Keep your overlapping fields and include other updates. Review before saving." :
                            "Combine independent edits and review before saving.").font(.footnote)
                    Button("Apply to draft") { draft = value.proposal; review = nil }
                }
                Button("Close comparison") { review = nil }
            }
        }
        .onChange(of: draft) { _, _ in review = nil }
        .confirmationDialog("Create a private draft?", isPresented: $copying, titleVisibility: .visible) {
            Button("Copy to Personal") {
                let current = draft
                model.run {
                    let value = try await model.core.privateCopy(draft: current)
                    if draft == current && !Task.isCancelled { draft = value }
                }
            }
        } message: {
            Text("The original stays in its archive. The new draft has no parent, categories, history or active alarms.")
        }
    }
}
