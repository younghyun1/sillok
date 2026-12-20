import SwiftUI

/// The device list is visible only after a deliberate read from the account service.
struct AccountDevices: View {
    let model: Model
    @State private var inventory: DeviceList?
    @State private var revoke: RegisteredDevice?
    @State private var retire: BlockedArchive?

    var body: some View {
        Section("Account devices") {
            Text("Verify again before changing access. Keep another owner device and a backup.").font(.caption)
            Button("Refresh devices") { model.run { inventory = try await model.core.inventory() } }
            if let inventory {
                ForEach(inventory.devices, id: \.device) { row in
                    VStack(alignment: .leading) {
                        Text((row.current ? "This device" : "Registered") + " · " + instant(row.createdMs).formatted())
                        Text(row.device + "\n" + row.fingerprint).font(.caption.monospaced()).textSelection(.enabled)
                        if !row.current {
                            Button("Revoke device", role: .destructive) { revoke = row }.buttonStyle(.borderless)
                        }
                    }
                }
                ForEach(inventory.blocked, id: \.archive) { entry in
                    Text("\(entry.name) · Uploads paused · \(entry.devices.count) revoked")
                    if entry.owner {
                        Button("Review and rotate") { retire = entry }
                    } else { Text("An archive owner must rotate the key.") }
                }
            }
        }
        .alert("Permanently revoke device?", isPresented: Binding(get: { revoke != nil }, set: { if !$0 { revoke = nil } }),
               presenting: revoke) { row in
            Button("Cancel", role: .cancel) {}
            Button("Revoke", role: .destructive) {
                model.run {
                    inventory = nil
                    try await model.core.revoke(device: row.device)
                    inventory = try await model.core.inventory()
                }
            }
        } message: { row in
            Text(row.device + ". Uploads pause until each owner rotates their keys. Old copies stay readable.")
        }
        .alert("Rotate archive keys?", isPresented: Binding(get: { retire != nil }, set: { if !$0 { retire = nil } }),
               presenting: retire) { entry in
            Button("Cancel", role: .cancel) {}
            Button("Remove and rotate", role: .destructive) {
                model.run {
                    inventory = nil
                    try await model.core.retire(entry: entry)
                    inventory = try await model.core.inventory()
                }
            }
        } message: { entry in
            Text(entry.name + ". Verify these device IDs before removal. Old sealed edits may stay isolated.\n" + entry.devices.joined(separator: "\n"))
        }
    }
}
