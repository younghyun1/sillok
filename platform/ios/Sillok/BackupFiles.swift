import SwiftUI
import UniformTypeIdentifiers
import UIKit

/// The document picker receives an encrypted temporary file, never a vault handle.
private struct ExportFile: Identifiable {
    let id = UUID()
    let url: URL
}

private struct SaveDocument: UIViewControllerRepresentable {
    let url: URL
    let finish: (Bool) -> Void

    @MainActor final class Coordinator: NSObject, UIDocumentPickerDelegate {
        let finish: (Bool) -> Void
        init(finish: @escaping (Bool) -> Void) { self.finish = finish }

        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
            finish(!urls.isEmpty)
        }
        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { finish(false) }
    }
    func makeCoordinator() -> Coordinator { Coordinator(finish: finish) }
    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let picker = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
        picker.delegate = context.coordinator
        return picker
    }
    func updateUIViewController(_ picker: UIDocumentPickerViewController, context: Context) {}
}

struct BackupFiles: View {
    enum Mode: String { case save = "Back up vault", drill = "Verify backup", restore = "Restore a lost device" }
    let model: Model
    let mode: Mode
    @State private var code = ""
    @State private var password = ""
    @State private var repeated = ""
    @State private var retired = false
    @State private var kit = ""
    @State private var proof = ""
    @State private var running = false
    @State private var reading = false
    @State private var export: ExportFile?
    @State private var directory: URL?
    @State private var result: String?
    @Environment(\.dismiss) private var dismiss

    private var summary: String {
        switch mode {
        case .save: return "Save all archives and unsent changes in one encrypted file. Keep the offline recovery key separately."
        case .drill: return "Check this backup and its signed history in temporary storage. Your current profile stays untouched."
        case .restore: return "This will restore the original device identity. To add a second device, create an empty vault and pair it instead."
        }
    }

    private var valid: Bool {
        guard code.count == 52 else { return false }
        switch mode {
        case .save: return !password.isEmpty
        case .drill: return true
        case .restore: return retired && password.count >= 15 && password == repeated && proof.count == 8 && kit.hasSuffix(proof.uppercased())
        }
    }

    var body: some View {
        Form {
            Section {
                Text(summary).font(.footnote)
                SecureField("Offline recovery key", text: $code).textInputAutocapitalization(.characters)
                if mode != .drill { SecureField(mode == .save ? "Current password" : "New password, 15+ characters", text: $password) }
                if mode == .restore {
                    SecureField("Repeat new password", text: $repeated)
                    Toggle("The original installation will stay offline", isOn: $retired)
                    if kit.isEmpty {
                        Button("Generate replacement key") {
                            do { kit = try model.core.newKit() } catch { model.report(error) }
                        }
                    } else {
                        Text("Keep the new key offline. Your earlier key still opens this backup.").font(.footnote)
                        Text(kit).font(.body.monospaced()).textSelection(.enabled)
                        SecureField("Final eight characters", text: $proof).textInputAutocapitalization(.characters)
                    }
                }
            }.disabled(running || result != nil)
            if running {
                ProgressView("Verifying encrypted file…")
            } else if let result {
                Text(result)
                Button("Done") { dismiss() }
            } else {
                Button(mode == .save ? "Save encrypted file…" : "Choose a .sillok file…") {
                    if mode == .save { save() } else { reading = true }
                }.disabled(!valid)
            }
        }
        .navigationTitle(mode.rawValue).navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden(running)
        .fileImporter(isPresented: $reading, allowedContentTypes: [.data]) { selection in
            switch selection {
            case .success(let url): read(url)
            case .failure(let error): model.report(error)
            }
        }
        .sheet(item: $export, onDismiss: clean) { file in
            SaveDocument(url: file.url) { saved in
                export = nil
                if saved { result = "Encrypted backup saved. Verify it before retiring the original." }
            }
        }
    }

    private func clean() {
        guard let directory else { return }
        do { try FileManager.default.removeItem(at: directory) }
        catch { model.issue = "The encrypted export remains in temporary storage." }
        self.directory = nil
    }

    private func save() {
        running = true
        model.run {
            defer { running = false }
            let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
            directory = folder
            let file = folder.appending(path: "Sillok.sillok")
            do {
                try await model.core.backupFile(destination: file.path, password: password, recovery: code.uppercased())
                export = ExportFile(url: file)
            } catch {
                clean()
                throw error
            }
        }
    }

    private func read(_ url: URL) {
        running = true
        model.run {
            let scoped = url.startAccessingSecurityScopedResource()
            defer {
                if scoped { url.stopAccessingSecurityScopedResource() }
                running = false
            }
            if mode == .drill {
                try await model.core.verifyBackup(source: url.path, recovery: code.uppercased())
                result = "Backup verified. No profile was replaced."
            } else {
                try await model.core.restoreBackup(source: url.path, recovery: code.uppercased(), password: password, newKit: kit)
                model.enrolled = true
                result = "Restored. Unlock with your new password and sign in again to sync."
            }
        }
    }
}
