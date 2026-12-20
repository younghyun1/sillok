import SwiftUI

struct Insights: View {
    let model: Model
    @State private var detail: Daily?
    private func describe(_ day: Daily) -> String {
        "\(day.done) done · \(day.missed) missed · \(day.skipped) skipped · \(day.paused) paused · \(day.work) work"
    }

    var body: some View {
        List {
            if !model.query.only.isEmpty {
                HStack {
                    Text(model.page?.rows.first { $0.identity.archive == model.query.archive &&
                        $0.identity.item == model.query.only }?.title ?? "One task").lineLimit(2)
                    Spacer()
                    Button("Entire archive") { model.update { $0.only = "" } }
                }
            }
            Picker("Range", selection: Binding(get: { model.dayCount }, set: { model.dayCount = $0; model.load() })) {
                Text("5 weeks").tag(35)
                Text("Quarter").tag(91)
                Text("Year").tag(365)
            }.pickerStyle(.segmented)
            if let report = model.stats {
                if report.incomplete { Text("Partial results. Choose a smaller range or archive.") }
                Section("Consistency") {
                    ScrollView(.horizontal) {
                        let size: CGFloat = model.dayCount == 35 ? 32 : 16
                        LazyHGrid(rows: Array(repeating: GridItem(.fixed(size), spacing: 4), count: 7), spacing: 4) {
                            ForEach(report.days, id: \.date) { day in
                                Button {
                                    detail = day
                                } label: {
                                    let shade = day.percent.map { 0.16 + 0.0084 * Double($0) } ?? 0.08
                                    RoundedRectangle(cornerRadius: 5).fill(Color.sillokGreen.opacity(shade))
                                        .frame(width: size, height: size)
                                }.buttonStyle(.plain).accessibilityLabel(day.date + ", " + describe(day))
                            }
                        }
                    }.defaultScrollAnchor(.trailing)
                    Text("Darker cells show a greater share completed.").font(.footnote).foregroundStyle(.secondary)
                }
                Section("By day") {
                    ForEach(report.days.reversed(), id: \.date) { day in
                        Button { detail = day } label: {
                            VStack(alignment: .leading) {
                                HStack {
                                    Text(readDay(day.date).formatted(.dateTime.weekday().month().day()))
                                    Spacer()
                                    Text(day.percent.map { "\($0)%" } ?? "No target").monospacedDigit()
                                }
                                Text(describe(day)).font(.caption).foregroundStyle(.secondary)
                            }
                            .frame(minHeight: 44)
                        }.tint(.primary)
                    }
                }
            } else { ProgressView() }
        }
        .sheet(isPresented: Binding(get: { detail != nil }, set: { if !$0 { detail = nil } })) {
            if let day = detail {
                VStack(alignment: .leading, spacing: 12) {
                    Text(day.date).font(.title2.bold())
                    Text(describe(day))
                    Text("\(day.late) late · \(day.planned) upcoming")
                    Button("Show day") {
                        detail = nil
                        model.update { $0.section = .today; $0.date = day.date }
                    }.buttonStyle(.borderedProminent)
                }.padding().presentationDetents([.medium])
            }
        }
    }
}
