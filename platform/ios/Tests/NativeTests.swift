import XCTest
@testable import Sillok

final class NativeTests: XCTestCase {
    func testCivilDatesAndOneShotAlarmIdentifiers() {
        for raw in ["2026-03-08", "2026-11-01", "2028-02-29"] {
            XCTAssertEqual(dayString(readDay(raw)), raw)
        }
        XCTAssertEqual(timeString(readTime("08:03")), "08:03")
        XCTAssertEqual(instant(1_000).timeIntervalSince1970, 1)
    }

    func testOfflineColdAccessAndLock() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let phone = Mobile(directory: root.path)
        let kit = try phone.newKit()
        let data = try await phone.unlock(password: "synthetic unlock password", newKit: kit, recovery: nil, remember: true)
        let wrapping = try XCTUnwrap(data)
        let catalog = try await phone.library()
        var form = try await phone.compose(archive: catalog.personal, item: "", date: "2027-01-01", zone: "UTC", time: "08:30")
        form.title = "Example"
        try await phone.save(draft: form)
        let page = try await phone.agenda(browse: Browse.initial())
        XCTAssertEqual(page.rows.first?.title, "Example")
        try await phone.seal()
        do {
            try await phone.restore(key: wrapping, background: true)
            XCTFail("Lock must invalidate the device wrapper")
        } catch Fault.Access {}
        try FileManager.default.removeItem(at: root)
    }
}
