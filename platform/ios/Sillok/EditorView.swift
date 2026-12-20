import SwiftUI

struct EditorView: View {
    let model: Model
    let library: Library
    @State var draft: Composer
    @State private var discard = false
    @State private var saving = false
    @Environment(\.dismiss) private var dismiss
    private var changed: Bool { model.editor != draft }

    init(model: Model, library: Library, draft: Composer) {
        self.model = model
        self.library = library
        _draft = State(initialValue: draft)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section(library.archives.first(where: { $0.archive == draft.identity.archive })?.name ?? "Task") {
                    TextField("Title", text: $draft.title, axis: .vertical)
                    Picker("Kind", selection: $draft.kind) {
                        Text("Task").tag("Task")
                        Text("Chore").tag("Chore")
                        Text("Objective").tag("Objective")
                        if draft.identity.version.isEmpty { Text("Log").tag("Log") }
                    }
                    if draft.kind != "Log" {
                        Picker("Status", selection: $draft.status) {
                            ForEach(["Open", "Active", "Blocked", "Completed"], id: \.self) { Text($0).tag($0) }
                        }
                    }
                    if draft.kind != "Chore" { OptionalDay(label: "Due", value: $draft.due) }
                }
                if !draft.explanation.isEmpty {
                    DisclosureGroup("Explain this reminder") {
                        ForEach(draft.explanation, id: \.self) { line in Text(line).font(.callout) }
                    }
                }
                if draft.kind == "Chore" {
                    Routine(model: model, draft: $draft,
                            shared: library.archives.first(where: { $0.archive == draft.identity.archive })?.kind == "shared")
                }
                Section("Organize") {
                    NavigationLink("Parent objective") { ParentPicker(model: model, archive: draft.identity.archive, excluding: draft.identity.item, parent: $draft.parent) }
                    ForEach(library.categories.filter { $0.archive == draft.identity.archive }, id: \.key) { group in
                        Toggle(group.name, isOn: Binding(get: { draft.categories.contains(group.key) }, set: { selected in
                            draft.categories.removeAll { $0 == group.key }
                            if selected { draft.categories.append(group.key) }
                        }))
                    }
                    TextField("Tags, separated by commas", text: $draft.tags)
                    TextField("Icon", text: $draft.icon)
                    TextField("Accent #RRGGBB", text: $draft.accent)
                }
                Section("Details") {
                    TextField("Purpose", text: $draft.purpose, axis: .vertical)
                    TextField("Notes", text: $draft.note, axis: .vertical).lineLimit(3...12)
                }
            }
            .navigationTitle(draft.identity.version.isEmpty ? "Add item" : "Edit")
            .navigationBarTitleDisplayMode(.inline)
            .interactiveDismissDisabled(changed || saving)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { if changed { discard = true } else { dismiss() } }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        saving = true
                        model.run {
                            defer { saving = false }
                            try await model.save(draft)
                        }
                    }.disabled(saving || draft.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .confirmationDialog("Discard changes?", isPresented: $discard, titleVisibility: .visible) {
                Button("Discard", role: .destructive) { dismiss() }
            }
            .sillokErrors(model)
        }
    }
}

struct OptionalDay: View {
    let label: String
    @Binding var value: String
    var body: some View {
        Toggle(label, isOn: Binding(get: { !value.isEmpty }, set: { value = $0 ? dayString(Date()) : "" }))
        if !value.isEmpty {
            DatePicker(label, selection: Binding(get: { readDay(value) }, set: { value = dayString($0) }), displayedComponents: .date)
        }
    }
}

struct ParentPicker: View {
    let model: Model
    let archive: String
    let excluding: String
    @Binding var parent: String
    @Environment(\.dismiss) private var dismiss
    @State private var search = ""
    @State private var rows: [TaskRow] = []

    var body: some View {
        List {
            Button("No parent") { parent = ""; dismiss() }
            ForEach(rows, id: \.identity) { row in
                Button { parent = row.identity.item; dismiss() } label: {
                    HStack {
                        Text(row.title)
                        if row.identity.item == parent { Image(systemName: "checkmark") }
                    }
                }
            }
        }
        .navigationTitle("Parent objective")
        .searchable(text: $search)
        .task(id: search) {
            do {
                try await Task.sleep(for: .milliseconds(160))
                var query = Browse.initial()
                query.archive = archive
                query.section = .all
                query.search = search
                rows = try await model.core.agenda(browse: query).rows.filter { $0.objective && $0.identity.item != excluding }
            } catch is CancellationError { return }
            catch { model.report(error) }
        }
    }
}
