import Foundation

/// Identical item IDs can appear in separate archives. Include the archive and revision in sheet identity.
struct EditTarget: Identifiable {
    let form: Composer
    var id: ItemRef { form.identity }
}

struct HistoryTarget: Identifiable {
    let item: ItemRef
    var id: ItemRef { item }
}

struct Feedback: Identifiable {
    let id = UUID()
    let title: String
    var undo: (() -> Void)?

    func shouldDismiss(assistive: Bool) -> Bool { !assistive || undo == nil }
}
