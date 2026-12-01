import ImageIO
import UIKit

/// Photos you attach: kept on the phone (to show in the chat) and sent to the Mac, which saves
/// them under ~/.config/mau/uploads and the message names the path for the agent.
///
/// Until the Mac has them they live in Application Support (`pending`): iOS may empty Caches
/// at any time, and a failed message's Retry needs its photos. Delivered, they move to Caches
/// (`sent`), where they only serve to show the chat. Both are protected like the chats and
/// left out of backups.
enum Uploads {
    static let pending: URL = PrivateFolder.prepare(
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("uploads"))
    static let sent: URL = PrivateFolder.prepare(
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("uploads"))

    static func url(_ name: String) -> URL {
        let waiting = pending.appendingPathComponent(name)
        return FileManager.default.fileExists(atPath: waiting.path) ? waiting : sent.appendingPathComponent(name)
    }

    /// A JPEG of at most 2048 px on the long side; returns its file name. Decoded and resized
    /// off the main thread (a photo from the camera is 48 MP).
    static func save(_ data: Data) async -> String? {
        await Task.detached(priority: .userInitiated) { write(jpeg(data)) }.value
    }

    /// As `save`, on the calling thread.
    static func save(_ data: Data) -> String? {
        write(jpeg(data))
    }

    /// ImageIO's thumbnail: the full image is never decoded, and the photo's orientation is
    /// applied.
    private static func jpeg(_ data: Data) -> Data? {
        guard let source = CGImageSourceCreateWithData(data as CFData, [kCGImageSourceShouldCache: false] as CFDictionary) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: 2048,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        return UIImage(cgImage: image).jpegData(compressionQuality: 0.82)
    }

    private static func write(_ jpeg: Data?) -> String? {
        guard let jpeg else { return nil }
        let name = UUID().uuidString.prefix(12).lowercased() + ".jpg"
        do {
            try jpeg.write(to: pending.appendingPathComponent(name), options: [.atomic, .completeFileProtectionUnlessOpen])
            return name
        } catch {
            return nil
        }
    }

    /// The Mac has them: they go to Caches, to show in the chat.
    static func delivered(_ names: [String]) {
        let fm = FileManager.default
        for name in names {
            let from = pending.appendingPathComponent(name), to = sent.appendingPathComponent(name)
            guard fm.fileExists(atPath: from.path) else { continue }
            try? fm.removeItem(at: to)
            try? fm.moveItem(at: from, to: to)
        }
    }

    /// Deletes waiting files no unsent message holds (a failed message deleted, a photo picked
    /// and never sent), once they are a day old.
    static func prune(keeping held: Set<String>) {
        let fm = FileManager.default
        let files = (try? fm.contentsOfDirectory(at: pending, includingPropertiesForKeys: [.contentModificationDateKey])) ?? []
        for f in files where !held.contains(f.lastPathComponent) {
            let date = (try? f.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            if Date().timeIntervalSince(date) > 86_400 { try? fm.removeItem(at: f) }
        }
    }

    static func isImage(_ name: String) -> Bool {
        ["jpg", "jpeg", "png", "heic", "gif", "webp"].contains((name as NSString).pathExtension.lowercased())
    }

    enum Refused: LocalizedError {
        case tooLarge(String)
        var errorDescription: String? {
            switch self {
            case .tooLarge(let name): String(localized: "\(name) is over \(Uploads.maxMB) MB.")
            }
        }
    }

    /// The biggest file the Mac takes, in MB.
    static var maxMB: UInt64 { maxUploadBytes() >> 20 }

    /// A file picked in Files, copied in as "<id>_<its name>". Refused before copying if the
    /// Mac would not take it.
    static func saveFile(_ src: URL) throws -> String {
        let scoped = src.startAccessingSecurityScopedResource()
        defer { if scoped { src.stopAccessingSecurityScopedResource() } }
        if let size = try? src.resourceValues(forKeys: [.fileSizeKey]).fileSize, UInt64(size) > maxUploadBytes() {
            throw Refused.tooLarge(src.lastPathComponent)
        }
        let base = src.lastPathComponent.replacingOccurrences(of: " ", with: "_")
        let name = UUID().uuidString.prefix(6).lowercased() + "_" + base
        let dest = pending.appendingPathComponent(name)
        try FileManager.default.copyItem(at: src, to: dest)
        PrivateFolder.protect(dest)
        return name
    }

    /// Every attachment kept here (forgetting the Mac).
    static func removeAll() {
        for d in [pending, sent] {
            try? FileManager.default.removeItem(at: d)
            PrivateFolder.prepare(d)
        }
    }

    /// The name to show: the file's own, without our prefix.
    static func display(_ name: String) -> String {
        guard let i = name.firstIndex(of: "_"), name.distance(from: name.startIndex, to: i) == 6 else { return name }
        return String(name[name.index(after: i)...])
    }

    /// The text with upload paths and Claude's "[Image #1]" marks taken out, and the Mac's file
    /// names it mentioned.
    static func strip(_ text: String) -> (text: String, files: [String]) {
        var files: [String] = []
        var out = text
        for m in text.matches(of: /\S*\/\.config\/mau\/uploads\/([A-Za-z0-9._-]+)/) {
            files.append(String(m.output.1))
        }
        out.replace(/\S*\/\.config\/mau\/uploads\/[A-Za-z0-9._-]+/, with: "")
        out.replace(/\[Image #\d+\]/, with: "")
        return (out.trimmingCharacters(in: .whitespacesAndNewlines), files)
    }
}

import SwiftUI

/// A non-image attachment: its icon and name.
struct FileTile: View {
    let name: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Image(systemName: "doc.fill").font(.title3).foregroundStyle(.secondary)
            Text(verbatim: Uploads.display(name))
                .font(.caption2.weight(.medium))
                .foregroundStyle(.primary)
                .lineLimit(2)
                .truncationMode(.middle)
        }
        .padding(8)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Palette.sunken)
    }
}

