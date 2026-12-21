import SwiftUI

extension ChoreMark {
    var caption: String {
        switch self {
        case .rest: return "Not scheduled"
        case .paused: return "Paused"
        case .skipped: return "Skipped"
        case .planned: return "Upcoming"
        case .open: return "Still open"
        case .gap: return "Gap"
        case .partial: return "Partial"
        case .done: return "Done"
        }
    }

    fileprivate var symbol: String? {
        switch self {
        case .rest: return nil
        case .paused: return "pause.fill"
        case .skipped: return "line.diagonal"
        case .planned: return "circle.fill"
        case .open: return "circle"
        case .gap: return "xmark"
        case .partial: return "circle.lefthalf.filled"
        case .done: return "checkmark"
        }
    }
}

extension ChoreRow {
    var totals: String {
        let days = checked == 1 ? "day" : "days"
        let misses = gaps == 1 ? "gap" : "gaps"
        return "\(checked) \(days) checked in · \(gaps) \(misses)"
    }
}

private struct Tile: View {
    let mark: ChoreMark?
    var percent: UInt64?

    private var fill: Color {
        switch mark {
        case .done: return .sillokGreen
        case .partial, .open: return .sillokGreen.opacity(0.14)
        case .gap: return .orange.opacity(0.17)
        case .none:
            if let percent { return .sillokGreen.opacity(0.16 + 0.0084 * Double(percent)) }
            return Color.secondary.opacity(0.08)
        default: return .secondary.opacity(0.08)
        }
    }

    var body: some View {
        RoundedRectangle(cornerRadius: 4).fill(fill)
            .overlay {
                if mark == .gap { RoundedRectangle(cornerRadius: 4).stroke(Color.primary.opacity(0.65)) }
                if let symbol = mark?.symbol {
                    Image(systemName: symbol).resizable().scaledToFit().fontWeight(.bold)
                        .frame(maxWidth: mark == .planned ? 5 : 11, maxHeight: 11)
                        .foregroundStyle(mark == .done ? Color(uiColor: .systemBackground) : Color.primary)
                }
            }.accessibilityHidden(true)
    }
}

struct ChoreKey: View {
    private let marks: [ChoreMark] = [.done, .partial, .gap, .open, .planned, .skipped, .paused, .rest]

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 114), alignment: .leading)], spacing: 6) {
                ForEach(marks, id: \.caption) { mark in
                    HStack {
                        Tile(mark: mark).frame(width: 16, height: 16)
                        Text(mark.caption).font(.caption)
                    }
                }
            }
            Text("A gap is a past scheduled day with no check-in. Partial days count as checked in.")
                .font(.footnote).foregroundStyle(.secondary)
        }
    }
}

/// Match the overview tiles. At larger type sizes, keep the range caption and omit clipped numbers.
struct RecentDates: View {
    let days: ArraySlice<Daily>

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 3) {
                ForEach(days, id: \.date) { day in
                    Text(readDay(day.date).formatted(.dateTime.day()))
                        .font(.caption2.monospacedDigit()).fixedSize().frame(maxWidth: .infinity)
                }
            }
            Color.clear.frame(height: 0)
        }
        .accessibilityHidden(true)
    }
}

struct ChoreButton: View {
    let model: Model
    let chore: ChoreRow

    var body: some View {
        Button {
            model.update { $0.archive = chore.archive; $0.only = chore.item }
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text(chore.title).font(.headline).lineLimit(2)
                    Spacer()
                    Image(systemName: "chevron.right").foregroundStyle(.secondary).accessibilityHidden(true)
                }
                let archive = model.library?.archives.first { $0.archive == chore.archive }?.name
                Text([archive, chore.totals].compactMap { $0 }.joined(separator: " · "))
                    .font(.caption).foregroundStyle(.secondary)
                HStack(spacing: 3) {
                    ForEach(chore.marks.indices.suffix(14), id: \.self) { index in
                        Tile(mark: chore.marks[index]).frame(height: 22)
                    }
                }
            }.frame(minHeight: 44).padding(.vertical, 4)
        }
        .tint(.primary)
        .accessibilityHint("Shows the full calendar and individual days")
    }
}

