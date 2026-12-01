import CryptoKit
import XCTest
@testable import Mau

@MainActor
final class RelayLicenseTests: XCTestCase {
    /// The key and message of host/src/push.rs's `requests_are_signed`: the server checks both
    /// the same way (push/main.go's signedMessage).
    func testRequestsAreSignedAsTheServerChecks() throws {
        let key = String(repeating: "07", count: 32)
        let msg = RelayLicense.message(path: "/mau-push/v1/send", time: "1800000000", nonce: "000102030405060708090a0b0c0d0e0f", body: Data("{}".utf8))
        XCTAssertEqual(String(decoding: msg, as: UTF8.self),
                       "mau-push-v1\nPOST\n/mau-push/v1/send\n1800000000\n000102030405060708090a0b0c0d0e0f\n44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a")

        let url = try XCTUnwrap(URL(string: "https://relay.example/mau-push/v1/license"))
        let body = Data(#"{"hosts":[]}"#.utf8)
        let at = Date(timeIntervalSince1970: 1_800_000_000)
        let r = try XCTUnwrap(RelayLicense.signedRequest(url: url, body: body, key: key, at: at, nonce: "00112233445566778899aabbccddeeff"))
        XCTAssertEqual(r.value(forHTTPHeaderField: "Mau-Key"), "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c")
        XCTAssertEqual(r.value(forHTTPHeaderField: "Mau-Time"), "1800000000")
        XCTAssertEqual(r.httpMethod, "POST")
        let pub = try Curve25519.Signing.PublicKey(rawRepresentation: XCTUnwrap(Data(hex: r.value(forHTTPHeaderField: "Mau-Key") ?? "")))
        let sig = try XCTUnwrap(Data(hex: r.value(forHTTPHeaderField: "Mau-Signature") ?? ""))
        let signed = RelayLicense.message(path: "/mau-push/v1/license", time: "1800000000", nonce: "00112233445566778899aabbccddeeff", body: body)
        XCTAssertTrue(pub.isValidSignature(sig, for: signed))

        XCTAssertNil(RelayLicense.signedRequest(url: url, body: body, key: "not hex", at: at, nonce: "00"))
        // The other links' keys go along by their endpoint ids.
        XCTAssertEqual(RelayLicense.publicID(key: key), "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c")
        XCTAssertNil(RelayLicense.publicID(key: "07"))
        XCTAssertEqual(RelayLicense.url?.absoluteString, URL(string: defaultRelayUrl())?.appending(path: "mau-push/v1/license").absoluteString)
    }

    /// A key thrown away asks to leave its license, signed with that key: only its holder can.
    func testAReleaseIsSignedWithTheKeyThatGoes() throws {
        let key = String(repeating: "07", count: 32)
        let r = try XCTUnwrap(RelayLicense.releaseRequest(key: key, at: Date(timeIntervalSince1970: 1_800_000_000)))
        XCTAssertEqual(r.value(forHTTPHeaderField: "Mau-Key"), RelayLicense.publicID(key: key))
        let body = try XCTUnwrap(r.httpBody)
        XCTAssertEqual(try JSONSerialization.jsonObject(with: body) as? [String: Bool], ["release": true])
        let pub = try Curve25519.Signing.PublicKey(rawRepresentation: XCTUnwrap(Data(hex: r.value(forHTTPHeaderField: "Mau-Key") ?? "")))
        let sig = try XCTUnwrap(Data(hex: r.value(forHTTPHeaderField: "Mau-Signature") ?? ""))
        let signed = RelayLicense.message(path: r.url?.path ?? "", time: "1800000000", nonce: r.value(forHTTPHeaderField: "Mau-Nonce") ?? "", body: body)
        XCTAssertTrue(pub.isValidSignature(sig, for: signed))
        XCTAssertEqual(r.url?.absoluteString, RelayLicense.url?.absoluteString)
    }

    func testPhases() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let day: TimeInterval = 24 * 3600
        func phase(_ licensed: Bool, _ ends: TimeInterval?) -> RelayLicense.Phase {
            RelayLicense.phase(.init(licensed: licensed, trialEnds: ends.map { now.addingTimeInterval($0) }, enforced: true), now: now)
        }
        XCTAssertEqual(RelayLicense.phase(nil, now: now), .unknown)
        XCTAssertEqual(phase(true, -day), .licensed)
        XCTAssertEqual(phase(false, nil), .notStarted)
        XCTAssertEqual(phase(false, 7 * day), .trial(daysLeft: 7))
        XCTAssertEqual(phase(false, 4 * day + 60), .trial(daysLeft: 5))
        XCTAssertEqual(phase(false, day + 1), .trial(daysLeft: 2))
        XCTAssertEqual(phase(false, day - 1), .lastDay)
        XCTAssertEqual(phase(false, 0), .over)
        XCTAssertEqual(phase(false, -day), .over)
    }

