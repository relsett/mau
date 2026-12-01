import Foundation

/// Folders for what the phone keeps of you (recordings, photos, pictures from the Mac): readable
/// only while the phone is unlocked, or while the app has the file open (a recording or a copy
/// carries on when it locks), like the cached chats. Files made in such a folder take its
/// protection. Unless said, they are left out of iCloud backups: they are on their way to the
/// Mac, or come from it again.
enum PrivateFolder {
    static var protection: [FileAttributeKey: Any] { [.protectionKey: FileProtectionType.completeUnlessOpen] }

    /// Makes the folder if needed and protects it and what is already in it (files from
    /// versions that did not).
    @discardableResult
    static func prepare(_ url: URL, backup: Bool = false) -> URL {
        let fm = FileManager.default
        try? fm.createDirectory(at: url, withIntermediateDirectories: true, attributes: protection)
        let current = (try? fm.attributesOfItem(atPath: url.path))?[.protectionKey] as? FileProtectionType
        if current != .completeUnlessOpen {
            // Once: the folder was made by a version that did not protect it.
            try? fm.setAttributes(protection, ofItemAtPath: url.path)
            for f in (try? fm.contentsOfDirectory(at: url, includingPropertiesForKeys: nil)) ?? [] {
                try? fm.setAttributes(protection, ofItemAtPath: f.path)
            }
        }
        if !backup {
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            var folder = url
            try? folder.setResourceValues(values)
        }
        return url
    }

    /// A file copied in keeps its own protection: it gets the folder's.
    static func protect(_ file: URL) {
        try? FileManager.default.setAttributes(protection, ofItemAtPath: file.path)
    }
}