/// Use Monday-first month rows by default and retain the optional full-range heatmap.
struct ReportCalendar: View {
    let days: [Daily]
    let chore: ChoreRow?
    let select: (String) -> Void
    @Environment(\.calendar) private var calendar
    @State private var heatmap = false
    @State private var shown: String?

    var body: some View {
        if days.count > 31 {
            Picker("Calendar layout", selection: $heatmap) {
                Text("Months").tag(false)
                Text("Heatmap").tag(true)
            }
            .pickerStyle(.segmented)
        }
        if !heatmap || days.count <= 31 {
            monthGrid
        } else if let first = days.first {
            let date = readDay(first.date)
            let leading = (calendar.component(.weekday, from: date) - calendar.firstWeekday + 7) % 7
            let count = (leading + days.count + 6) / 7
            HStack(alignment: .top, spacing: 6) {
                VStack(alignment: .leading, spacing: 0) {
                    Color.clear.frame(height: 26)
                    ForEach(0..<7, id: \.self) { weekday in
                        let index = (calendar.firstWeekday - 1 + weekday) % 7
                        Text(calendar.shortStandaloneWeekdaySymbols[index]).font(.caption)
                            .frame(height: 46).accessibilityHidden(true)
                    }
                }
                ScrollView(.horizontal) {
                    LazyHStack(spacing: 2) {
                        ForEach(0..<count, id: \.self) { week in
                            let start = week * 7 - leading
                            VStack(spacing: 0) {
                                Text(readDay(days[max(0, start)].date).formatted(.dateTime.month().day()))
                                    .font(.caption2).frame(height: 26)
                                ForEach(0..<7, id: \.self) { weekday in
                                    let index = start + weekday
                                    if days.indices.contains(index) { cell(index) }
                                    else { Color.clear.frame(width: 44, height: 46) }
                                }
                            }
                        }
                    }
                }.defaultScrollAnchor(.trailing)
            }
        }
    }

    /// An index into the original report pairs the date with its corresponding check-in.
    @ViewBuilder private var monthGrid: some View {
        let months = Dictionary(grouping: days.indices, by: { String(days[$0].date.prefix(7)) })
        let keys = months.keys.sorted()
        if let last = keys.last {
            let active = shown.flatMap { months[$0] == nil ? nil : $0 } ?? last
            if let position = keys.firstIndex(of: active), let indices = months[active], let first = indices.first {
                let date = readDay(days[first].date)
                let leading = (calendar.component(.weekday, from: date) + 5) % 7
                HStack {
                    Button("Previous", systemImage: "chevron.left") {
                        if position > 0 { shown = keys[position - 1] }
                    }.disabled(position == 0)
                    Spacer()
                    Text(date.formatted(.dateTime.month(.wide).year())).font(.headline)
                    Spacer()
                    Button("Next", systemImage: "chevron.right") {
                        if position + 1 < keys.count { shown = keys[position + 1] }
                    }.disabled(position + 1 == keys.count)
                }.labelStyle(.iconOnly).buttonStyle(.borderless)
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(minimum: 0), spacing: 2), count: 7), spacing: 3) {
                    ForEach(0..<7, id: \.self) { index in
                        Text(calendar.shortStandaloneWeekdaySymbols[(index + 1) % 7])
                            .font(.caption2).lineLimit(1).minimumScaleFactor(0.7).accessibilityHidden(true)
                    }
                    ForEach(0..<leading, id: \.self) { _ in Color.clear.frame(height: 46) }
                    ForEach(indices, id: \.self) { index in cell(index, fixed: false) }
                }
            }
        }
    }

    private func cell(_ index: Int, fixed: Bool = true) -> some View {
        let day = days[index]
        let mark = chore?.marks[index]
        let date = readDay(day.date)
        let label = mark?.caption ?? day.percent.map { "\($0)%" } ?? "No target"
        return Button {
            select(day.date)
        } label: {
            VStack(spacing: 1) {
                Tile(mark: mark, percent: day.percent).frame(maxWidth: 40).frame(height: 23)
                Text(date.formatted(.dateTime.day())).font(.caption.monospacedDigit())
            }
            .frame(maxWidth: .infinity).frame(width: fixed ? 44 : nil, height: 46).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(date.formatted(date: .complete, time: .omitted) + ", " + label)
        .accessibilityHint("Opens the timeline")
    }
}
