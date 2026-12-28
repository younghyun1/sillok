import SwiftUI
import Observation

@MainActor
@Observable
final class Model {
    static let shared = Model()
    let path = URL.applicationSupportDirectory.resolvingSymlinksInPath().appending(path: "Sillok", directoryHint: .isDirectory)
    let core: Mobile
    let delivery = Delivery()
    let key = DeviceKey()
    let browser = Browser()
    @ObservationIgnored var expiry: Task<Void, Never>?
    @ObservationIgnored var observation: Task<Void, Never>?
    @ObservationIgnored var loading: Task<Void, Never>?
    @ObservationIgnored var reminders: Task<Void, Never>?
    @ObservationIgnored var restoring: Task<Bool, Error>?
    @ObservationIgnored var token: String?
    var wake = UserDefaults.standard.bool(forKey: "wake")
    var enrolled: Bool?
    var open = false
    var busy = false
    var trusted = false
    var foreground = false
    var library: LibraryState?
    var account: AccountState?
    var page: Agenda?
    var stats: Stats?
    var reportReturn: Browse?
    var reportArchive: String?
    var coverage = Coverage()
    var pages = PagePath<String>()
    var pageSize: UInt16 = 48
    var query = Browse.initial()
    var dayCount = 35
    var editor: Composer?
    var history: ItemRef?
    var selected: [ItemRef] = []
    var showSettings = false
    var showTimeline = false
    var showAdd = false
    var favorite = ""
    var issue: String?
    var feedback: Feedback?
    var yesterday = dayString(Date())
    private(set) var lifetime: UInt64 = 0

    private init() { core = Mobile(directory: path.path) }

    func report(_ error: Error) {
        if error is CancellationError { return }
        switch error {
        case Fault.Invalid(let detail): issue = detail
        case Fault.Access: issue = "Could not open the vault. Check your password or recovery key."
        case Fault.Conflict: issue = "This item changed. Compare changes in the editor before saving."
        case Fault.Offline: issue = "Offline. Changes stay on this device until sync resumes."
        case Fault.SignIn: issue = "Sign in to sync."
        case Fault.Denied: issue = "You do not have permission for this change."
        case Fault.Trust: issue = "Check the server certificate or verification code."
        case Fault.Locked:
            if open { lock() } else { issue = "Unlock the vault first." }
        default: issue = "Operation failed. Please try again."
        }
    }

    @discardableResult
    func run(_ operation: @escaping @MainActor () async throws -> Void) -> Task<Void, Never> {
        let session = lifetime
        return Task {
            do { try await operation() }
            catch { if lifetime == session && !Task.isCancelled { report(error) } }
        }
    }

    func enter() {
        foreground = true
        guard !busy else { return }
        run { [self] in
            try await key.prepare(path)
            enrolled = try await core.enrolled()
            if try await restore() { try await start() }
        }
    }

    func leave() {
        foreground = false
        observation?.cancel()
        loading?.cancel()
        if open { run { [self] in try await core.standby(paused: true) } }
    }

    /// Multiple OS callbacks can share a single in-flight cold unlock.
    func restore() async throws -> Bool {
        if open {
            let session = lifetime
            let remaining = await core.sessionRemainingMs()
            guard session == lifetime else { return false }
            if remaining > 0 { return true }
            lock()
            return false
        }
        guard !busy else { return false }
        if let restoring { return try await restoring.value }
        let session = lifetime
        let task = Task { () throws -> Bool in
            guard var bytes = try await key.read() else { return false }
            defer { bytes.resetBytes(in: 0..<bytes.count) }
            try Task.checkCancellation()
            do { try await core.restore(key: bytes, background: !foreground) }
            catch Fault.Locked {
                guard session == lifetime else { return false }
                try await key.erase()
                try await delivery.clear()
                return false
            }
            guard session == lifetime else { return false }
            open = true
            trusted = true
            return true
        }
        restoring = task
        defer { restoring = nil }
        return try await task.value
    }

