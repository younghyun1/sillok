import SwiftUI

struct Insights: View {
    let model: Model
    @State private var chorePage = 0

    private func describe(_ day: Daily) -> String {
        "\(day.done) done · \(day.missed) unlogged · \(day.skipped) skipped · \(day.paused) paused" +
            (day.work > 0 ? " · \(day.work) work events" : "")
    }

    var body: some View {
        List {
            Picker("Range", selection: Binding(get: { model.dayCount }, set: {
                guard model.dayCount != $0 else { return }
                chorePage = 0
                model.dayCount = $0
                model.stats = nil
                model.load()
            })) {
                Text("5 weeks").tag(35)
                Text("13 weeks").tag(91)
                Text("Year").tag(365)
            }.pickerStyle(.segmented)
            if !model.query.only.isEmpty {
                Button("All check-ins", systemImage: "chevron.left") { model.removeFocus() }.frame(minHeight: 44)
            }
            if let report = model.stats {
                let row = report.chores.first { $0.archive == model.query.archive && $0.item == model.query.only }
                if report.incomplete { Text("Partial results. Choose a smaller range or archive.") }
                if model.query.only.isEmpty { overview(report) }
                else if let row { detail(row) }
                if report.moreChores {
                    Text("Some chores are hidden. Narrow your search or shorten the range.").font(.footnote)
                }
                Section(row == nil ? "Scheduled times" : "Chore calendar") {
                    ReportCalendar(days: report.days, chore: row, select: model.showReportDay)
                    if row == nil {
                        Text("Darker cells show a greater share completed.").font(.footnote).foregroundStyle(.secondary)
                    } else { ChoreKey() }
                }
                Section("By day") {
                    ForEach(report.days.indices.reversed(), id: \.self) { index in
                        dayLine(report.days[index], mark: row?.marks[index])
                    }
                }
            } else { ProgressView() }
        }
        .id(model.query.only)
    }

    private func overview(_ report: Stats) -> some View {
        Section {
            Button("Add chore", systemImage: "plus") { model.compose(kind: "Chore") }.frame(minHeight: 44)
            if report.chores.isEmpty {
                if !report.moreChores {
                    Text("No chores here yet. Try one small action, like stretching after breakfast.").font(.footnote)
                }
            } else {
                let recent = report.days.suffix(14)
                if let first = recent.first, let last = recent.last {
                    let start = readDay(first.date).formatted(.dateTime.month().day())
                    let end = readDay(last.date).formatted(.dateTime.month().day())
                    VStack(alignment: .leading, spacing: 8) {
                        Text("\(start) to \(end) · Totals for all \(report.days.count) days")
                            .font(.caption).foregroundStyle(.secondary)
                        RecentDates(days: recent)
                    }
                }
                let last = (report.chores.count - 1) / 6
                let current = min(chorePage, last)
                ForEach(report.chores.indices.dropFirst(current * 6).prefix(6), id: \.self) { index in
                    ChoreButton(model: model, chore: report.chores[index])
                }
                if last > 0 {
                    PageControls(number: current + 1, previous: current > 0, next: current < last) { direction in
                        chorePage = direction == 0 ? 0 : max(0, min(last, current + direction))
                    }
                }
                ChoreKey()
            }
        } header: { Text("Chore check-ins") }
    }

    private func detail(_ row: ChoreRow) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 6) {
                Text(row.title).font(.headline)
                Text(row.totals).font(.subheadline).foregroundStyle(.secondary)
            }
            Button("Open today") { model.showReportDay(dayString(Date())) }.frame(minHeight: 44)
            Button("Details") { model.compose(ItemRef(archive: row.archive, item: row.item, version: "")) }
                .frame(minHeight: 44)
            if let date = row.lastGap {
                Button("Last gap · " + readDay(date).formatted(.dateTime.weekday().month().day())) {
                    model.showReportDay(date)
                }.frame(minHeight: 44)
                let times = row.returns == 1 ? "once" : "\(row.returns) times"
                Text(row.returns > 0 ? "You picked this up again \(times) after a break." :
                        "Your next check-in counts. Past gaps can stay as they are.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
        }
    }

    private func dayLine(_ day: Daily, mark: ChoreMark?) -> some View {
        Button { model.showReportDay(day.date) } label: {
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text(readDay(day.date).formatted(.dateTime.weekday().month().day()))
                    Spacer()
                    Text(mark?.caption ?? day.percent.map { "\($0)%" } ?? "No target").monospacedDigit()
                }
                Text(describe(day)).font(.caption).foregroundStyle(.secondary)
                if day.late != 0 || day.planned != 0 {
                    Text("\(day.late) late · \(day.planned) upcoming").font(.caption).foregroundStyle(.secondary)
                }
            }
            .frame(minHeight: 44)
        }.tint(.primary).accessibilityHint("Opens the timeline")
    }
}
