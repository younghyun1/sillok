import SwiftUI

private struct Decision {
    let title: String
    let detail: String
    let perform: @MainActor () async throws -> Void
}

struct Sharing: View {
    let model: Model
    let account: AccountState
    let library: LibraryState
    @State private var selected = ""
    @State private var subject = ""
    @State private var enrollment = ""
    @State private var confirm = false

    var body: some View {
        Section("Archive access") {
            Picker("Archive", selection: $selected) {
                ForEach(library.archives, id: \.archive) { book in Text(book.name).tag(book.archive) }
            }
            .onAppear { selected = model.query.archive.isEmpty ? library.personal : model.query.archive }
            if let book = library.archives.first(where: { $0.archive == selected }) {
                Access(model: model, book: book, library: library,
                       destination: account.destinations.first(where: { $0.archive == selected })).id(selected)
            }
        }
        Section("Account invitation") {
            TextField("Provider subject, if known", text: $subject).textInputAutocapitalization(.never)
            Button("Create enrollment code") { confirm = true }
            if !enrollment.isEmpty {
                Text(enrollment).font(.caption.monospaced()).textSelection(.enabled)
                Button("Hide code") { enrollment = "" }
            }
        }
        .confirmationDialog("Create a single-use enrollment code?", isPresented: $confirm, titleVisibility: .visible) {
            Button("Create code") { model.run { enrollment = try await model.core.inviteAccount(subject: subject) } }
        } message: {
            Text("Anyone with an unbound code may enroll one device. This does not share an archive.")
        }
    }
}

private struct Access: View {
    let model: Model
    let book: Book
    let library: LibraryState
    let destination: Destination?
    @State private var peers: [Participant] = []
    @State private var code = ""
    @State private var verified = ""
    @State private var approval = ""
    @State private var permission = Permission.participant
    @State private var history = GrantHistory.current
    @State private var decision: Decision?
    private var shared: Bool { book.kind == "shared" }
    private var published: Bool { destination?.published == true }
    private var id: String { book.archive }

    private var detail: String {
        switch shared ? history : .full {
        case .full: return "All past events, task bodies, corrections, completed and deleted items."
        case .current: return "Visible items, categories, schedules and current context, then future changes."
        case .new: return "A new, empty archive for future items. No existing items or context."
        }
    }

    var body: some View {
        Group {
            if let value = destination {
                Text("\(value.queued) queued · \(value.applied) of \(value.devices) devices applied").font(.caption)
                if value.isolated > 0 { Text("\(value.isolated) edits isolated after access changed") }
                if let issue = value.issue { Text(issue).font(.caption) }
            }
            if !published && book.role == "owner" {
                Button("Publish encrypted archive") {
                    decision = Decision(title: "Publish \(book.name)?", detail: "Upload encrypted history. The service sees identifiers, sizes and timing.") {
                        try await model.core.publish(archive: id)
                    }
                }
            }
            if published {
                members
                if book.role == "owner" { controls }
            }
        }
        .task(id: library.generation) {
            if published {
                do { peers = try await model.core.members(archive: id) }
                catch { model.report(error) }
            }
        }
        .confirmationDialog(decision?.title ?? "", isPresented: Binding(get: { decision != nil },
                            set: { if !$0 { decision = nil } }), titleVisibility: .visible, presenting: decision) { change in
            Button("Confirm") {
                model.run {
                    try await change.perform()
                    model.account = try await model.core.account()
                }
            }
        } message: { change in Text(change.detail) }
    }

    @ViewBuilder private var members: some View {
        ForEach(peers, id: \.device) { peer in
            DisclosureGroup(peer.role + " · " + String(peer.device.prefix(10))) {
                Text(peer.account).font(.caption.monospaced()).textSelection(.enabled)
                Text(peer.fingerprint).font(.caption.monospaced()).textSelection(.enabled)
                if peer.device != library.device {
                    if book.role == "owner" {
                        if peer.account != library.account && shared {
                            access(peer)
                        }
                        Button("Remove device", role: .destructive) {
                            decision = Decision(title: "Remove device?", detail: "Rotate future access. The device keeps past copies.") {
                                try await model.core.remove(archive: id, account: peer.account, device: peer.device)
                            }
                        }
                    }
                    if peer.account == library.account {
                        Button("Revoke device", role: .destructive) {
                            decision = Decision(title: "Permanently revoke device?", detail: "Uploads pause until each archive owner rotates their keys. Old copies stay readable.") {
                                try await model.core.revoke(device: peer.device)
                            }
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder private func access(_ peer: Participant) -> some View {
        let full = peers.filter { $0.account == peer.account }.allSatisfy(\.full)
        Menu("Account role on all devices") {
            if peer.role != "Viewer" { accessAction("Viewer", .viewer, peer) }
            if peer.role != "Participant" { accessAction("Participant", .participant, peer) }
            if peer.role != "Editor" { accessAction("Editor", .editor, peer) }
            if full && peer.role != "Owner" { accessAction("Owner", .owner, peer) }
            if full { accessAction("Transfer ownership", .owner, peer, transfer: true) }
        }
        if !full { Text("Ownership requires full history on every device.").font(.caption) }
    }

    private func accessAction(_ label: String, _ next: Permission, _ peer: Participant, transfer: Bool = false) -> some View {
        Button(label) {
            let detail = transfer ? "Your account becomes an editor." : "History access stays unchanged."
            let epoch = book.epoch
            decision = Decision(title: "\(label) · \(book.name)?",
                                detail: "Rotate keys and change access for \(peer.account) on all devices. \(detail)") {
                try await model.core.changeAccess(archive: id, epoch: epoch, account: peer.account, permission: next, transfer: transfer)
            }
        }
    }

    @ViewBuilder private var controls: some View {
        Button("Rotate keys") {
            decision = Decision(title: "Rotate keys?", detail: "Issue a new archive key to current members.") {
                try await model.core.rotate(archive: id)
            }
        }
        Text(shared ? "Invite device" : "Add my device").font(.headline)
        TextField("Recipient device code", text: $code).textInputAutocapitalization(.never).autocorrectionDisabled()
            .onChange(of: code) { _, _ in verified = "" }
        ScanCode(value: $code)
        Button("Verify device") {
            let input = code
            model.run {
                let pin = try await model.core.verify(code: input)
                if code == input { verified = pin }
            }
        }.disabled(code.isEmpty)
        if !verified.isEmpty {
            Text(verified).font(.caption.monospaced())
            if shared {
                Picker("Role", selection: $permission) {
                    Text("Viewer").tag(Permission.viewer)
                    Text("Participant").tag(Permission.participant)
                    Text("Editor").tag(Permission.editor)
                }
                Picker("History", selection: $history) {
                    Text("Current items").tag(GrantHistory.current)
                    Text("Full history").tag(GrantHistory.full)
                    Text("New items only").tag(GrantHistory.new)
                }
            }
            Text(detail).font(.footnote)
            Button("Review grant") {
                let recipient = code
                let role = shared ? permission : .owner
                let past = shared ? history : .full
                decision = Decision(title: "Grant access to \(book.name)?",
                    detail: "\(verified) · \(role) · \(peers.count) current devices. \(detail) Past shares cannot be recalled.") {
                    approval = try await model.core.grant(archive: id, code: recipient, permission: role, history: past)
                    code = ""
                }
            }
        }
        if !approval.isEmpty {
            Text("Give this approval to the verified recipient through a separate channel.").font(.footnote)
            VerificationCode(value: approval)
            Button("Hide code") { approval = "" }
        }
    }
}
