import SwiftUI

/// Keep an empty list valid for a goal without reminders. Commit only the picker being edited.
struct ReminderTimes: View {
    @Binding var raw: String
    let optional: Bool
    @State private var adding = false
    @State private var candidate = Date()

    private var times: [String] {
        raw.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }
    }

    private func binding(_ index: Int) -> Binding<Date> {
        Binding(get: {
            let values = times
            return values.indices.contains(index) ? readTime(values[index]) : Date()
        }, set: { next in
            var values = times
            guard values.indices.contains(index) else { return }
            values[index] = timeString(next)
            raw = values.joined(separator: ",")
        })
    }

    var body: some View {
        let values = times
        ForEach(values.indices, id: \.self) { index in
            HStack {
                DatePicker(values.count > 1 ? "Time \(index + 1)" : "Time", selection: binding(index),
                           displayedComponents: .hourAndMinute)
                if values.count > 1 || optional {
                    Button {
                        var next = values
                        next.remove(at: index)
                        raw = next.joined(separator: ",")
                    } label: { Image(systemName: "minus.circle").frame(width: 44, height: 44) }
                    .buttonStyle(.borderless).accessibilityLabel("Remove \(values[index])")
                }
            }
        }
        if values.count < 96 {
            Button("Add time", systemImage: "plus") { candidate = Date(); adding = true }
                .frame(minHeight: 44)
                .sheet(isPresented: $adding) {
                    NavigationStack {
                        DatePicker("Reminder time", selection: $candidate, displayedComponents: .hourAndMinute)
                            .datePickerStyle(.wheel).labelsHidden()
                            .navigationTitle("Add time").navigationBarTitleDisplayMode(.inline)
                            .toolbar {
                                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { adding = false } }
                                ToolbarItem(placement: .confirmationAction) {
                                    Button("Add") {
                                        raw = (values + [timeString(candidate)]).joined(separator: ",")
                                        adding = false
                                    }.disabled(values.contains(timeString(candidate)))
                                }
                            }
                    }.presentationDetents([.medium, .large])
                }
        }
        if optional { Text("Times are optional. Extra reminders do not change the goal.").font(.footnote) }
    }
}
