import Foundation

extension Model {
    func update(debounce: Bool = false, turning: Bool = false, _ apply: (inout Browse) -> Void) {
        if !turning { pages = PagePath() }
        selected.removeAll()
        let prior = query
        query.cursor = nil
        apply(&query)
        if query.cursor != prior.cursor || query.date != prior.date || query.section != prior.section ||
            query.archive != prior.archive || query.only != prior.only { page = nil }
        if query.section != .today || reportReturn?.only != query.only { reportReturn = nil }
        if query.section == .insights {
            if !query.only.isEmpty && prior.only.isEmpty { reportArchive = prior.archive }
            if query != prior { stats = nil }
        } else if reportReturn == nil { query.only = "" }
        if query.only.isEmpty { reportArchive = nil }
        load(debounce: debounce)
    }

    func showReportDay(_ date: String) {
        reportReturn = query
        update { $0.section = .today; $0.date = date }
        showTimeline = true
    }

    func removeFocus() {
        let archive = reportArchive ?? query.archive
        reportReturn = nil
        update { $0.only = ""; $0.archive = archive }
    }

    func load(debounce: Bool = false) {
        loading?.cancel()
        var source = query
        loading = run { [self] in
            if debounce { try await Task.sleep(for: .milliseconds(160)) }
            let boundary: Int64?
            if source.section == .insights {
                guard let start = Calendar(identifier: .gregorian).date(byAdding: .day, value: 1 - dayCount,
                                                                         to: readDay(source.date)) else { return }
                source.date = dayString(start)
                let values = try await core.insights(browse: source, days: UInt16(dayCount))
                try Task.checkCancellation()
                stats = values
                boundary = values.refreshMs
            } else {
                let result = try await core.agendaPage(browse: source, limit: pageSize)
                try Task.checkCancellation()
                if source.cursor != nil && result.cursor == nil && result.rows.isEmpty && result.timeline.isEmpty {
                    update { $0.cursor = nil }
                    return
                }
                page = result
                boundary = result.refreshMs
            }
            guard foreground else { return }
            let calendar = Calendar.autoupdatingCurrent
            guard let next = calendar.date(byAdding: .day, value: 1, to: calendar.startOfDay(for: Date())) else { return }
            let deadline = min(next, boundary.map { Date(timeIntervalSince1970: Double($0) / 1000) } ?? next)
            try await Task.sleep(for: .seconds(max(0.001, deadline.timeIntervalSinceNow)))
            try Task.checkCancellation()
            guard foreground else { return }
            refreshDay()
            load()
        }
    }

    /// A cursor describes one civil window. Discard it when that window changes.
    func refreshDay() {
        let day = dayString(Date())
        let follow = (query.section == .today || query.section == .insights) && query.date == yesterday
        let date = follow ? day : query.date
        let zone = TimeZone.current.identifier
        if query.zone != zone || query.date != date {
            pages = PagePath()
            query.cursor = nil
            query.date = date
            query.zone = zone
            page = nil
        }
        yesterday = day
    }

    func shift(_ distance: Int) {
        guard let date = Calendar(identifier: .gregorian).date(byAdding: .day, value: distance, to: readDay(query.date)) else { return }
        update { $0.date = dayString(date) }
    }

    func compose(_ row: ItemRef? = nil, archive: String? = nil, kind: String? = nil) {
        guard let library else { return }
        let session = lifetime
        let id = row?.archive ?? archive ?? (query.archive.isEmpty ? library.personal : query.archive)
        run { [self] in
            var form = try await core.compose(archive: id, item: row?.item ?? "", date: query.date,
                                              zone: query.zone, time: timeString(Date().addingTimeInterval(600)))
            if let kind { form.kind = kind }
            if open && lifetime == session { editor = form }
        }
    }

    func save(_ draft: Composer) async throws {
        try await core.save(draft: draft)
        guard open else { return }
        editor = nil
        feedback = Feedback(title: "Saved")
        refreshAlarms()
    }

    func check(_ slot: Occurrence, _ action: CheckIn, amount: UInt32) {
        run { [self] in
            let id = try await core.record(token: slot.token, change: action, amount: amount, undo: nil)
            guard open else { return }
            if action == .undo { feedback = Feedback(title: "Undone"); return }
            let title = action == .snooze ? "Snoozed" : action == .skip ? "Skipped once" : "Recorded"
            feedback = Feedback(title: title) { [weak self] in
                guard let self else { return }
                self.run { _ = try await self.core.record(token: slot.token, change: .undo, amount: amount, undo: id) }
            }
        }
    }

    func toggle(_ row: TaskRow) {
        if let slot = row.slot, slot.available {
            check(slot, .done, amount: row.amount)
        } else if !row.scheduled && row.editable {
            let prior: EditBatch
            switch row.status {
            case "Completed": prior = .complete
            case "Active": prior = .activate
            case "Blocked": prior = .block
            default: prior = .reopen
            }
            run { [self] in
                let updated = try await core.patch(rows: [row.identity], change: row.completed ? .reopen : .complete, value: "")
                guard open else { return }
                feedback = Feedback(title: row.completed ? "Reopened" : "Completed") { [weak self] in
                    guard let self else { return }
                    self.run { _ = try await self.core.patch(rows: updated, change: prior, value: "") }
                }
            }
        }
    }

    func pick(_ key: ItemRef) {
        if let index = selected.firstIndex(of: key) {
            selected.remove(at: index)
        } else if selected.count >= 128 {
            issue = "Select up to 128 items."
        } else if let first = selected.first, first.archive != key.archive {
            issue = "Choose items in the same archive."
        } else { selected.append(key) }
    }

    func batch(_ change: EditBatch, value: String = "") {
        let rows = selected
        run { [self] in
            _ = try await core.patch(rows: rows, change: change, value: value)
            selected.removeAll()
            feedback = Feedback(title: "Updated \(rows.count) items")
        }
    }
}
