import SwiftUI

private extension MatchField {
    var title: String { String(describing: self).capitalized }
    var options: [String] {
        switch self {
        case .frequency: ["daily", "weekly", "monthly", "yearly", "once", "hourly", "elapsed", "after", "goal"]
        case .status: ["open", "active", "blocked", "completed"]
        case .kind: ["task", "objective"]
        default: []
        }
    }
}

private extension Clause {
    var title: String {
        switch self {
        case .all: "All"
        case .anyMatch: "Any"
        case .exclude: "Exclude"
        }
    }
}

struct Conditions: View {
    let model: Model
    let library: LibraryState
    @Binding var form: Definition
    @State private var field = MatchField.recurring
    @State private var clause = Clause.all
    @State private var value = ""
    @State private var from = Date()
    @State private var through = Date()

    private var fields: [MatchField] {
        var result: [MatchField] = [.recurring, .frequency, .category, .status, .tag, .kind, .repository, .parent, .due]
        if form.archive == library.personal { result.append(.archive) }
        return result
    }
    private var groups: [Choice] { library.categories.filter { $0.archive == form.archive } }
    private var pending: Criterion {
        Criterion(clause: clause, field: field, value: field == .due ? dayString(from) : value,
                  through: field == .due ? dayString(through) : "")
    }

    var body: some View {
        Section("Layout") {
            Picker("Group by", selection: $form.groupBy) {
                ForEach(["none", "archive", "parent", "day", "status"], id: \.self) {
                    Text($0.capitalized).tag($0)
                }
            }
            Toggle("Compact view", isOn: $form.compact)
        }
        Section("Conditions") {
            if form.terms.isEmpty { Text("Includes all accessible rows in scope.").foregroundStyle(.secondary) }
            ForEach(Array(form.terms.enumerated()), id: \.offset) { index, term in
                HStack {
                    VStack(alignment: .leading) {
                        Text("\(term.clause.title) · \(term.field.title)")
                        if term.field != .recurring { Text(detail(term)).font(.footnote) }
                    }
                    Spacer()
                    Button("Remove", role: .destructive) { form.terms.remove(at: index) }
                        .buttonStyle(.borderless)
                }
            }
            Picker("Match", selection: $clause) {
                ForEach([Clause.all, .anyMatch, .exclude], id: \.self) { Text($0.title).tag($0) }
            }.pickerStyle(.segmented)
            Picker("Condition", selection: $field) {
                ForEach(fields, id: \.self) { Text($0.title).tag($0) }
            }.onChange(of: field) { _, new in value = new.options.first ?? "" }
            fieldControl
            Button("Add condition") { form.terms.append(pending) }
                .disabled(form.terms.count >= 64 || form.terms.contains(pending) ||
                    (field != .recurring && pending.value.isEmpty) || (field == .due && pending.value > pending.through))
        }
    }

    @ViewBuilder private var fieldControl: some View {
        switch field {
        case .recurring: EmptyView()
        case .category:
            Picker("Category", selection: $value) {
                Text("Select category").tag("")
                ForEach(groups, id: \.key) { Text($0.name).tag($0.key) }
            }
        case .archive:
            Picker("Archive", selection: $value) {
                Text("Select archive").tag("")
                ForEach(library.archives, id: \.archive) { Text($0.name).tag($0.archive) }
            }
        case .parent:
            NavigationLink(value.isEmpty ? "Choose parent" : "Change parent") {
                ParentPicker(model: model, archive: form.archive, excluding: "", parent: $value)
            }
        case .due:
            DatePicker("From", selection: $from, displayedComponents: .date)
            DatePicker("Through", selection: $through, displayedComponents: .date)
        case .repository, .tag:
            TextField(field.title, text: $value).textInputAutocapitalization(.never).autocorrectionDisabled()
        default:
            Picker(field.title, selection: $value) {
                ForEach(field.options, id: \.self) { Text($0.capitalized).tag($0) }
            }
        }
    }

    private func detail(_ term: Criterion) -> String {
        switch term.field {
        case .category: groups.first(where: { $0.key == term.value })?.name ?? "Removed category"
        case .archive: library.archives.first(where: { $0.archive == term.value })?.name ?? "Unavailable archive"
        case .due: "\(term.value) – \(term.through)"
        default: term.value
        }
    }
}
