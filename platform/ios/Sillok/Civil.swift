import Foundation

/// Use numeric civil dates for Rust. Display dates use the user's locale.
private func civilFormatter(_ pattern: String) -> DateFormatter {
    let formatter = DateFormatter()
    formatter.locale = Locale(identifier: "en_US_POSIX")
    formatter.calendar = Calendar(identifier: .gregorian)
    formatter.timeZone = .autoupdatingCurrent
    formatter.dateFormat = pattern
    formatter.isLenient = false
    return formatter
}

private let dayFormat = civilFormatter("yyyy-MM-dd")
// Some regions skipped midnight at DST transitions. Noon still represents the same civil day.
private let dayAtNoon = civilFormatter("yyyy-MM-dd HH:mm")
private let timeFormat = civilFormatter("HH:mm")
func dayString(_ value: Date) -> String { dayFormat.string(from: value) }
func timeString(_ value: Date) -> String { timeFormat.string(from: value) }
func readDay(_ raw: String) -> Date { dayAtNoon.date(from: raw + " 12:00") ?? Date() }
func readTime(_ raw: String) -> Date { timeFormat.date(from: raw) ?? Date() }

extension Browse {
    static func initial() -> Browse {
        Browse(section: .today, date: dayString(Date()), zone: TimeZone.current.identifier, search: "", area: .summary,
               archive: "", category: "", viewArchive: "", view: "", parent: "", only: "", cursor: nil)
    }
}

func instant(_ millis: Int64) -> Date { Date(timeIntervalSince1970: Double(millis) / 1000) }
