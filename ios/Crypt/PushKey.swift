import CryptoKit
import Foundation
import Security

/// The key the Mac seals what it pushes with (host/src/seal.rs), so the push relay and Apple
/// carry only ciphertext. The app makes it and gives it to the Mac; the notification
/// extension and the Live Activity widget read it from the shared keychain group.
///
/// One key belongs to one Mac: pairing with another makes a new one, so a Mac this phone was
/// paired with before can no longer seal anything the phone shows.
enum PushKey {
    private static let group = "GX2UMT3PY7.com.relsett.mau.shared"
    private static var base: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "app.mau",
         kSecAttrAccount as String: "push-key",
         kSecAttrAccessGroup as String: group]
    }
    nonisolated(unsafe) private static var cached: Data?

    /// The key for the Mac in `ticket`, as hex: the one it already has, or a new one if the
    /// key was made for another Mac. Nil if the keychain refuses (locked before the first
    /// unlock): nothing is replaced then. `extra`: a computer paired besides the primary one
    /// (`HostID`), which has a key of its own and leaves the primary's alone.
    static func hex(for ticket: String, extra: Bool = false) -> String? {
        guard let id = mac(of: ticket) else { return nil }
        if extra { return extraHex(for: id) }
        let key: Data
        switch stored() {
        case .unavailable:
            return nil
        case .found(let data, mac: let owner) where owner == id:
            key = data
        case .found(let data, mac: nil) where id == mac(of: UserDefaults.standard.string(forKey: "ticket") ?? ""):
            // Made before keys had a Mac: it is the one the phone is paired with now.
            guard bind(data, to: id, update: true) else { return nil }
            key = data
        case .found:
            guard let fresh = random(), bind(fresh, to: id, update: true) else { return nil }
            key = fresh
        case .missing:
            guard let fresh = random(), bind(fresh, to: id, update: false) else { return nil }
            key = fresh
        }
        cached = key
        share(key)
        return key.map { String(format: "%02x", $0) }.joined()
    }

    /// Forgetting the Mac: its key goes, with the app group's copy, so what it seals from now on
    /// (it may never have heard that the phone left) opens nowhere on this phone. The next Mac
    /// paired gets a new one.
    static func forgetPrimary() {
        SecItemDelete(base as CFDictionary)
        if let shared { try? FileManager.default.removeItem(at: shared) }
        cached = nil
    }

    /// The Mac's endpoint id (64 hex) in a ticket.
    static func mac(of ticket: String) -> String? {
        let t = ticket.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let colon = t.firstIndex(of: ":") else { return nil }
        let id = t[t.index(after: colon)...].prefix(64)
        return id.count == 64 && id.allSatisfy(\.isHexDigit) ? id.lowercased() : nil
    }

    private enum Stored {
        case found(Data, mac: String?)
        case missing
        case unavailable
    }

    /// The key in the keychain and the Mac it was made for (kept in its generic attribute).
    private static func stored() -> Stored {
        var query = base
        query[kSecReturnData as String] = true
        query[kSecReturnAttributes as String] = true
        var out: AnyObject?
        switch SecItemCopyMatching(query as CFDictionary, &out) {
        case errSecSuccess:
            // Not a key (it cannot be): there is an item, so a new key replaces it.
            guard let item = out as? [String: Any], let data = item[kSecValueData as String] as? Data, data.count == 32 else { return .found(Data(), mac: "") }
            let mac = (item[kSecAttrGeneric as String] as? Data).flatMap { String(data: $0, encoding: .utf8) }
            return .found(data, mac: mac)
        case errSecItemNotFound:
            return .missing
        default:
            return .unavailable
        }
    }

    private static func random() -> Data? {
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else { return nil }
        return Data(bytes)
    }

    /// Stores `key` as the one for `mac`, in place of the old one if `update`.
    private static func bind(_ key: Data, to mac: String, update: Bool) -> Bool {
        let values: [String: Any] = [kSecValueData as String: key, kSecAttrGeneric as String: Data(mac.utf8)]
        if update {
            return SecItemUpdate(base as CFDictionary, values as CFDictionary) == errSecSuccess
        }
        var add = base.merging(values) { $1 }
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(add as CFDictionary, nil) == errSecSuccess
    }

    /// The Live Activity's extension has no keychain (errSecNotAvailable): it reads the key
    /// from the app group, where the app leaves a copy. Readable after the first unlock only
    /// (the widget draws on the lock screen), and kept out of backups: the keychain item is
    /// this-device-only, and so is its copy.
    private static let shared = FileManager.default
        .containerURL(forSecurityApplicationGroupIdentifier: "group.com.relsett.mau")?
        .appendingPathComponent("push-key")

    private static func share(_ key: Data) {
        guard var url = shared else { return }
        if (try? Data(contentsOf: url)) != key {
            try? key.write(to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        }
        // Also for a copy written by a build from before (and after every atomic write, which
        // makes a new file).
        try? FileManager.default.setAttributes([.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath: url.path)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? url.setResourceValues(values)
    }

    /// The key: the one read last, or (`fresh`) as it is stored now.
    private static func read(fresh: Bool = false) -> Data? {
        if let cached, !fresh { return cached }
        var query = base
        query[kSecReturnData as String] = true
        var out: AnyObject?
        guard SecItemCopyMatching(query as CFDictionary, &out) == errSecSuccess,
              let data = out as? Data, data.count == 32 else {
            // No keychain here (the Live Activity): the app group's copy.
            guard let url = shared, let copy = try? Data(contentsOf: url), copy.count == 32 else { return nil }
            cached = copy
            return copy
        }
        cached = data
        return data
    }

    #if DEBUG
    /// The demo's Live Activity (Demo.swift, MAU_DEMO_LIVE): `text` sealed as the Mac seals what
    /// it pushes, with this phone's key, or with one made for the demo when there is none, so
    /// the widget opens it as it opens the Mac's.
    static func demoSeal(_ text: String) -> String {
        guard let key = read(fresh: true) ?? hex(for: "mau1:" + String(repeating: "d", count: 64)).flatMap({ _ in read(fresh: true) }),
              let box = try? AES.GCM.seal(Data(text.utf8), using: SymmetricKey(data: key)).combined else { return text }
        share(key)
        return "e:" + box.base64EncodedString()
    }
    #endif

    /// Opens base64 of nonce | ciphertext | tag, with the key as stored now (an extension's
    /// process outlives a key the app replaced or deleted).
    static func open(_ sealed: String) -> Data? {
        openFrom(sealed)?.plain
    }

    /// `open`, and which computer sealed it: nil for the primary, else its 16 hex digits.
    static func openFrom(_ sealed: String) -> (plain: Data, host: String?)? {
        guard let bytes = Data(base64Encoded: sealed), let box = try? AES.GCM.SealedBox(combined: bytes) else { return nil }
        // As stored now, not as an extension's process read it before: a Mac forgotten since
        // must not be opened by a key the app has deleted.
        if let key = read(fresh: true), let plain = try? AES.GCM.open(box, using: SymmetricKey(data: key)) { return (plain, nil) }
        // AES-GCM opens only with the key that sealed it: the others' fail at once.
        for fresh in [false, true] {
            if fresh { extraCache = nil }
            for (mac, key) in extraKeys() {
                if let plain = try? AES.GCM.open(box, using: SymmetricKey(data: key)) { return (plain, HostID.short(mac)) }
            }
        }
        return nil
    }

    // MARK: Other computers' keys

    private static let extraPrefix = "push-key."

    private static func extraQuery(_ mac: String) -> [String: Any] {
        var q = base
        q[kSecAttrAccount as String] = extraPrefix + mac
        return q
    }

    /// The key of a computer besides the primary, made the first time.
    private static func extraHex(for mac: String) -> String? {
        var query = extraQuery(mac)
        query[kSecReturnData as String] = true
        var out: AnyObject?
        let key: Data
        switch SecItemCopyMatching(query as CFDictionary, &out) {
        case errSecSuccess:
            guard let data = out as? Data, data.count == 32 else { return nil }
            key = data
        case errSecItemNotFound:
            guard let fresh = random() else { return nil }
            var add = extraQuery(mac)
            add[kSecValueData as String] = fresh
            add[kSecAttrGeneric as String] = Data(mac.utf8)
            add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            guard SecItemAdd(add as CFDictionary, nil) == errSecSuccess else { return nil }
            key = fresh
        default:
            return nil
        }
        extraCache = nil
        return key.map { String(format: "%02x", $0) }.joined()
    }

    nonisolated(unsafe) private static var extraCache: [(String, Data)]?

    /// Every other computer's key, by its endpoint id (64 hex). Read again when a key in hand
    /// opens nothing: an extension's process outlives a computer the app added.
    private static func extraKeys() -> [(String, Data)] {
        if let extraCache { return extraCache }
        var query = base
        query.removeValue(forKey: kSecAttrAccount as String)
        query[kSecMatchLimit as String] = kSecMatchLimitAll
        query[kSecReturnAttributes as String] = true
        query[kSecReturnData as String] = true
        var out: AnyObject?
        guard SecItemCopyMatching(query as CFDictionary, &out) == errSecSuccess, let items = out as? [[String: Any]] else { return [] }
        let keys: [(String, Data)] = items.compactMap { item in
            guard let account = item[kSecAttrAccount as String] as? String, account.hasPrefix(extraPrefix),
                  let data = item[kSecValueData as String] as? Data, data.count == 32 else { return nil }
            return (String(account.dropFirst(extraPrefix.count)), data)
        }
        extraCache = keys
        return keys
    }

    /// Forgets the key of a computer besides the primary: nothing it seals opens any more.
    static func forgetExtra(_ mac: String) {
        SecItemDelete(extraQuery(mac) as CFDictionary)
        extraCache = nil
    }

    /// A Live Activity string: "e:…" opened. Anything else did not come sealed from our Mac
    /// (a push anyone with a token could send) and shows as nothing.
    static func text(_ s: String) -> String {
        guard s.hasPrefix("e:") else { return "" }
        return open(String(s.dropFirst(2))).flatMap { String(data: $0, encoding: .utf8) } ?? ""
    }

    /// A notification's sealed part — title, body, session and data — if it has one and it opens.
    /// From a computer besides the primary, the session comes qualified with that computer
    /// (`HostID`), so a tap, an answer or a reply goes back to it.
    static func unseal(_ userInfo: [AnyHashable: Any]) -> [String: Any]? {
        guard let e = sealed(userInfo), let opened = openFrom(e) else { return nil }
        guard var inner = (try? JSONSerialization.jsonObject(with: opened.plain)) as? [String: Any] else { return nil }
        if let host = opened.host {
            inner["host"] = host
            if let s = inner["session"] as? String { inner["session"] = HostID.qualify(s, host: host) }
        }
        return inner
    }

    /// The sealed part as it came (base64), if there is one.
    static func sealed(_ userInfo: [AnyHashable: Any]) -> String? {
        (userInfo["data"] as? [String: Any])?["e"] as? String
    }

    /// What a notification's sealed part came to.
    enum Seal {
        /// No sealed part: a Mac from before sealing.
        case none
        /// There is one, but it does not open: not from our Mac.
        case unopened
        case opened([String: Any])

        init(_ userInfo: [AnyHashable: Any]) {
            if PushKey.sealed(userInfo) == nil { self = .none } else if let inner = PushKey.unseal(userInfo) { self = .opened(inner) } else { self = .unopened }
        }
    }

    /// The session a notification is about. The outer payload passes through the push relay
    /// and Apple, so a session the sealed part names wins. Older Macs seal title, body and data
    /// but not the session: then (sealed part opened, no session in it) the outer one is used;
    /// a relay cannot strip a field from a sealed part, so a newer Mac's binding still holds.
    /// A sealed part that does not open routes nowhere.
    static func session(in userInfo: [AnyHashable: Any]) -> String? {
        session(outer: userInfo, seal: Seal(userInfo))
    }

    static func session(outer: [AnyHashable: Any], seal: Seal) -> String? {
        switch seal {
        case .none: outer["session"] as? String
        case .unopened: nil
        case .opened(let inner): inner.keys.contains("session") ? inner["session"] as? String : outer["session"] as? String
        }
    }

    /// The notification's data (choices, question), by the same rule as `session`.
    static func sealedData(in userInfo: [AnyHashable: Any]) -> [String: Any]? {
        data(outer: userInfo, seal: Seal(userInfo))
    }

    static func data(outer: [AnyHashable: Any], seal: Seal) -> [String: Any]? {
        switch seal {
        case .none: outer["data"] as? [String: Any]
        case .unopened: nil
        case .opened(let inner): inner["data"] as? [String: Any] ?? (inner.keys.contains("session") ? nil : outer["data"] as? [String: Any])
        }
    }
}
