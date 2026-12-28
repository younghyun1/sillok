import XCTest
@testable import Sillok

final class NativeTests: XCTestCase {
    private func profile() throws -> Mobile {
        let root = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        addTeardownBlock { try FileManager.default.removeItem(at: root) }
        return Mobile(directory: root.resolvingSymlinksInPath().path)
    }

    func testCivilDatesAndInstants() {
        for raw in ["2018-11-04", "2026-03-08", "2026-11-01", "2028-02-29"] {
            XCTAssertEqual(dayString(readDay(raw)), raw)
        }
        XCTAssertEqual(timeString(readTime("08:03")), "08:03")
        XCTAssertEqual(instant(1_000).timeIntervalSince1970, 1)
    }

    func testCursorHistoryBoundAndReturnToFirstPage() {
        var path = PagePath<Int>()
        for i in 1...1030 { path.go(1, next: i) }
        XCTAssertEqual(path.prior.count, 1024)
        XCTAssertEqual(path.number, 1031)
        path.go(-1, next: nil)
        XCTAssertEqual(path.current, 1029)
        path.go(0, next: nil)
        path.go(1, next: 7)
        path.go(-1, next: nil)
        XCTAssertNil(path.current)
        XCTAssertEqual(path.number, 1)
        XCTAssertTrue(path.prior.isEmpty)
    }

    func testOfflineColdAccessAndLock() async throws {
        let phone = try profile()
        let kit = try phone.newKit()
        let data = try await phone.unlock(password: "synthetic unlock password", newKit: kit, recovery: nil, remember: true)
        var wrapping = try XCTUnwrap(data)
        defer { wrapping.resetBytes(in: 0..<wrapping.count) }
        let catalog = try await phone.library()
        var form = try await phone.compose(archive: catalog.personal, item: "", date: "2027-01-01", zone: "UTC", time: "08:30")
        form.title = "Example"
        form.note = "Line one\n\n다음 📆"
        try await phone.save(draft: form)
        let page = try await phone.agendaPage(browse: Browse.initial(), limit: 16)
        XCTAssertEqual(page.rows.first?.title, "Example")
        let item = try XCTUnwrap(page.rows.first)
        let edit = try await phone.compose(archive: catalog.personal, item: item.identity.item, date: "2027-01-01", zone: "UTC", time: "08:30")
        XCTAssertEqual(edit.note, form.note)
        var filter = ParentFilter(archive: catalog.personal, excluding: "", chosen: "", text: item.identity.item,
                                  completed: false, exactTask: true, after: nil)
        let found = try await phone.findParents(filter: filter)
        XCTAssertEqual(found.rows.first?.title, "Example")
        filter.excluding = item.identity.item
        let excluded = try await phone.findParents(filter: filter)
        XCTAssertTrue(excluded.rows.isEmpty)
        let closed = try await phone.patch(rows: [item.identity], change: .complete, value: "")
        let finished = try await phone.agenda(browse: Browse.initial())
        XCTAssertEqual(finished.empty?.title, "No open items")
        XCTAssertTrue(finished.timeline.contains { $0.finished != nil })
        _ = try await phone.patch(rows: closed, change: .reopen, value: "")
        let reopened = try await phone.agenda(browse: Browse.initial())
        XCTAssertNil(reopened.empty)
        let remaining = await phone.sessionRemainingMs()
        XCTAssertTrue((1...86_400_000).contains(remaining))
        try await phone.seal()
        let sealed = await phone.sessionRemainingMs()
        XCTAssertEqual(sealed, 0)
        do {
            try await phone.restore(key: wrapping, background: true)
            XCTFail("Lock must invalidate the device wrapper")
        } catch Fault.Locked {}
        do {
            _ = try await phone.library()
            XCTFail("Closed profiles must not serve private reads")
        } catch Fault.Locked {}
    }

    func testArchiveScopedIdentityAndUndoAvailability() {
        let one = ItemRef(archive: "personal", item: "shared-id", version: "a")
        let two = ItemRef(archive: "work", item: one.item, version: one.version)
        XCTAssertNotEqual(HistoryTarget(item: one).id, HistoryTarget(item: two).id)
        let feedback = Feedback(title: "Done", undo: {})
        XCTAssertFalse(feedback.shouldDismiss(assistive: true))
        XCTAssertTrue(feedback.shouldDismiss(assistive: false))
        XCTAssertTrue(Feedback(title: "Saved").shouldDismiss(assistive: true))
    }

