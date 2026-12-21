import SwiftUI

struct PageControls: View {
    let number: Int
    let previous: Bool
    let next: Bool
    let go: (Int) -> Void

    var body: some View {
        HStack {
            if number > 2 {
                Button { go(0) } label: { Image(systemName: "chevron.left.2").frame(minWidth: 36, minHeight: 44) }
                    .accessibilityLabel("First page")
            }
            Spacer(minLength: 0)
            Button { go(-1) } label: { Image(systemName: "chevron.left").frame(minWidth: 44, minHeight: 44) }
                .accessibilityLabel("Previous page").disabled(!previous)
            Text("Page \(number)").font(.subheadline.monospacedDigit())
            Button { go(1) } label: { Image(systemName: "chevron.right").frame(minWidth: 44, minHeight: 44) }
                .accessibilityLabel("Next page").disabled(!next)
            Spacer(minLength: 0)
        }
        .buttonStyle(.borderless)
    }
}

struct PageSize: View {
    @Binding var size: UInt16

    var body: some View {
        Picker("Items per page", selection: $size) {
            ForEach([UInt16(16), 32, 48, 64, 128], id: \.self) { value in
                Text("\(value)").tag(value)
            }
        }
    }
}

struct ListPager: View {
    let model: Model
    let page: Agenda

    var body: some View {
        if model.selected.isEmpty && (model.query.section != .today || page.cursor != nil || model.pages.number > 1 || page.rows.count >= 16) {
            PageControls(number: model.pages.number, previous: !model.pages.prior.isEmpty, next: page.cursor != nil) { direction in
                model.pages.go(direction, next: page.cursor)
                let cursor = model.pages.current
                model.update(turning: true) { $0.cursor = cursor }
            }
            PageSize(size: Binding(get: { model.pageSize }, set: { value in
                guard value != model.pageSize else { return }
                model.pageSize = value
                model.update { $0.cursor = nil }
            }))
        }
    }
}

struct ParentPicker: View {
    let model: Model
    let archive: String
    let excluding: String
    @Binding var parent: String
    var exactTask = false
    @Environment(\.dismiss) private var dismiss
    @State private var search = ""
    @State private var completed = false
    @State private var pages = PagePath<ParentCursor>()
    @State private var choices: ParentOptions?

    private var filter: ParentFilter {
        ParentFilter(archive: archive, excluding: excluding, chosen: parent, text: search, completed: completed,
                     exactTask: exactTask, after: pages.current)
    }

    var body: some View {
        List {
            Toggle("Include completed", isOn: $completed)
            Button("No parent") { parent = ""; dismiss() }
            if let choices {
                if let current = choices.selected {
                    Text("Current · " + current.title).lineLimit(1).foregroundStyle(.secondary)
                }
                if choices.rows.isEmpty { Text("No matching objectives in this archive.").foregroundStyle(.secondary) }
                ForEach(choices.rows, id: \.item) { row in
                    Button { parent = row.item; dismiss() } label: {
                        HStack {
                            Text(row.title).lineLimit(1)
                            if row.completed { Text("Done").font(.caption) }
                            Spacer()
                            if row.item == parent { Image(systemName: "checkmark") }
                        }
                    }
                }
                if choices.next != nil || pages.number > 1 {
                    PageControls(number: pages.number, previous: !pages.prior.isEmpty, next: choices.next != nil) { direction in
                        pages.go(direction, next: choices.next)
                    }
                }
            } else { ProgressView() }
        }
        .navigationTitle("Parent objective")
        .searchable(text: $search)
        .onChange(of: search) { pages = PagePath() }
        .onChange(of: completed) { pages = PagePath() }
        .task(id: filter) {
            choices = nil
            let request = filter
            do {
                if request.after == nil && !request.text.isEmpty { try await Task.sleep(for: .milliseconds(160)) }
                let result = try await model.core.findParents(filter: request)
                try Task.checkCancellation()
                choices = result
            } catch is CancellationError { return }
            catch { if !Task.isCancelled { model.report(error) } }
        }
    }
}