    func unlock(password: String, fresh: String?, old: String?, remember: Bool) {
        guard !busy else { return }
        busy = true
        run { [self] in
            defer { busy = false }
            let material = try await core.unlock(password: password, newKit: fresh, recovery: old, remember: remember)
            open = true
            enrolled = true
            trusted = false
            if var bytes = material {
                defer { bytes.resetBytes(in: 0..<bytes.count) }
                do { try await key.save(bytes); trusted = true }
                catch { issue = "Keychain is unavailable. Unlock with your password after restart." }
            } else {
                do { try await key.erase() }
                catch { issue = "Could not clear the old device key. Lock Vault and try again." }
            }
            try await start()
        }
    }

    /// Invalidate pending reads and presentation state before any view sees a changed role.
    private func restricted(_ current: LibraryState) -> Bool {
        guard let prior = library else { return false }
        if prior.account == current.account && prior.device == current.device &&
            prior.archives.allSatisfy({ book in current.archives.contains { $0.archive == book.archive && $0.role == book.role } }) {
            return false
        }
        resetViews()
        issue = "Archive access changed. Showing authorized lists."
        run { [self] in try await start() }
        return true
    }

    private func start() async throws {
        expiry?.cancel()
        expiry = Task { [weak self] in
            guard let self else { return }
            let remaining = await core.sessionRemainingMs()
            do { try await Task.sleep(for: .milliseconds(remaining)) } catch { return }
            if !Task.isCancelled && open { lock() }
        }
        let first = library == nil
        let session = lifetime
        let initial = try await core.library()
        guard session == lifetime else { return }
        if restricted(initial) { return }
        library = initial
        if first {
            favorite = try await core.favorite(value: nil)
            if let pin = initial.views.first(where: { $0.key == favorite }) {
                query.view = pin.key
                query.viewArchive = pin.archive
            }
        }
        refreshDay()
        load()
        refreshAlarms()
        try await core.standby(paused: !foreground)
        let current = try await core.account()
        guard session == lifetime else { return }
        account = current
        observation?.cancel()
        observation = run { [self] in
            var seen = initial.generation
            while foreground && !Task.isCancelled && session == lifetime {
                _ = try await core.changed(generation: seen)
                let catalog = try await core.library()
                guard session == lifetime && !Task.isCancelled && !restricted(catalog) else { return }
                let connection = try await core.account()
                try Task.checkCancellation()
                guard session == lifetime else { return }
                seen = catalog.generation
                library = catalog
                account = connection
                if !query.archive.isEmpty && !catalog.archives.contains(where: { $0.archive == query.archive }) {
                    editor = nil
                    pages = PagePath()
                    query = Browse.initial()
                }
                load()
                refreshAlarms()
            }
        }
        try await register()
    }

    func refreshAlarms() {
        reminders?.cancel()
        reminders = run { [self] in try await install() }
    }

    func install() async throws {
        guard open else { return }
        let current = try await delivery.reconcile(core)
        if open { coverage = current }
    }

    private func resetViews() {
        lifetime &+= 1
        expiry?.cancel()
        observation?.cancel()
        loading?.cancel()
        reminders?.cancel()
        restoring?.cancel()
        browser.cancel()
        editor = nil
        library = nil
        account = nil
        page = nil
        stats = nil
        reportReturn = nil
        reportArchive = nil
        pages = PagePath()
        query = Browse.initial()
        history = nil
        selected.removeAll()
        showTimeline = false
        showAdd = false
        showSettings = false
        favorite = ""
        feedback = nil
        issue = nil
    }

    func lock() {
        resetViews()
        open = false
        trusted = false
        busy = true
        run { [self] in
            defer { busy = false }
            _ = await restoring?.result
            do { try await key.erase() } catch { report(error) }
            do { try await core.seal() } catch { report(error) }
            do { try await delivery.clear() }
            catch { issue = "Locked. Check system alarms for remaining reminders." }
        }
    }
}
