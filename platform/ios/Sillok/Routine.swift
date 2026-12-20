import SwiftUI

struct Routine: View {
    let model: Model
    @Binding var draft: Composer
    let shared: Bool
    @State private var preview: [String] = []
    private let presets = ["Once", "Daily", "Hourly", "Weekly", "Interval", "Monthly", "Last weekday",
                           "Yearly", "After completion", "Daily goal", "Weekly goal"]
    private var mode: String { draft.preset }
    private var minutes: Bool { ["Hourly", "Interval", "After completion"].contains(mode) }

    private func field(_ key: String) -> Binding<String> {
        Binding(get: { draft.fields[key] ?? "" }, set: { draft.fields[key] = $0 })
    }

    private func date(_ key: String) -> Binding<Date> {
        Binding(get: { readDay(draft.fields[key] ?? "") }, set: { draft.fields[key] = dayString($0) })
    }

    private func time(_ key: String) -> Binding<Date> {
        Binding(get: {
            readTime(String(draft.fields[key]?.prefix(5) ?? ""))
        }, set: { value in
            var values = (draft.fields[key] ?? "").split(separator: ",").map(String.init)
            if values.isEmpty { values.append(timeString(value)) } else { values[0] = timeString(value) }
            draft.fields[key] = values.joined(separator: ",")
        })
    }

    var body: some View {
        Section("Timing") {
            Picker("Repeat", selection: $draft.preset) {
                ForEach(presets, id: \.self) { Text($0).tag($0) }
            }
            .onChange(of: draft.preset) { _, preset in
                draft.fields["step"] = minutes ? "60" : "1"
                if preset == "Weekly" && draft.days == 127 { draft.days = 31 }
                if preset == "Once" || minutes { draft.fields["times"] = String(draft.fields["times"]?.prefix(5) ?? "") }
            }
            DatePicker("Start", selection: date("start"), displayedComponents: .date)
            DatePicker("Time", selection: time("times"), displayedComponents: .hourAndMinute)
            if !minutes && mode != "Once" {
                LabeledContent("Times") { TextField("08:00, 16:00", text: field("times")).multilineTextAlignment(.trailing) }
            }
            if !mode.hasSuffix("goal") && mode != "Once" {
                LabeledContent(minutes ? "Interval in minutes" : "Repeat every") {
                    TextField("1", text: field("step")).keyboardType(.numberPad).multilineTextAlignment(.trailing)
                }
            }
            if mode == "Interval" {
                Toggle("Limit hours", isOn: Binding(get: { draft.fields["windowStart"] != "" },
                                                    set: { draft.fields["windowStart"] = $0 ? "08:00" : "" }))
                if draft.fields["windowStart"] != "" {
                    DatePicker("From", selection: time("windowStart"), displayedComponents: .hourAndMinute)
                }
            }
            if mode == "Hourly" || (mode == "Interval" && draft.fields["windowStart"] != "") {
                DatePicker("Until", selection: time("windowEnd"), displayedComponents: .hourAndMinute)
            }
            specifics
        }
        Section("Next seven days") {
            ForEach(preview.indices, id: \.self) { index in Text(preview[index]).font(.subheadline.monospacedDigit()) }
        }
        .task(id: draft) {
            do {
                try await Task.sleep(for: .milliseconds(170))
                preview = try await model.core.preview(draft: draft)
            } catch is CancellationError {
                return
            } catch Fault.Invalid(let detail) { preview = [detail] }
            catch { preview = ["Check the schedule and time zone."] }
        }
        Section("Reminders") {
            Toggle("Enabled", isOn: $draft.enabled)
            if draft.enabled {
                Toggle("Strong alert", isOn: $draft.strong)
                if !model.coverage.allowed || draft.strong && !model.coverage.alarms {
                    AlertAccess(model: model, strong: draft.strong)
                }
                Toggle("Quiet hours", isOn: $draft.quiet)
                if draft.quiet {
                    DatePicker("From", selection: time("quietFrom"), displayedComponents: .hourAndMinute)
                    DatePicker("Until", selection: time("quietUntil"), displayedComponents: .hourAndMinute)
                    Toggle("Defer until quiet hours end", isOn: $draft.defer)
                }
            }
        }
        Section {
            DisclosureGroup("More options") {
                TextField("Time zone", text: field("zone")).textInputAutocapitalization(.never)
                if shared { TextField("anyone, each or member ID", text: field("assignee")).textInputAutocapitalization(.never) }
                else if mode != "Interval" && mode != "After completion" { Toggle("Follow me with confirmation", isOn: $draft.follow) }
                OptionalDay(label: "Ends on", value: field("through"))
                TextField("Stop after this many times", text: field("count")).keyboardType(.numberPad)
                if mode.hasPrefix("Weekly") {
                    TextField("Week start, Monday = 1", text: field("weekStart")).keyboardType(.numberPad)
                }
                TextField("Unit", text: field("unit"))
                if draft.fields["unit"] != "" {
                    LabeledContent("Decimal places") { TextField("0", text: field("scale")).keyboardType(.numberPad) }
                    LabeledContent("Scaled units") { TextField("1", text: field("amount")).keyboardType(.numberPad) }
                }
                OptionalDay(label: "Pause from", value: field("pauseFrom"))
                OptionalDay(label: "Pause through", value: field("pauseUntil"))
                Toggle("Clear existing pauses", isOn: $draft.clearPauses)
            }
        }
    }

    @ViewBuilder private var specifics: some View {
        if mode == "Weekly" || mode == "Hourly" {
            DisclosureGroup("Days") {
                let days = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
                ForEach(days.indices, id: \.self) { index in
                    let flag = UInt8(1 << index)
                    Toggle(days[index], isOn: Binding(get: { draft.days & flag != 0 },
                        set: { active in draft.days = active ? draft.days | flag : draft.days & ~flag }))
                }
            }
        }
        if mode == "Yearly" { LabeledContent("Month") { TextField("1", text: field("month")).keyboardType(.numberPad) } }
        if mode == "Monthly" || mode == "Yearly" {
            LabeledContent("Day of month") { TextField("1", text: field("monthDay")).keyboardType(.numberPad) }
            Toggle("Use last valid day", isOn: $draft.last)
        }
        if mode.hasSuffix("goal") {
            LabeledContent("Target") { TextField("3", text: field("target")).keyboardType(.numberPad) }
        }
    }
}
