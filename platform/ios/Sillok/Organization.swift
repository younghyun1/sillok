import SwiftUI

struct NewItem: View {
    let model: Model
    let library: Library
    @State private var archive = ""
    var body: some View {
        NavigationStack {
            List {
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
    let library: Library
    @Environment(\.dismiss) private var dismiss
    @State private var type = 0
    @State private var archive = ""
    @State private var category = ""
    @State private var name = ""
    @State private var tag = ""
    @State private var recurring = false
    @State private var shared = false

    var body: some View {
        NavigationStack {
            Form {
                Picker("Create", selection: $type) {
                    Text("Category").tag(0)
                    Text("View").tag(1)
                    Text("Archive").tag(2)
                }.pickerStyle(.segmented)
                TextField("Name", text: $name)
                if type == 2 {
                    Toggle("Allow sharing", isOn: $shared)
                    Text("This archive stays on your device until published.").font(.footnote)
                } else {
                    Picker("Archive", selection: $archive) {
                        ForEach(library.archives, id: \.archive) { Text($0.name).tag($0.archive) }
                    }
                    Picker(type == 0 ? "Parent" : "Category", selection: $category) {
                        Text("None").tag("")
                        ForEach(library.categories.filter { $0.archive == archive }, id: \.key) { Text($0.name).tag($0.key) }
                    }
                    if type == 1 {
                        TextField("Tag", text: $tag)
                        Toggle("Recurring items only", isOn: $recurring)
                    }
                }
            }
            .onAppear { archive = model.query.archive.isEmpty ? library.personal : model.query.archive }
            .onChange(of: archive) { _, _ in category = "" }
            .navigationTitle("Organize")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        model.run {
                            if type == 2 { _ = try await model.core.newArchive(name: name, shared: shared) }
                            else {
                                let entry = Definition(archive: archive, name: name, parent: category, tag: tag,
                                                       category: category, recurring: recurring, savedView: type == 1)
                                _ = try await model.core.organize(input: entry)
                            }
                            dismiss()
                        }
                    }.disabled(name.isEmpty)
                }
            }
            .sillokErrors(model)
        }
    }
}