    func testHostIDs() {
        let id = String(repeating: "ab", count: 32)
        XCTAssertEqual(RelayLicense.hostID(ticket: "mau1:\(id)-\(String(repeating: "c", count: 32))"), id)
        XCTAssertEqual(RelayLicense.hostID(ticket: "mau1:\(id)?relay=x"), id)
        XCTAssertNil(RelayLicense.hostID(ticket: "mau1:xyz"))
    }

    func testStandingWords() {
        XCTAssertNil(relayStandingText(.unknown))
        XCTAssertEqual(relayStandingText(.trial(daysLeft: 5)), String(localized: "Free trial: \(5) days left"))
        XCTAssertNotNil(relayStandingText(.over))
    }
}

import StoreKitTest

/// Bought where the server can't be asked (the demo, App Review, no host on our relay yet, or
/// no answer): the App Store's word shows as bought, and the purchase waits for the server.
@MainActor
final class RelayPurchaseTests: XCTestCase {
    private var defaults: UserDefaults!
    private var suite = ""

    override func setUp() async throws {
        suite = "relay-tests-\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suite)
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suite)
    }

    /// No link on our relay to ask with.
    private func license() -> RelayLicense {
        let l = RelayLicense(defaults: defaults)
        l.identity = { nil }
        return l
    }

    func testPhaseGoesByTheAppStoreUntilTheServerKnows() {
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        let trial = RelayLicense.Standing(licensed: false, trialEnds: now.addingTimeInterval(3 * 24 * 3600), enforced: true)
        let over = RelayLicense.Standing(licensed: false, trialEnds: now.addingTimeInterval(-60), enforced: true)
        // No answer from the server: the App Store's purchase shows.
        XCTAssertEqual(RelayLicense.phase(nil, bought: true, now: now), .licensed)
        XCTAssertEqual(RelayLicense.phase(nil, bought: false, now: now), .unknown)
        // A purchase the server hasn't had yet beats its older answer.
        XCTAssertEqual(RelayLicense.phase(over, bought: true, unsent: true, now: now), .licensed)
        // Once it has answered about the purchase, its word stands (a refusal too).
        XCTAssertEqual(RelayLicense.phase(trial, bought: true, unsent: false, now: now), .trial(daysLeft: 3))
        XCTAssertEqual(RelayLicense.phase(over, bought: true, unsent: false, now: now), .over)
        // Kept but no longer in the App Store (refunded): the server's word.
        XCTAssertEqual(RelayLicense.phase(over, bought: false, unsent: true, now: now), .over)
    }

    func testTakenWithNoOneToAskIsBoughtWithoutAnError() async throws {
        let l = license()
        try await l.take("signed-transaction")
        XCTAssertEqual(l.phase, .licensed)
        XCTAssertFalse(l.shutOut)
        XCTAssertEqual(l.unsent, "signed-transaction")
        // The next launch: still bought, still waiting to be sent.
        let next = license()
        XCTAssertEqual(next.phase, .licensed)
        XCTAssertEqual(next.unsent, "signed-transaction")
        // Nothing to ask with: refresh keeps it.
        await next.refresh(now: true)
        XCTAssertEqual(next.unsent, "signed-transaction")
    }

    /// The App Review path: buy in the demo, nothing paired. StoreKit's test session sells it.
    func testBuyInTheDemoEndsBought() async throws {
        let session = try SKTestSession(configurationFileNamed: "Relay")
        session.disableDialogs = true
        session.clearTransactions()
        defer { session.clearTransactions() }
        let l = license()
        let bought = try await l.buy()
        XCTAssertTrue(bought)
        XCTAssertEqual(l.phase, .licensed)
        XCTAssertNotNil(l.unsent, "the purchase is not kept for the server")
        XCTAssertEqual(relayStandingText(l.phase), String(localized: "Bought"))
        // A reinstall (nothing kept): the App Store still has it.
        defaults.removePersistentDomain(forName: suite)
        let fresh = license()
        XCTAssertEqual(fresh.phase, .unknown)
        await fresh.checkEntitlement()
        XCTAssertEqual(fresh.phase, .licensed)
    }

    func testTheDemoSaysTheTrialHasNotStarted() {
        XCTAssertEqual(RelayLicenseSection.shown(.unknown, demo: true), .notStarted)
        XCTAssertEqual(RelayLicenseSection.shown(.licensed, demo: true), .licensed)
        XCTAssertEqual(RelayLicenseSection.shown(.unknown, demo: false), .unknown)
    }
}
