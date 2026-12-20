import SwiftUI

struct NewItem: View {
    let model: Model
    let library: LibraryState
    @State private var archive = ""
    var body: some View {
        NavigationStack {
            List {
                DraftMenu(model: model, library: library)
                Picker("Archive", selection: $archive) {
                    ForEach(library.archives, id: \.archive) { Text($0.name).tag($0.archive) }
                }
                Button { create("Task") } label: { Label("Task", systemImage: "circle") }
                Button { create("Chore") } label: { Label("Chore or reminder", systemImage: "repeat") }
                Button { create("Objective") } label: { Label("Objective", systemImage: "flag") }
                Button { create("Log") } label: { Label("Log finished work", systemImage: "checkmark.circle") }
            }
            .navigationTitle("Add")
            .onAppear { archive = model.query.archive.isEmpty ? library.personal : model.query.archive }
        }.presentationDetents([.medium, .large])
    }
    private func create(_ kind: String) {
        model.showAdd = false
        model.compose(archive: archive, kind: kind)
    }
}

struct Organization: View {
    let model: Model
    let library: LibraryState
    @Environment(\.dismiss) private var dismiss
    @State private var type = 0
    @State private var archive = ""
    @State private var selected = ""
    @State private var name = ""
    @State private var shared = false
    @State private var draft: Definition?
    @State private var saving = false
    @State private var removing = false

    private var targets: [Book] { library.archives.filter { $0.role == "owner" || $0.role == "editor" } }
    private var entries: [Choice] {
        (type == 0 ? library.categories : library.views).filter { $0.archive == archive }
    }
    private var identity: String { "\(archive)/\(type)/\(selected)" }

    var body: some View {
        NavigationStack {
            Form {
                Picker("Organize", selection: $type) {
                    Text("Category").tag(0)
                    Text("View").tag(1)
                    Text("Archive").tag(2)
                }.pickerStyle(.segmented)
                if type == 2 {
                    TextField("Name", text: $name)
                    Toggle("Allow sharing", isOn: $shared)
                    Text("This archive stays on your device until published.").font(.footnote)
                } else {
                    Picker("Store in", selection: $archive) {
                        ForEach(targets, id: \.archive) { Text($0.name).tag($0.archive) }
                    }
                    Picker("Edit or create", selection: $selected) {
                        Text("Create new").tag("")
                        ForEach(entries, id: \.key) { Text($0.name).tag($0.key) }
                    }
                    if targets.first(where: { $0.archive == archive })?.kind == "shared" {
                        Text("Everyone in this shared list will see these changes.").font(.footnote)
                    }
                    if let value = Binding($draft) {
                        DefinitionFields(model: model, library: library, form: value).id(identity)
                        if !selected.isEmpty {
                            Button("Remove", role: .destructive) { removing = true }
                                .confirmationDialog("Remove \(value.wrappedValue.name)?", isPresented: $removing, titleVisibility: .visible) {
                                    Button("Remove", role: .destructive) { save(remove: true) }
                                } message: {
                                    Text(type == 1 ? "Tasks remain in their archives." : "Tasks stay in place. Child categories move up one level. Views using this category need repair.")
                                }
                        }
                    }
                }
            }
            .disabled(saving)
            .onAppear {
                if archive.isEmpty {
                    archive = targets.first(where: { $0.archive == model.query.archive })?.archive ?? library.personal
                }
            }
            .onChange(of: archive) { _, _ in selected = ""; draft = nil }
            .onChange(of: type) { _, _ in selected = ""; draft = nil }
            .onChange(of: selected) { _, _ in draft = nil }
            .task(id: identity) { await load() }
            .navigationTitle("Organize")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(saving) }
                ToolbarItem(placement: .confirmationAction) {
                    Button(selected.isEmpty ? "Create" : "Save") { save(remove: false) }
                        .disabled(saving || (type == 2 ? name : draft?.name ?? "").isEmpty)
                }
            }
            .interactiveDismissDisabled(saving)
            .sillokErrors(model)
        }
    }

    private func load() async {
        guard type != 2, !archive.isEmpty else { return }
        let current = identity
        let ref = entries.first(where: { $0.key == selected }).map {
            ItemRef(archive: archive, item: $0.key, version: $0.version)
        }
        guard selected.isEmpty || ref != nil else { return }
        do {
            let form = try await model.core.definition(archive: archive, savedView: type == 1, existing: ref)
            guard !Task.isCancelled, identity == current else { return }
            draft = form
        } catch {
            if !Task.isCancelled { model.report(error) }
        }
    }

    private func save(remove: Bool) {
        guard !saving else { return }
        saving = true
        model.run {
            defer { saving = false }
            if type == 2 {
                _ = try await model.core.newArchive(name: name, shared: shared)
            } else if let form = draft, form.archive == archive, form.savedView == (type == 1),
                      (form.original?.item ?? "") == selected {
                if remove, let target = form.original {
                    try await model.core.forget(target: target, view: form.savedView)
                    if model.query.view == target.item && model.query.viewArchive == archive {
                        model.update { $0.view = ""; $0.viewArchive = "" }
                    } else if model.query.category == target.item && model.query.archive == archive {
                        model.update { $0.category = "" }
                    }
                } else {
                    _ = try await model.core.organize(input: form)
                }
            } else { return }
            dismiss()
        }
    }
}

private struct DefinitionFields: View {
    let model: Model
    let library: LibraryState
    @Binding var form: Definition
    private var groups: [Choice] {
        library.categories.filter { $0.archive == form.archive && $0.key != form.original?.item }
    }

    var body: some View {
        Section("Details") {
            TextField("Name", text: $form.name)
            TextField("Sort order", text: $form.position).keyboardType(.numbersAndPunctuation)
            if !form.savedView {
                Picker("Parent category", selection: $form.parent) {
                    Text("Top level").tag("")
                    ForEach(groups, id: \.key) { Text($0.name).tag($0.key) }
                }
                TextField("Symbol", text: $form.icon)
                TextField("Accent · #12665C", text: $form.accent).textInputAutocapitalization(.characters)
            }
        }
        if form.savedView {
            Conditions(model: model, library: library, form: $form)
        }
    }
}
