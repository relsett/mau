import CryptoKit
import SwiftUI
import UIKit

/// Pictures on the Mac that the agent's messages point at (absolute paths), fetched when
/// shown and kept in Caches. A file the agent may have redrawn is fetched again once per launch.
@MainActor
enum RemoteImages {
    /// Protected like the cached chats: what an agent drew can be private.
    static let dir: URL = PrivateFolder.prepare(
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("remote-images"))

    private static let pattern = try! NSRegularExpression(
        pattern: #"(?<![\w.~])(/[^\s`'"()<>\[\]{}|*]+?\.(?:png|jpe?g|gif|webp|heic))(?=$|[\s`'"()<>\[\],.;:!?*])"#,
        options: [.caseInsensitive])
    private static var found: [String: [String]] = [:]
    private static var fresh: Set<String> = []
    private static var inFlight: [String: Task<URL?, Never>] = [:]

    /// Picture paths in a message, in order, without repeats.
    static func paths(in text: String) -> [String] {
        if let known = found[text] { return known }
        let ns = text as NSString
        var out: [String] = []
        for m in pattern.matches(in: text, range: NSRange(location: 0, length: ns.length)) {
            let p = ns.substring(with: m.range(at: 1))
            if !out.contains(p) { out.append(p) }
        }
        if found.count > 2000 { found.removeAll() }
        found[text] = out
        return out
    }

    /// One path on two computers is two pictures: another computer's path is keyed with it
    /// (the Mac's as before, so its copies stay).
    private static func key(_ path: String, _ host: String?) -> String {
        host.map { "\($0):\(path)" } ?? path
    }

    private static func file(_ path: String, _ host: String?) -> URL {
        let hash = SHA256.hash(data: Data(key(path, host).utf8)).prefix(12).map { String(format: "%02x", $0) }.joined()
        return dir.appendingPathComponent("\(hash).\((path as NSString).pathExtension.lowercased())")
    }

    /// The copy here, if there is one.
    static func cachedFile(_ path: String, host: String? = nil) -> URL? {
        let f = file(path, host)
        return FileManager.default.fileExists(atPath: f.path) ? f : nil
    }

    /// The picture as a file here: fetched from the Mac once per launch (the agent may have
    /// redrawn it), else the copy from before.
    static func load(_ path: String, host: String?, with mau: Mau?) async -> URL? {
        let key = key(path, host)
        guard let mau, !fresh.contains(key) else { return cachedFile(path, host: host) }
        if let t = inFlight[key] { return await t.value }
        let task = Task<URL?, Never> {
            let dest = file(path, host)
            let tmp = dest.appendingPathExtension("part")
            try? FileManager.default.removeItem(at: tmp)
            do {
                _ = try await mau.fetchImage(path: path, dest: tmp.path)
                try? FileManager.default.removeItem(at: dest)
                try FileManager.default.moveItem(at: tmp, to: dest)
                fresh.insert(key)
            } catch {
                AppModel.log.notice("image \(path, privacy: .private): \(error.localizedDescription, privacy: .private)")
                try? FileManager.default.removeItem(at: tmp)
            }
            return cachedFile(path, host: host)
        }
        inFlight[key] = task
        let url = await task.value
        inFlight[key] = nil
        return url
    }
}

/// The pictures an agent's message mentions, under it; a tap shows one full screen. The first
/// few come from the Mac by themselves; the rest, each a tap away (a message naming hundreds of
/// files would otherwise fetch them all).
struct RemoteThumbs: View {
    @Environment(AppModel.self) private var model
    let paths: [String]
    /// How many pictures of a message are fetched without asking.
    static let automatic = 8
    @State private var files: [String: URL] = [:]
    /// Pictures past the first few that you tapped to load.
    @State private var asked: Set<String> = []
    /// Bumped when a picture came anew from the Mac, to draw it again.
    @State private var revision: [String: Int] = [:]
    @State private var missing: Set<String> = []
    @State private var open: String?

    var body: some View {
        // Stacked, never a sideways scroller: the chat itself must only ever move up and down.
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(paths.enumerated()), id: \.element) { i, path in
                let fetches = Self.fetches(i, path, asked: asked)
                tile(path, fetches: fetches)
                    .task(id: "\(fetches) \(path)") {
                        // A copy from before shows either way: it costs the Mac nothing.
                        if let f = RemoteImages.cachedFile(path, host: HostID.split(model.visible ?? "").host) { files[path] = f }
                        guard fetches else { return }
                        if let f = await model.remoteImage(path) {
                            files[path] = f
                            revision[path, default: 0] += 1
                        } else if files[path] == nil {
                            missing.insert(path)
                        }
                    }
            }
        }
        .fullScreenCover(item: Binding(get: { open.map(RemotePicture.init) }, set: { open = $0?.id })) { p in
            ZStack(alignment: .topTrailing) {
                Color.black.ignoresSafeArea()
                if let f = files[p.id] {
                    LocalImage(url: f, points: Thumbnails.fullScreen, fill: false)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
                Button { open = nil } label: {
                    Image(systemName: "xmark").font(.title3.weight(.semibold)).foregroundStyle(.white).padding(20)
                }
                .accessibilityLabel("Close")
            }
        }
    }

    /// Whether the picture at `index` comes from the Mac: one of the first few, or asked for.
    static func fetches(_ index: Int, _ path: String, asked: Set<String>) -> Bool {
        index < automatic || asked.contains(path)
    }

    /// The whole picture, never cropped, never wider than the chat.
    @ViewBuilder private func tile(_ path: String, fetches: Bool) -> some View {
        Group {
            if let f = files[path] {
                LocalImage(url: f, points: 320, fill: false)
                    .id(revision[path, default: 0])
                    .frame(maxWidth: 320, maxHeight: 240, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Palette.sunken
                    .frame(width: 180, height: 120)
                    .overlay {
                        if missing.contains(path) || !fetches {
                            VStack(spacing: 6) {
                                Image(systemName: fetches ? "photo" : "arrow.down.circle").foregroundStyle(.secondary)
                                Text(verbatim: (path as NSString).lastPathComponent)
                                    .font(.caption2).foregroundStyle(.secondary).lineLimit(1).padding(.horizontal, 8)
                                if !fetches {
                                    Text("Tap to load").font(.caption2.weight(.medium)).foregroundStyle(.secondary)
                                }
                            }
                        } else {
                            Loader(size: 20)
                        }
                    }
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .contentShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .onTapGesture {
            if files[path] != nil {
                open = path
            } else if !fetches {
                asked.insert(path)
            }
        }
        .accessibilityIdentifier("remote-image")
        .accessibilityValue(files[path] != nil ? "loaded" : !fetches ? "tap to load" : missing.contains(path) ? "missing" : "loading")
    }
}

private struct RemotePicture: Identifiable { let id: String }
