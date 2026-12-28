import SwiftUI
import UserNotifications

struct AlertAccess: View {
    let model: Model
    var strong = true
    var body: some View {
        if !model.coverage.allowed {
            Text("Reminders show task titles unless you hide details. Choose When Unlocked for notification previews in iOS Settings.").font(.footnote)
            Button("Allow notifications") {
                model.run {
                    let allowed = try await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])
                    if !allowed { model.issue = "Allow notifications in system settings." }
                    try await model.install()
                }
            }
        }
        if strong && !model.coverage.alarms {
            if #available(iOS 26.0, *) {
                Button("Allow stronger alarms") {
                    model.run {
                        if try await StrongAlerts.request() == false { model.issue = "Allow alarms in system settings." }
                        try await model.install()
                    }
                }
            } else {
                Text("Strong alerts require iOS 26. This device uses ordinary notifications.").font(.footnote)
            }
        }
        if let url = URL(string: UIApplication.openSettingsURLString) { Link("Open system settings", destination: url) }
    }
}

struct SettingsView: View {
    @Bindable var model: Model
    let library: LibraryState
    @State private var layers: [String] = []
    @State private var diagnostics: [String] = []
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section("Reminders") {
                    if !model.trusted { Text("Unlock with background access for actions after a restart.") }
                    if let last = model.coverage.through { Text("Scheduled through \(last.formatted())") }
                    if model.coverage.limited { Text("Open Sillok to refill the next 48 reminders.") }
                    if model.coverage.failures > 0 { Text("Some requested alerts are unavailable. Check permissions and system limits.") }
                    AlertAccess(model: model)
                    Button("Refresh schedule") { model.refreshAlarms() }
                }
                if let account = model.account {
                    AccountPanel(model: model, account: account)
                    if account.signedIn {
                        Section("This device") {
                            Text("Compare this code with the device approving your access.").font(.footnote)
                            VerificationCode(value: account.code)
                        }
                        AccountDevices(model: model)
                        ForEach(account.offers, id: \.stream) { offer in
                            InvitePanel(model: model, offer: offer)
                        }
                        Sharing(model: model, account: account, library: library)
                    }
                }
                Section("Encrypted backups") {
                    Text("Lock Vault to save or verify an encrypted backup with your offline recovery key.").font(.footnote)
                }
                Section("Encryption and sync policy") {
                    ForEach(layers, id: \.self) { Text($0).font(.footnote) }
                }
                Section("On-device diagnostics") {
                    Button(diagnostics.isEmpty ? "Show events" : "Refresh") {
                        model.run { diagnostics = try await model.core.diagnostics(clear: false) }
                    }
                    if !diagnostics.isEmpty {
                        Button("Clear history") {
                            model.run { diagnostics = try await model.core.diagnostics(clear: true) }
                        }
                    }
                    ForEach(diagnostics.indices, id: \.self) { index in
                        Text(diagnostics[index]).font(.footnote)
                    }
                }
                Text("Sillok 2.0.0 · Mobile preview").font(.caption)
            }
            .task(id: model.account?.strict) {
                do { layers = try await model.core.security() }
                catch { if !Task.isCancelled { layers = ["Unable to read the vault policy."] } }
            }
            .navigationTitle("Settings")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Back") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) { Button("Lock Vault") { model.lock() } }
            }
            .sillokErrors(model)
        }
    }
}

private struct AccountPanel: View {
    let model: Model
    let account: AccountState
    @State private var origin = "https://"
    @State private var token = ""
    @State private var strict = true
    @State private var logout = false

    var body: some View {
        Section("Sync") {
            if let issue = account.issue { Text(issue.replacingOccurrences(of: "_", with: " ")).font(.caption) }
            if !account.signedIn {
                TextField("Service URL", text: $origin).textInputAutocapitalization(.never).keyboardType(.URL).autocorrectionDisabled()
                SecureField("Invitation or enrollment code", text: $token)
                Toggle("Require hybrid TLS 1.3", isOn: $strict)
                if !strict { Text("Compatibility mode can negotiate classical TLS 1.3.").font(.footnote) }
                Text("Use a passkey or your account password and an authenticator code. Your vault password stays on this device.")
                    .font(.footnote)
                Button("Sign in with browser") {
                    model.run {
                        try await model.browser.begin(model: model, origin: origin, strict: strict, invite: token)
                        token = ""
                    }
                }
            } else {
                LabeledContent(account.online ? "Connected" : "Offline", value: account.origin ?? "")
                Text(account.strict ? "Hybrid TLS required" : "Compatibility mode").font(.caption)
                if account.online {
                    Text(account.activeQuic ? "Live on QUIC" : (account.quic ? "QUIC unavailable. Live on HTTP/2." : "Live on HTTP/2")).font(.caption)
                }
                Button("Verify again in browser") {
                    model.run {
                        try await model.browser.begin(model: model, origin: account.origin ?? "", strict: account.strict, invite: "")
                    }
                }
                if let pinned = account.origin, let url = URL(string: pinned + "/signin/"), url.scheme == "https" {
                    Link("Manage sign-in and recovery", destination: url)
                }
                Toggle("Try WebTransport over QUIC", isOn: Binding(get: { account.quic }, set: { value in
                    model.run {
                        try await model.core.transport(quic: value)
                        model.account = try await model.core.account()
                    }
                }))
                Text("HTTP/2 events are the default. Either stream uses the same encrypted cursor.").font(.footnote)
                Toggle("Apple wake hints", isOn: Binding(get: { model.wake }, set: { model.optIn($0) }))
                Text("Apple receives an installation token and wake times. Delivery is best effort.").font(.footnote)
                Button("Sync now") { model.run { try await model.core.synchronize(background: false) } }
                Button("Sign out", role: .destructive) { logout = true }
            }
        }
        .onAppear {
            if let existing = account.origin { origin = existing; strict = account.strict }
        }
        .confirmationDialog("Sign out and keep local encrypted data?", isPresented: $logout, titleVisibility: .visible) {
            Button("Sign out", role: .destructive) {
                model.run {
                    try await model.core.logout()
                    model.account = try await model.core.account()
                }
            }
        }
    }
}
