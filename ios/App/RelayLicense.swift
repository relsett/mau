import CryptoKit
import Foundation
import Observation
import StoreKit

/// Our relay's license. Mau and its notifications are free; our relay is free for 14 days from
/// this phone's first connection, then takes a one-time purchase. A relay of one's own is free
/// for good, and never asks us.
///
/// Our server (push/license.go) keeps where each device stands and lets the relay know; this
/// asks it, tells it about the purchase (the App Store's signed transaction) and names the
/// phone's hosts, which come under the phone's license.
@Observable @MainActor
final class RelayLicense {
    static let shared = RelayLicense()
    static let productID = "com.relsett.mau.relay"

    /// What the server says about this phone.
    struct Standing: Equatable {
        var licensed: Bool
        /// When the trial ends; nil: it has not started (the relay has not seen this phone).
        var trialEnds: Date?
        /// Whether the relay keeps out a phone past its trial (not before the license is on sale).
        var enforced: Bool
    }

    /// Where the phone stands, for the screens.
    enum Phase: Equatable {
        case unknown
        case licensed
        /// The trial starts with the first connection through our relay.
        case notStarted
        case trial(daysLeft: Int)
        /// Less than a day left.
        case lastDay
        case over
    }

    private(set) var standing: Standing?
    /// The purchase as the App Store offers it (its price in the person's currency).
    private(set) var product: Product?
    /// Its price as the App Store shows it; nil until the App Store answers.
    var displayPrice: String? {
        #if DEBUG
        // MAU_DEMO_PRICE=9.99: the demo's screenshots in a simulator, where no product comes.
        if product == nil, let p = ProcessInfo.processInfo.environment["MAU_DEMO_PRICE"], let price = Decimal(string: p) {
            return price.formatted(.currency(code: "USD"))
        }
        #endif
        return product?.displayPrice
    }
    /// A purchase or restore under way.
    private(set) var busy = false
    /// The App Store has this phone's purchase. For the screens only: what the relay lets
    /// through is the server's to say.
    private(set) var bought: Bool
    /// A purchase the server has not taken yet (its signed transaction): bought with no link on
    /// our relay to ask with (the demo, App Review) or while the server didn't answer. It goes
    /// with the next ask that can be made.
    private(set) var unsent: String? {
        didSet { defaults.set(unsent, forKey: Self.unsentKey) }
    }
    @ObservationIgnored private let defaults: UserDefaults
    /// Purchases taken so far: an App Store lookup begun before one does not undo it.
    @ObservationIgnored private var takes = 0
    private static let unsentKey = "relayUnsentPurchase"

