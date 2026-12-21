import SwiftUI

struct PageView: View {
    @Bindable var model: Model
    let library: LibraryState
    let tab: Int
    @Environment(\.horizontalSizeClass) private var size
    @State private var complete = false
    @State private var review = false
    @State private var organize = false
    @State private var search = ""

    private var journal: Bool { model.query.section == .journal }

    var body: some View {
        VStack(spacing: 6) {
            if tab == 1 { filters }
            else { DayBar(model: model, button: tab != 3 && !journal && size != .regular) }
            if tab == 0, let report = model.reportReturn {
                HStack {
                    Button("Check-ins", systemImage: "chevron.left") { model.update { $0 = report } }
                    Spacer()
                    Button("All tasks") { model.removeFocus() }
                }.frame(minHeight: 44).padding(.horizontal)
            }
            if tab == 2 {
                Picker("History mode", selection: Binding(get: { model.query.section }, set: { pane in
                    model.update { $0.section = pane }
                })) {
                    Text("By day").tag(PaneKind.journal)
                    Text("All items").tag(PaneKind.history)
                }.pickerStyle(.segmented).padding(.horizontal)
            }
            if !search.isEmpty {
                Picker("Search fields", selection: Binding(get: { model.query.area }, set: { area in
                    model.update { $0.area = area }
                })) {
                    Text("Summary").tag(SearchScope.summary)
                    Text("+ Notes").tag(SearchScope.notes)
                    Text("+ History").tag(SearchScope.history)
                }.pickerStyle(.segmented).padding(.horizontal)
            }
            if tab == 3 {
                Insights(model: model)
            } else if let page = model.page {
                status(page)
                HStack(spacing: 0) {
                    if journal {
                        DayHistory(model: model, library: library, page: page)
                    } else {
                        list(page)
                    }
                    if size == .regular && tab != 1 && !journal {
                        Divider()
                        Timeline(model: model)
                    }
                }
            } else { ProgressView().frame(maxHeight: .infinity) }
        }
        .background(Color(uiColor: .systemGroupedBackground))
        .searchable(text: $search, prompt: "Titles, tags or categories")
        .onChange(of: search) { _, value in model.update(debounce: true) { $0.search = value; if value.isEmpty { $0.area = .summary } } }
        .sheet(isPresented: $review) { ReviewSheet(model: model) }
        .sheet(isPresented: $organize) { Organization(model: model, library: library) }
        .safeAreaInset(edge: .bottom) { if !model.selected.isEmpty { selection } }
    }