/// Pictures decoded at the size they are shown (ImageIO thumbnails, off the main thread) and
/// kept in memory for a while: a chat full of photos neither stutters nor holds full images.
enum Thumbnails {
    /// The longest side of a picture shown full screen, in points.
    static let fullScreen: CGFloat = 1024

    private final class Store: @unchecked Sendable {
        let cache: NSCache<NSString, UIImage> = {
            let c = NSCache<NSString, UIImage>()
            c.totalCostLimit = 48 << 20
            return c
        }()
    }

    private struct Decoded: @unchecked Sendable { let image: UIImage? }

    private static let store = Store()

    /// The file's date is part of the key: a picture fetched again is decoded again.
    private static func key(_ url: URL, _ pixels: Int) -> NSString {
        let date = (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate)?.timeIntervalSince1970 ?? 0
        return "\(url.path)|\(pixels)|\(date)" as NSString
    }

    @MainActor static func cached(_ url: URL, pixels: Int) -> UIImage? {
        store.cache.object(forKey: key(url, pixels))
    }

    @MainActor static func load(_ url: URL, pixels: Int) async -> UIImage? {
        let key = key(url, pixels)
        if let hit = store.cache.object(forKey: key) { return hit }
        let decoded = await Task.detached(priority: .userInitiated) { Decoded(image: downsample(url, pixels: pixels)) }.value
        if let image = decoded.image {
            store.cache.setObject(image, forKey: key, cost: Int(image.size.width * image.size.height * image.scale * image.scale * 4))
        }
        return decoded.image
    }

    nonisolated static func downsample(_ url: URL, pixels: Int) -> UIImage? {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: max(pixels, 1),
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        return UIImage(cgImage: image)
    }
}

/// A picture file, decoded for the size it is shown at; a quiet plate until it is ready.
struct LocalImage: View {
    let url: URL
    /// The longest side it is shown at.
    let points: CGFloat
    /// Fill the frame (cropped) or fit in it whole.
    var fill = true
    @Environment(\.displayScale) private var scale
    @State private var image: UIImage?

    var body: some View {
        Group {
            if let image {
                Image(uiImage: image).resizable().aspectRatio(contentMode: fill ? .fill : .fit)
            } else {
                Palette.sunken.overlay(Image(systemName: "photo").foregroundStyle(.secondary))
            }
        }
        .task(id: url) {
            let pixels = Int(points * scale)
            image = Thumbnails.cached(url, pixels: pixels)
            if image == nil { image = await Thumbnails.load(url, pixels: pixels) }
        }
    }
}
