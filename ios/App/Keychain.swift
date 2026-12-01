import Foundation
import Security

/// Small strings in the app's own keychain: the phone's identity, the OpenRouter key.
enum Keychain {
    /// The keychain could not answer (locked before the first unlock after a restart, …).
    /// That is not "there is none": nothing may be replaced over it.
    struct Unavailable: Error {
        let status: OSStatus
    }

    /// The value, or nil when there is none.
    static func read(_ account: String) throws -> String? {
        var query = base(account)
        query[kSecReturnData as String] = true
        var out: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &out)
        switch status {
        case errSecSuccess: return (out as? Data).flatMap { String(data: $0, encoding: .utf8) }
        case errSecItemNotFound: return nil
        default: throw Unavailable(status: status)
        }
    }

    /// Stores `value` ("" removes it); false if the keychain refused.
    @discardableResult
    static func write(_ value: String, for account: String) -> Bool {
        let query = base(account)
        guard !value.isEmpty else {
            let status = SecItemDelete(query as CFDictionary)
            return status == errSecSuccess || status == errSecItemNotFound
        }
        let data = Data(value.utf8)
        // Update in place: deleting first would lose the old value if the add then failed.
        let updated = SecItemUpdate(query as CFDictionary, [kSecValueData as String: data] as CFDictionary)
        guard updated == errSecItemNotFound else { return updated == errSecSuccess }
        var add = query
        add[kSecValueData as String] = data
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(add as CFDictionary, nil) == errSecSuccess
    }

    private static func base(_ account: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "app.mau",
         kSecAttrAccount as String: account]
    }
}