    /// The key to sign with and the other devices to license with it (the phone's other keys,
    /// its hosts); nil until the app has them.
    @ObservationIgnored var identity: () -> (key: String, devices: [String])? = { nil }
    @ObservationIgnored private var lastAsked: Date?
    @ObservationIgnored private var listening: Task<Void, Never>?
    /// The time the screens go by: moves on when the trial reaches its last day or its end, so
    /// what they show changes then even with the app open.
    private var clock = Date()
    @ObservationIgnored private var ticking: Task<Void, Never>?

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let kept = defaults.string(forKey: Self.unsentKey)
        unsent = kept
        // Kept only once the App Store had verified it: bought until the App Store says otherwise.
        bought = kept != nil
    }

    var phase: Phase { Self.phase(standing, bought: bought, unsent: unsent != nil, now: clock) }

    /// The server's word, unless the App Store's is newer: a purchase the server hasn't had
    /// yet, or no answer from it at all, shows as bought.
    static func phase(_ s: Standing?, bought: Bool = false, unsent: Bool = false, now: Date) -> Phase {
        if bought && (s == nil || unsent) { return .licensed }
        guard let s else { return .unknown }
        if s.licensed { return .licensed }
        guard let ends = s.trialEnds else { return .notStarted }
        let left = ends.timeIntervalSince(now)
        if left <= 0 { return .over }
        if left < 24 * 3600 { return .lastDay }
        return .trial(daysLeft: Int((left / (24 * 3600)).rounded(.up)))
    }

    /// The relay keeps this phone out now (and would let it in with the license).
    var shutOut: Bool { phase == .over && standing?.enforced == true }

    // MARK: Asking the server

    /// Asks where the phone stands, at most hourly unless `now` (after an answer: until one
    /// comes, every time); sends the purchase along if the phone has one the server does not
    /// know (it was made offline, in the demo, or on another phone).
    func refresh(now: Bool = false) async {
        clock = Date()
        // A purchase the server hasn't had is not held back by the hour.
        if !now, unsent == nil, let last = lastAsked, Date().timeIntervalSince(last) < 3600 { return }
        startListening()
        await loadProduct()
        // What the phone has bought goes with the first ask, so the answer covers it.
        var purchase = unsent
        if purchase == nil, bought { purchase = await Self.entitlement() }
        guard let answer = try? await ask(transaction: purchase) else { return }
        if let purchase, unsent == purchase { unsent = nil }
        lastAsked = Date()
        if !answer.licensed, purchase == nil, let jws = await Self.entitlement() {
            _ = try? await ask(transaction: jws)
        }
    }

    /// The purchase as the App Store offers it, for its price (the demo, App Review), and
    /// whether this phone has it.
    func loadProduct() async {
        if product == nil { product = try? await Product.products(for: [Self.productID]).first }
        await checkEntitlement()
    }

    /// Whether the App Store has this phone's purchase (it knows offline too).
    func checkEntitlement() async {
        let before = takes
        let has = await Self.entitlement() != nil
        if takes == before { bought = has }
    }

    /// Buys the license; true once it is bought (false: cancelled, or waiting for a parent).
    func buy() async throws -> Bool {
        busy = true
        defer { busy = false }
        if product == nil { product = try await Product.products(for: [Self.productID]).first }
        guard let product else { throw Unavailable() }
        startListening()
        switch try await product.purchase() {
        case .success(let result):
            let transaction = try result.payloadValue
            // Bought: Apple keeps it, and the next refresh sends it again if this one fails.
            await transaction.finish()
            try await take(result.jwsRepresentation)
            return true
        case .pending, .userCancelled:
            return false
        @unknown default:
            return false
        }
    }

    /// A purchase made before (another phone, a reinstall): from the App Store, to the server.
    /// False if there is none.
    func restore() async throws -> Bool {
        busy = true
        defer { busy = false }
        try await AppStore.sync()
        guard let jws = await Self.entitlement() else { return false }
        try await take(jws)
        return true
    }

    /// A purchase the App Store has verified: bought on this phone from now on, and to the
    /// server as soon as it can be asked. Throws only if the server refuses it.
    func take(_ jws: String) async throws {
        takes += 1
        bought = true
        unsent = jws
        try await deliver()
    }

    /// The App Store took the purchase back: no longer bought here, and the server told.
    private func revoked(_ jws: String) async {
        takes += 1
        bought = await Self.entitlement() != nil
        unsent = jws
        _ = try? await deliver()
    }

    /// Sends the purchase the server hasn't taken; true once it has. No link on our relay or
    /// no answer: false, and it waits for the next refresh. Throws if the server refuses it.
    @discardableResult
    private func deliver() async throws -> Bool {
        guard let jws = unsent, let answer = try? await ask(transaction: jws) else { return false }
        if unsent == jws { unsent = nil }
        guard answer.licensed else { throw Refused(reason: answer.reason) }
        return true
    }

    /// Purchases that finish outside the app (a parent's approval, another device): from launch.
    func startListening() {
        guard listening == nil else { return }
        // Bought before (another phone, a reinstall) shows so before the server answers.
        Task { await checkEntitlement() }
        listening = Task { [weak self] in
            for await update in Transaction.updates {
                switch update {
                case .verified(let t) where t.productID == Self.productID:
                    await t.finish()
                    if t.revocationDate == nil {
                        try? await self?.take(update.jwsRepresentation)
                    } else {
                        // Refunded: the purchase kept from before must not license again; the
                        // revoked one takes its place, so the server hears of the refund.
                        await self?.revoked(update.jwsRepresentation)
                    }
                case .unverified(let t, _):
                    // Not the App Store's: nothing to deliver.
                    await t.finish()
                default:
                    continue
                }
            }
        }
    }

    private static func entitlement() async -> String? {
        guard let result = await Transaction.currentEntitlement(for: productID), case .verified(let t) = result,
              t.revocationDate == nil else { return nil }
        return result.jwsRepresentation
    }

    /// Asks the server (with the purchase, if given) and keeps its answer.
    @discardableResult
    private func ask(transaction: String?) async throws -> Answer {
        guard let (key, devices) = identity() else { throw Unreachable() }
        guard let url = Self.url else { throw Unreachable() }
        var body: [String: Any] = ["hosts": Array(devices.prefix(16))]
        if let transaction { body["transaction"] = transaction }
        guard let data = try? JSONSerialization.data(withJSONObject: body),
              let request = Self.signedRequest(url: url, body: data, key: key, at: Date(), nonce: Self.nonce()) else { throw Unreachable() }
        guard let (reply, _) = try? await URLSession.shared.data(for: request),
              let answer = try? JSONDecoder().decode(Answer.self, from: reply) else { throw Unreachable() }
        standing = Standing(licensed: answer.licensed, trialEnds: answer.trial_ends > 0 ? Date(timeIntervalSince1970: TimeInterval(answer.trial_ends)) : nil,
                            enforced: answer.enforced)
        clock = Date()
        tick()
        return answer
    }

    /// Takes `key`, which the phone is throwing away (Forget, another computer paired), off the
    /// license it may be under, so that the key the phone pairs with next has its place. Best
    /// effort: not heard, the place frees itself once the key has not been seen for a month.
    static func release(key: String) async {
        guard let request = releaseRequest(key: key) else { return }
        _ = try? await URLSession.shared.data(for: request)
    }

    static func releaseRequest(key: String, at: Date = Date()) -> URLRequest? {
        guard let url, let body = try? JSONSerialization.data(withJSONObject: ["release": true]) else { return nil }
        return signedRequest(url: url, body: body, key: key, at: at, nonce: nonce())
    }

    struct Answer: Decodable {
        var licensed: Bool
        var trial_ends: Int64
        var enforced: Bool
        var reason: String?
    }

    /// Moves `clock` on at the trial's next turn (its last day, its end).
    private func tick() {
        ticking?.cancel()
        guard let ends = standing?.trialEnds, standing?.licensed == false else { return }
        let next = [ends.addingTimeInterval(-24 * 3600), ends].first { $0 > Date() }
        guard let next else { return }
        ticking = Task { [weak self] in
            try? await Task.sleep(for: .seconds(next.timeIntervalSinceNow + 1))
            guard !Task.isCancelled, let self else { return }
            clock = Date()
            tick()
        }
    }

    /// Our push server's license address, next to our relay.
    static var url: URL? { URL(string: "mau-push/v1/license", relativeTo: URL(string: defaultRelayUrl())) }

    // MARK: Signing (push/main.go's signedMessage, as the host signs its sends)

    /// `body` POSTed to `url`, signed with the phone's key (64 hex characters).
    static func signedRequest(url: URL, body: Data, key: String, at: Date, nonce: String) -> URLRequest? {
        guard let seed = Data(hex: key), seed.count == 32,
              let priv = try? Curve25519.Signing.PrivateKey(rawRepresentation: seed) else { return nil }
        let time = String(Int64(at.timeIntervalSince1970))
        guard let sig = try? priv.signature(for: message(path: url.path, time: time, nonce: nonce, body: body)) else { return nil }
        var r = URLRequest(url: url, timeoutInterval: 20)
        r.httpMethod = "POST"
        r.httpBody = body
        r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        r.setValue(priv.publicKey.rawRepresentation.hex, forHTTPHeaderField: "Mau-Key")
        r.setValue(time, forHTTPHeaderField: "Mau-Time")
        r.setValue(nonce, forHTTPHeaderField: "Mau-Nonce")
        r.setValue(sig.hex, forHTTPHeaderField: "Mau-Signature")
        return r
    }

    static func message(path: String, time: String, nonce: String, body: Data) -> Data {
        let sum = SHA256.hash(data: body).map { String(format: "%02x", $0) }.joined()
        return Data("mau-push-v1\nPOST\n\(path)\n\(time)\n\(nonce)\n\(sum)".utf8)
    }

    private static func nonce() -> String {
        (0..<16).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined()
    }

    /// The endpoint id (public key, hex) of a phone key.
    static func publicID(key: String) -> String? {
        guard let seed = Data(hex: key), seed.count == 32, let priv = try? Curve25519.Signing.PrivateKey(rawRepresentation: seed) else { return nil }
        return priv.publicKey.rawRepresentation.hex
    }

    /// The host id in a ticket (`mau1:<64 hex>…`).
    static func hostID(ticket: String) -> String? {
        ticket.firstMatch(of: /mau1:([0-9a-f]{64})/).map { String($0.output.1) }
    }

    struct Unavailable: LocalizedError {
        var errorDescription: String? { String(localized: "The App Store isn't answering. Try again.") }
    }

    /// No link on our relay to ask with, or no answer from our server.
    struct Unreachable: Error {}

    /// The server did not take the purchase.
    struct Refused: LocalizedError {
        let reason: String?
        var errorDescription: String? {
            reason == "TooManyDevices"
                ? String(localized: "This purchase already covers 20 devices. A device you stop using frees its place after a month.")
                : String(localized: "Mau's server didn't accept this purchase. Write to us at mvrd.kz@gmail.com.")
        }
    }

    #if DEBUG
    /// MAU_DEMO_LICENSE=trial|lastday|over|licensed: a standing for the demo and UI tests.
    func pretend(_ name: String) {
        let day: TimeInterval = 24 * 3600
        switch name {
        case "trial": standing = Standing(licensed: false, trialEnds: Date().addingTimeInterval(5 * day - 60), enforced: true)
        // Tonight's midnight: the same end on every launch today, as the server's would be.
        case "lastday": standing = Standing(licensed: false, trialEnds: Calendar.current.startOfDay(for: Date()).addingTimeInterval(day), enforced: true)
        case "over": standing = Standing(licensed: false, trialEnds: Date().addingTimeInterval(-day), enforced: true)
        case "licensed": standing = Standing(licensed: true, trialEnds: nil, enforced: true)
        default: break
        }
        clock = Date()
        lastAsked = .distantFuture
    }
    #endif
}

extension Data {
    init?(hex: String) {
        guard hex.count % 2 == 0 else { return nil }
        var out = Data(capacity: hex.count / 2)
        var i = hex.startIndex
        while i < hex.endIndex {
            let j = hex.index(i, offsetBy: 2)
            guard let b = UInt8(hex[i..<j], radix: 16) else { return nil }
            out.append(b)
            i = j
        }
        self = out
    }

    var hex: String { map { String(format: "%02x", $0) }.joined() }
}
