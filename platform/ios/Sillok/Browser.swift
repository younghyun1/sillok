import AuthenticationServices
import SwiftUI

@MainActor
final class Browser: NSObject, ASWebAuthenticationPresentationContextProviding {
    private var session: ASWebAuthenticationSession?

    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            .first { $0.activationState == .foregroundActive }
        return scene?.keyWindow ?? ASPresentationAnchor()
    }

    func begin(model: Model, origin: String, strict: Bool, invite: String) async throws {
        cancel()
        let address = try await model.core.login(origin: origin, strict: strict, token: invite)
        guard let url = URL(string: address), url.scheme == "https" else { throw Fault.Trust }
        let request = ASWebAuthenticationSession(url: url, callbackURLScheme: "sillok") { [weak self] url, _ in
            Task { @MainActor in
                guard let self, model.open else { return }
                self.session = nil
                let returned = url?.host == "account" && url?.path == "/callback" ? url?.absoluteString : nil
                model.run { try await model.core.callback(url: returned) }
            }
        }
        request.presentationContextProvider = self
        session = request
        if !request.start() {
            session = nil
            try await model.core.callback(url: nil)
            throw Fault.Failed
        }
    }

    func cancel() {
        session?.cancel()
        session = nil
    }
}

extension Model {
    /// Providers receive an opaque device token and no content or due times.
    func register() async throws {
        guard wake, open, let token, account?.signedIn == true else { return }
        try await core.push(apple: true, token: token)
    }

    func optIn(_ enabled: Bool) {
        run { [self] in
            if enabled {
                UIApplication.shared.registerForRemoteNotifications()
            } else {
                try await core.push(apple: true, token: nil)
                UIApplication.shared.unregisterForRemoteNotifications()
                token = nil
            }
            wake = enabled
            UserDefaults.standard.set(enabled, forKey: "wake")
        }
    }

    /// APNs is a best-effort wake. Quit before the OS background deadline.
    func pull() async -> Bool {
        let changed = await withTaskGroup(of: Bool.self) { group in
            let client = self.core
            group.addTask {
                do { try await client.synchronize(background: true); return true }
                catch { return false }
            }
            group.addTask {
                do { try await Task.sleep(for: .seconds(20)) } catch { return false }
                return false
            }
            let first = await group.next() ?? false
            group.cancelAll()
            return first
        }
        if changed {
            do { try await install() } catch { return false }
        }
        return changed
    }
}
