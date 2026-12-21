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

/// Keep only bounded cursor keys in memory. Navigation never persists them in restoration state.
struct PagePath<Key> {
    private(set) var number = 1
    private(set) var prior: [Key?] = []
    private(set) var current: Key?

    mutating func go(_ direction: Int, next: Key?) {
        if direction == 1, let next {
            if prior.count == 1024 { prior.removeFirst() }
            prior.append(current)
            current = next
            number += 1
        } else if direction == -1, let value = prior.popLast() {
            current = value
            number -= 1
        } else if direction == 0 {
            self = PagePath()
        }
    }
}