    private var filters: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack {
                Menu("List") {
                    Button("Open") { model.update { $0.section = .all } }
                    Button("Inbox") { model.update { $0.section = .inbox } }
                    Button("Upcoming") { model.update { $0.section = .upcoming } }
                    Button("Trash") { model.update { $0.section = .trash } }
                }
                Menu("Archive") {
                    Button("All archives") { model.update { $0.archive = ""; $0.category = ""; $0.parent = "" } }
                    ForEach(library.archives, id: \.archive) { book in
                        Button(book.name) { model.update { $0.archive = book.archive; $0.parent = ""; $0.category = "" } }
                    }
                }
                Menu("Category") {
                    Button("All categories") { model.update { $0.category = "" } }
                    ForEach(library.categories, id: \.key) { group in
                        Button(group.name) { model.update { $0.archive = group.archive; $0.category = group.key } }
                    }
                }
                Menu("Views") {
                    Button("Clear view") { model.update { $0.view = ""; $0.viewArchive = "" } }
                    ForEach(library.views, id: \.key) { view in
                        Button(view.name) { model.update { $0.view = view.key; $0.viewArchive = view.archive } }
                    }
                }
                if !model.query.view.isEmpty {
                    let pinned = model.query.view == model.favorite
                    Button(pinned ? "Unpin view" : "Pin view") {
                        model.run { model.favorite = try await model.core.favorite(value: pinned ? "" : model.query.view) }
                    }
                }
                if !model.query.parent.isEmpty { Button("All parents") { model.update { $0.parent = "" } } }
                Button("Organize") { organize = true }
            }
            .buttonStyle(.bordered).controlSize(.large).padding(.horizontal)
        }
    }

    private func status(_ page: Agenda) -> some View {
        HStack {
            Text(library.archives.first(where: { $0.archive == model.query.archive })?.name ?? "All archives")
            if let view = library.views.first(where: { $0.key == model.query.view }) { Text(view.name) }
            Spacer()
            if page.conflicts > 0 { Button("Review changes (\(page.conflicts))") { review = true } }
            else if page.pending > 0 { Text("\(page.pending) locally saved") }
            else { Text(model.account?.online == true ? "Connected" : "On device") }
        }.font(.caption).foregroundStyle(.secondary).padding(.horizontal)
    }

    private func list(_ page: Agenda) -> some View {
        List {
            if let proposal = page.travel {
                Section("Time zone changed") {
                    let instant = Date(timeIntervalSince1970: Double(proposal.nextMs) / 1000)
                    Text(proposal.title).font(.headline)
                    Text("Move from \(proposal.previous) to \(proposal.zone)? Next local time · \(instant.formatted(date: .abbreviated, time: .shortened))")
                    Button("Move future times") {
                        model.run { try await model.core.relocate(token: proposal.token, apply: true) }
                    }
                    Button("Keep zone") {
                        model.run { try await model.core.relocate(token: proposal.token, apply: false) }
                    }
                }
            }
            if let hint = page.empty {
                ContentUnavailableView {
                    Label(hint.title, systemImage: "checkmark.circle")
                } description: {
                    Text(hint.detail)
                }
            }
            ForEach(page.rows, id: \.identity) { row in
                if let title = row.section {
                    Text(title).font(.headline).accessibilityAddTraits(.isHeader)
                }
                TaskLine(model: model, row: row)
                    .listRowInsets(EdgeInsets(top: page.compact ? 1 : 5, leading: 8, bottom: page.compact ? 1 : 5, trailing: 6))
            }
            let finished = page.timeline.reversed().filter { $0.finished != nil }
            if !finished.isEmpty {
                let title = model.query.date == dayString(Date()) ? "Done today" : "Done on this day"
                DisclosureGroup("\(title) · \(finished.count)\(page.condensed ? "+" : "")") {
                    ForEach(Array(finished.enumerated()), id: \.offset) { _, tick in
                        if let version = tick.finished {
                            Button {
                                model.history = ItemRef(archive: tick.archive, item: tick.item, version: version)
                            } label: {
                                HStack {
                                    Text(instant(tick.whenMs), style: .time).monospacedDigit().foregroundStyle(.secondary)
                                    Text(tick.label).multilineTextAlignment(.leading)
                                }
                                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                            }
                        }
                    }
                }
            }
            if page.condensed { Text("Limited timeline. Narrow your filters for more detail.").font(.footnote) }
            if let next = page.cursor { Button("Next page") { model.update { $0.cursor = next } } }
            if model.query.cursor != nil { Button("First page") { model.update { $0.cursor = nil } } }
        }
        .listStyle(.insetGrouped).contentMargins(.top, 6, for: .scrollContent)
    }

    private var selection: some View {
        HStack {
            Button("Clear (\(model.selected.count))") { model.selected.removeAll() }
            Spacer()
            Menu("Category") {
                ForEach(library.categories.filter { $0.archive == model.selected.first?.archive }, id: \.key) { item in
                    Button("Add \(item.name)") { model.batch(.attach, value: item.key) }
                    Button("Remove \(item.name)") { model.batch(.detach, value: item.key) }
                }
            }
            Button("Complete") { complete = true }
        }
        .padding().background(.regularMaterial)
        .confirmationDialog("Complete entire tasks and stop future reminders?", isPresented: $complete, titleVisibility: .visible) {
            Button("Complete all selected") { model.batch(.complete) }
        }
    }
}

struct DayBar: View {
    let model: Model
    var button = false
    var body: some View {
        HStack {
            Button { model.shift(-1) } label: { Image(systemName: "chevron.left").frame(width: 44, height: 44) }
                .accessibilityLabel("Previous day")
            Spacer()
            Button(readDay(model.query.date).formatted(.dateTime.weekday().month().day())) {
                model.update { $0.date = dayString(Date()) }
            }.font(.headline).accessibilityHint("Jump to today")
            Spacer()
            Button { model.shift(1) } label: { Image(systemName: "chevron.right").frame(width: 44, height: 44) }
                .accessibilityLabel("Next day")
            if button { Button("Timeline") { model.showTimeline = true }.frame(minHeight: 44) }
        }.padding(.horizontal, 12)
    }
}
