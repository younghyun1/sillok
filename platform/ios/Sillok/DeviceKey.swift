import Foundation
import Security
import LocalAuthentication

/// Only the independently generated device wrapping key enters the non-synchronizing Keychain.
actor DeviceKey {
    private var query: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "dev.cyh.sillok.vault.v1",
            kSecAttrAccount as String: "local",
            kSecAttrSynchronizable as String: false
        ]
    }

    func read() throws -> Data? {
        var request = query
        request[kSecReturnData as String] = true
        request[kSecMatchLimit as String] = kSecMatchLimitOne
        let context = LAContext()
        context.interactionNotAllowed = true
        request[kSecUseAuthenticationContext as String] = context
        var result: CFTypeRef?
        let status = SecItemCopyMatching(request as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let bytes = result as? Data, bytes.count == 32 else { throw Fault.Access }
        return bytes
    }

    func save(_ data: Data) throws {
        try erase()
        var item = query
        item[kSecValueData as String] = data
        item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        guard SecItemAdd(item as CFDictionary, nil) == errSecSuccess else { throw Fault.Access }
    }

    func erase() throws {
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw Fault.Access }
    }

    /// Child files inherit after-first-unlock protection. Synced archives use their own ciphertext.
    func prepare(_ url: URL) throws {
        var root = url
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true, attributes: [
            .protectionKey: FileProtectionType.completeUntilFirstUserAuthentication
        ])
        var settings = URLResourceValues()
        settings.isExcludedFromBackup = true
        try root.setResourceValues(settings)
    }
}
