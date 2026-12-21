import SwiftUI

extension Color {
    static let sillokBlue = Color(uiColor: UIColor { trait in
        trait.userInterfaceStyle == .dark
            ? UIColor(red: 0.46, green: 0.8, blue: 1, alpha: 1)
            : UIColor(red: 0.0, green: 0.36, blue: 0.55, alpha: 1)
    })
    static let sillokGreen = Color(uiColor: UIColor { trait in
        trait.userInterfaceStyle == .dark
            ? UIColor(red: 0.40, green: 0.82, blue: 0.68, alpha: 1)
            : UIColor(red: 0.0, green: 0.43, blue: 0.34, alpha: 1)
    })
}

struct Root: View {
    @Bindable var model: Model
    @Environment(\.accessibilityReduceMotion) private var reduce
    @State private var tab = 0
    private let labels = ["Today", "Lists", "History", "Insights"]
    private let symbols = ["checkmark.circle", "tray.full", "clock.arrow.circlepath", "chart.bar"]
    private let panes: [PaneKind] = [.today, .all, .journal, .insights]

    var body: some View {
        Group {
            if let library = model.library {
                TabView(selection: $tab) {
                    ForEach(0..<labels.count, id: \.self) { index in
                        NavigationStack {
                            if tab == index {
                                PageView(model: model, library: library, tab: index)
                                    .navigationTitle(labels[index])
                                    .navigationBarTitleDisplayMode(.inline)
                                    .toolbar {
                                        ToolbarItem(placement: .topBarLeading) {
                                            Button("Settings", systemImage: "gearshape") { model.showSettings = true }
                                        }
                                        if index < 2 {
                                            ToolbarItem(placement: .topBarTrailing) {
                                                Button("Add", systemImage: "plus.circle.fill") { model.showAdd = true }
                                            }
                                        }
                                    }
                            }
                        }
                        .tabItem { Label(labels[index], systemImage: symbols[index]) }.tag(index)
                    }
                }
                .id(model.lifetime)
                .onChange(of: tab) { _, index in
                    if model.query.section == panes[index] { return }
                    let day = model.query.section == .today ? model.query.date : dayString(Date())
                    let archive = model.reportArchive ?? model.query.archive
                    model.reportReturn = nil
                    model.update {
                        $0.section = panes[index]
                        $0.only = ""
                        $0.archive = archive
                        $0.date = day
                        $0.parent = ""
                        $0.search = ""
                    }
                }
                .onChange(of: model.query.section) { _, scope in
                    if scope == .today { tab = 0 }
                    if scope == .insights { tab = 3 }
                }
                .sheet(isPresented: $model.showAdd) { NewItem(model: model, library: library) }
                .sheet(isPresented: $model.showSettings) { SettingsView(model: model, library: library) }
                .sheet(isPresented: $model.showTimeline) {
                    NavigationStack {
                        VStack { DayBar(model: model); Timeline(model: model) }
                            .navigationTitle("Timeline").navigationBarTitleDisplayMode(.inline)
                    }
                    .presentationDetents([.medium, .large])
                }
                .sheet(item: Binding(get: { model.editor.map(EditTarget.init) }, set: { if $0 == nil { model.editor = nil } })) { item in
                    EditorView(model: model, library: library, draft: item.form)
                }
                .sheet(item: Binding(get: { model.history.map(HistoryTarget.init) }, set: { if $0 == nil { model.history = nil } })) { target in
                    Revisions(model: model, target: target.item)
                }
                .safeAreaInset(edge: .bottom) {
                    if let feedback = model.feedback {
                        FeedbackBar(model: model, feedback: feedback).id(feedback.id)
                    }
                }
                .animation(reduce ? nil : .easeOut(duration: 0.14), value: model.feedback?.id)
            } else {
                Gate(model: model).onAppear { tab = 0 }
            }
        }
        .sillokErrors(model)
    }
}

private struct FeedbackBar: View {
    @Bindable var model: Model
    let feedback: Feedback
    @Environment(\.accessibilityEnabled) private var assistive