    func testPortableBackupRejectsWrongKitAndRecoversHistory() async throws {
        let phone = try profile()
        let kit = try phone.newKit()
        let password = "backup source synthetic password"
        _ = try await phone.unlock(password: password, newKit: kit, recovery: nil, remember: false)
        let catalog = try await phone.library()
        let query = Browse.initial()
        var draft = try await phone.compose(archive: catalog.personal, item: "", date: query.date, zone: query.zone, time: "12:00")
        draft.title = "Private backup sentinel"
        try await phone.save(draft: draft)
        try await phone.seal()
        let copy = FileManager.default.temporaryDirectory.resolvingSymlinksInPath()
            .appending(path: UUID().uuidString).appendingPathExtension("sillok")
        try await phone.backupFile(destination: copy.path, password: password, recovery: kit)
        addTeardownBlock { try FileManager.default.removeItem(at: copy) }
        let replacement = try profile()
        let fresh = try replacement.newKit()
        do {
            try await replacement.verifyBackup(source: copy.path, recovery: fresh)
            XCTFail("An unrelated recovery kit opened the backup")
        } catch Fault.Invalid {}
        try await replacement.verifyBackup(source: copy.path, recovery: kit)
        let next = "recovered synthetic password"
        try await replacement.restoreBackup(source: copy.path, recovery: kit, password: next, newKit: fresh)
        _ = try await replacement.unlock(password: next, newKit: nil, recovery: nil, remember: false)
        let recovered = try await replacement.agenda(browse: query)
        XCTAssertEqual(recovered.rows.map(\.title), [draft.title])
        try await replacement.seal()
    }

    func testStaleDraftAfterOfflineEdit() async throws {
        let phone = try profile()
        _ = try await phone.unlock(password: "synthetic offline password", newKit: phone.newKit(), recovery: nil, remember: false)
        let catalog = try await phone.library()
        let query = Browse.initial()
        var draft = try await phone.compose(archive: catalog.work, item: "", date: query.date, zone: query.zone, time: "13:00")
        draft.title = "Read offline"
        try await phone.save(draft: draft)
        let page = try await phone.agenda(browse: query)
        let row = try XCTUnwrap(page.rows.first)
        XCTAssertEqual(row.identity.archive, catalog.work)
        var pending = try await phone.compose(archive: catalog.work, item: row.identity.item, date: query.date, zone: query.zone, time: "13:00")
        pending.title = "Read offline again"
        try await phone.keepDraft(draft: pending)
        let active = try await phone.patch(rows: [row.identity], change: .activate, value: "")
        XCTAssertEqual(active.count, 1)
        let resumed = try await phone.resumeDraft(archive: catalog.work, slot: pending.slot)
        do {
            try await phone.save(draft: resumed)
            XCTFail("A stale draft must require review")
        } catch Fault.Conflict {}
        let review = try await phone.compareEdit(draft: resumed)
        XCTAssertFalse(review.overlap)
        XCTAssertEqual(review.proposal.status, "Active")
        XCTAssertEqual(review.proposal.title, pending.title)
        try await phone.save(draft: review.proposal)
        let revisions = try await phone.history(target: row.identity, before: nil)
        XCTAssertGreaterThanOrEqual(revisions.count, 3)
        let first = try await phone.historyPage(target: row.identity, before: nil, limit: 2)
        XCTAssertEqual(first.rows, Array(revisions.prefix(2)))
        XCTAssertEqual(first.next, first.rows.last?.cursor)
        let older = try await phone.historyPage(target: row.identity, before: first.next, limit: 16)
        XCTAssertEqual(older.rows, Array(revisions.dropFirst(2)))
        XCTAssertNil(older.next)
        let drafts = try await phone.drafts()
        XCTAssertTrue(drafts.isEmpty)
        try await phone.seal()
    }

