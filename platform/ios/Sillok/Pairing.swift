import SwiftUI
import VisionKit

struct VerificationCode: View {
    let value: String
    @State private var modules = Data()
    var body: some View {
        VStack(alignment: .leading) {
            if !modules.isEmpty {
                Canvas { context, size in
                    let side = Int(Double(modules.count).squareRoot())
                    let step = floor(min(size.width, size.height) / CGFloat(side + 8))
                    let origin = floor((min(size.width, size.height) - step * CGFloat(side)) / 2)
                    for (index, byte) in modules.enumerated() where byte != 0 {
                        let rect = CGRect(x: origin + CGFloat(index % side) * step,
                                          y: origin + CGFloat(index / side) * step, width: step, height: step)
                        context.fill(Path(rect), with: .color(.black))
                    }
                }
                .frame(width: 248, height: 248).background(.white)
                .accessibilityLabel("Verification QR code")
            }
            Text(value).font(.caption.monospaced()).textSelection(.enabled)
        }
        .task(id: value) {
            do { modules = try qrModules(code: value) } catch { modules = Data() }
        }
    }
}

struct ScanCode: View {
    @Binding var value: String
    @State private var active = false
    @State private var issue = false
    var body: some View {
        if DataScannerViewController.isSupported && DataScannerViewController.isAvailable {
            Button("Scan QR code", systemImage: "qrcode.viewfinder") { active = true }
                .sheet(isPresented: $active) {
                    Scanner { raw in
                        active = false
                        if let raw, raw.hasPrefix("sillok2/"), raw.count < 512 { value = raw }
                        else { issue = true }
                    }
                }
                .alert("Scanner unavailable. Paste a Sillok verification code.", isPresented: $issue) {
                    Button("Close", role: .cancel) {}
                }
        }
    }
}

private struct Scanner: UIViewControllerRepresentable {
    var complete: (String?) -> Void

    @MainActor
    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        var complete: (String?) -> Void
        private var consumed = false
        init(_ complete: @escaping (String?) -> Void) { self.complete = complete }

        func dataScanner(_ scanner: DataScannerViewController, didAdd new: [RecognizedItem],
                         allItems: [RecognizedItem]) {
            for case .barcode(let code) in new where !consumed {
                guard let value = code.payloadStringValue, value.hasPrefix("sillok2/") else { continue }
                consumed = true
                scanner.stopScanning()
                complete(value)
            }
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(complete) }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])],
                                                recognizesMultipleItems: false)
        scanner.delegate = context.coordinator
        Task { @MainActor in
            do { try scanner.startScanning() } catch { complete(nil) }
        }
        return scanner
    }

    func updateUIViewController(_ controller: DataScannerViewController, context: Context) {}
    static func dismantleUIViewController(_ controller: DataScannerViewController, coordinator: Coordinator) {
        controller.stopScanning()
    }
}

struct InvitePanel: View {
    let model: Model
    let offer: Offer
    @State private var proof = ""
    @State private var name = ""
    @State private var kind = BookKind.shared
    var body: some View {
        Section("Archive invitation") {
            Text("\(offer.role) · \(offer.history) · expires \(instant(offer.expiresMs).formatted())")
            Text(offer.issuer).font(.caption.monospaced())
            TextField("Local archive name", text: $name)
            Picker("Destination", selection: $kind) {
                Text("Shared").tag(BookKind.shared)
                Text("Personal").tag(BookKind.personal)
                Text("Work").tag(BookKind.work)
                Text("Private").tag(BookKind.private)
            }
            TextField("Grant code from owner", text: $proof).textInputAutocapitalization(.never).autocorrectionDisabled()
            ScanCode(value: $proof)
            Button("Verify and accept") {
                model.run {
                    try await model.core.accept(stream: offer.stream, proof: proof, name: name, kind: kind)
                    model.account = try await model.core.account()
                }
            }.disabled(proof.isEmpty || name.isEmpty)
        }
    }
}