    var body: some View {
        HStack {
            Text(feedback.title)
            Spacer()
            if let undo = feedback.undo {
                Button {
                    guard model.feedback?.id == feedback.id else { return }
                    model.feedback = nil
                    undo()
                } label: {
                    Text("Undo").frame(minWidth: 44, minHeight: 44)
                }
                Button { dismiss() } label: {
                    Image(systemName: "xmark").frame(width: 44, height: 44)
                }
                .accessibilityLabel("Dismiss")
            }
        }
        .padding(.horizontal).frame(minHeight: 48).background(.thinMaterial)
        .task(id: assistive) {
            guard feedback.shouldDismiss(assistive: assistive) else { return }
            do { try await Task.sleep(for: .seconds(8)) } catch { return }
            dismiss()
        }
    }

    private func dismiss() {
        if model.feedback?.id == feedback.id { model.feedback = nil }
    }
}

extension View {
    func sillokErrors(_ model: Model) -> some View {
        alert("Sillok", isPresented: Binding(get: { model.issue != nil }, set: { if !$0 { model.issue = nil } })) {
            Button("Close", role: .cancel) { model.issue = nil }
        } message: { Text(model.issue ?? "") }
    }
}

struct Gate: View {
    @Bindable var model: Model
    @State private var recovering = false
    @State private var password = ""
    @State private var repeated = ""
    @State private var prior = ""
    @State private var kit = ""
    @State private var proof = ""
    @State private var remember = true
    private var fresh: Bool { recovering || model.enrolled == false }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Image("Book").resizable().scaledToFit().frame(width: 84, height: 84).accessibilityHidden(true)
                    Text("Sillok").font(.largeTitle.bold())
                    if model.enrolled == nil || model.busy {
                        ProgressView("Opening local vault…")
                    } else {
                        Text(recovering ? "Recover this vault" : fresh ? "Create a local vault" : "Unlock your vault").font(.headline)
                        if recovering { Text("Recovery replaces the database key and signs this device out locally. Sign in again to end its old server sessions. Keep the old key for earlier backups.").font(.footnote) }
                        if recovering { SecureField("Current recovery key", text: $prior) }
                        SecureField(fresh ? "New password, 15+ characters" : "Password", text: $password)
                        if fresh {
                            SecureField("Repeat password", text: $repeated)
                            if kit.isEmpty {
                                Button("Generate recovery key") {
                                    do { kit = try model.core.newKit() } catch { model.report(error) }
                                }
                            } else {
                                Text("Keep this key offline and separate from your device. It opens the local vault without a password.").font(.footnote)
                                Text(kit).font(.body.monospaced()).textSelection(.enabled)
                                SecureField("Final eight characters of the new key", text: $proof).textInputAutocapitalization(.characters)
                            }
                        }
                        Toggle("Allow background reminders", isOn: $remember)
                        Text("After the first unlock, Keychain can reopen the vault for background actions. Lock Vault removes this access. Use test data pending independent review.")
                            .font(.footnote).foregroundStyle(.secondary)
                        Button(recovering ? "Replace password and key" : fresh ? "Create vault" : "Unlock") {
                            model.unlock(password: password, fresh: fresh ? kit : nil, old: recovering ? prior : nil, remember: remember)
                            password = ""
                            repeated = ""
                            prior = ""
                        }
                        .buttonStyle(.borderedProminent).controlSize(.large)
                        .disabled(password.isEmpty || (fresh && (password.count < 15 || password != repeated || proof.count != 8 || !kit.hasSuffix(proof.uppercased()))) ||
                                  (recovering && prior.count < 52))
                        if model.enrolled == true {
                            Button(recovering ? "Back to password" : "Use recovery key") {
                                recovering.toggle()
                                prior = ""
                                proof = ""
                                kit = ""
                            }
                        }
                    }
                }
                if let enrolled = model.enrolled, !recovering, !model.busy {
                    Section("Encrypted backups") {
                        if enrolled {
                            NavigationLink("Back up vault") { BackupFiles(model: model, mode: .save) }
                        } else {
                            NavigationLink("Restore a lost device") { BackupFiles(model: model, mode: .restore) }
                        }
                        NavigationLink("Verify backup") { BackupFiles(model: model, mode: .drill) }
                    }
                }
            }
        }
    }
}