    func testMultipleCheckInsShareOneDayAndUndoRestoresTheSchedule() async throws {
        let phone = try profile()
        _ = try await phone.unlock(password: "synthetic check-in password", newKit: phone.newKit(), recovery: nil, remember: false)
        let catalog = try await phone.library()
        let future = Date().addingTimeInterval(172_800)
        var form = try await phone.compose(archive: catalog.personal, item: "", date: dayString(future), zone: "UTC", time: "08:00")
        form.title = "Stretch after tea"
        form.kind = "Chore"
        form.preset = "Daily"
        form.enabled = true
        form.fields["times"] = "08:00,18:00"
        try await phone.save(draft: form)
        var focus = Browse.initial()
        focus.date = dayString(future)
        focus.zone = "UTC"
        focus.archive = catalog.personal
        focus.only = form.identity.item
        func week() async throws -> ChoreRow {
            let report = try await phone.insights(browse: focus, days: 7)
            XCTAssertEqual(report.chores.count, 1)
            return try XCTUnwrap(report.chores.first)
        }
        var day = focus
        let nextDay = try XCTUnwrap(Calendar.current.date(byAdding: .day, value: 1, to: future))
        day.date = dayString(nextDay)
        let slots = try await phone.agenda(browse: day).timeline.compactMap(\.slot)
        XCTAssertEqual(slots.count, 2)
        let morning = try XCTUnwrap(slots.first)
        let evening = try XCTUnwrap(slots.last)
        let initial = try await week()
        XCTAssertEqual(initial.marks, Array(repeating: .planned, count: 7))
        let first = try await phone.record(token: morning.token, change: .done, amount: 1, undo: nil)
        let partial = try await week()
        XCTAssertEqual(partial.marks.dropFirst().first, .partial)
        XCTAssertEqual(partial.gaps, 0)
        XCTAssertEqual(partial.checked, 1)
        XCTAssertEqual(partial.returns, 0)
        let second = try await phone.record(token: evening.token, change: .done, amount: 1, undo: nil)
        let full = try await week()
        XCTAssertEqual(full.marks.dropFirst().first, .done)
        let closed = try await phone.agenda(browse: day)
        XCTAssertEqual(closed.empty?.title, "Checked in")
        _ = try await phone.record(token: evening.token, change: .undo, amount: 1, undo: second)
        _ = try await phone.record(token: morning.token, change: .undo, amount: 1, undo: first)
        let restored = try await week()
        XCTAssertEqual(initial, restored)
        let reopened = try await phone.agenda(browse: day)
        XCTAssertEqual(reopened.timeline.filter { $0.slot?.available == true }.count, 2)
        try await phone.seal()
    }

    func testRollingReminderHandlesAndLocalMute() async throws {
        let phone = try profile()
        _ = try await phone.unlock(password: "synthetic reminder password", newKit: phone.newKit(), recovery: nil, remember: false)
        let catalog = try await phone.library()
        let future = dayString(Date().addingTimeInterval(172_800))
        var form = try await phone.compose(archive: catalog.personal, item: "", date: future, zone: "UTC", time: "09:30")
        form.title = "Water the orchids"
        form.kind = "Chore"
        form.preset = "Daily"
        form.enabled = true
        form.privateText = true
        let preview = try await phone.preview(draft: form)
        XCTAssertFalse(preview.isEmpty)
        try await phone.save(draft: form)
        let queue = try await phone.horizon(limit: 4)
        XCTAssertEqual(queue.alerts.count, 4)
        XCTAssertTrue(queue.limited)
        XCTAssertTrue(queue.alerts.allSatisfy(\.sensitive))
        let handles = queue.alerts.map(\.handle)
        XCTAssertEqual(Set(handles).count, 4)
        let first = try XCTUnwrap(queue.alerts.first)
        let last = try XCTUnwrap(queue.alerts.last)
        XCTAssertEqual(last.fireMs - first.fireMs, 3 * 86_400_000)
        try await phone.acknowledge(accepted: handles, removed: [])
        let current = try await phone.horizon(limit: 4)
        XCTAssertEqual(current.alerts.map(\.handle), handles)
        try await phone.mute(target: form.identity, muted: true)
        let muted = try await phone.horizon(limit: 4)
        XCTAssertTrue(muted.alerts.isEmpty)
        XCTAssertEqual(Set(muted.cancel), Set(handles))
        try await phone.acknowledge(accepted: [], removed: muted.cancel)
        try await phone.mute(target: form.identity, muted: false)
        let replacement = try await phone.horizon(limit: 4)
        XCTAssertEqual(replacement.alerts.count, 4)
        XCTAssertTrue(Set(handles).isDisjoint(with: replacement.alerts.map(\.handle)))
        try await phone.seal()
    }
}
