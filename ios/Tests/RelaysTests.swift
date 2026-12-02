import XCTest
@testable import Mau

@MainActor
final class RelaysTests: XCTestCase {
    private let id = String(repeating: "c", count: 64)
    private let secret = String(repeating: "d", count: 32)

    func testOursIsListedUntilTakenOut() {
        let list = RelayList(account: nil)
        XCTAssertEqual(list.all.map(\.url), [defaultRelayUrl()])
        XCTAssertEqual(list.name(list.ours), String(localized: "Mau relay"))
        list.remove(list.ours)
        XCTAssertTrue(list.all.isEmpty)
        XCTAssertTrue(list.add(Relay(url: list.ours, token: nil)))
        XCTAssertEqual(list.all.map(\.url), [defaultRelayUrl()])
    }

    /// Our two relays are one row: the core looks for a host on ours on both, and a code that
    /// names the second is a code for ours.
    func testOurSecondRelayIsOurs() {
        let list = RelayList(account: nil)
        XCTAssertEqual(list.all.map(\.url), [defaultRelayUrl()])
        let plain = "mau1:\(id)-\(secret)"
        let second = Relay(url: "https://relay-ru.driftstatic.com/", token: nil)
        XCTAssertEqual(ticketWithRelay(ticket: plain, relay: second), plain)
        XCTAssertNil(ticketRelay(ticket: "\(plain)?relay=https%3A%2F%2Frelay-ru.driftstatic.com%2F"))
    }

    func testOurRelaysAreOneRowWhateverTheirList() {
        // The core's list (fetched, or the one built in): one row, by the address it always had.
        let ours = ourRelayUrls()
        XCTAssertFalse(ours.isEmpty)
        XCTAssertEqual(RelayList(account: nil).all.map(\.url), [defaultRelayUrl()])
        // A code names none of them.
        let plain = "mau1:\(id)-\(secret)"
        for url in ours {
            let named = "\(plain)?relay=\(url.addingPercentEncoding(withAllowedCharacters: .alphanumerics)!)"
            XCTAssertNil(ticketRelay(ticket: named), url)
        }
    }

    func testOwnRelaysAreKeptOnceByAddress() {
        let list = RelayList(account: nil)
        XCTAssertTrue(list.add(Relay(url: "relay.example.com:8443", token: " t1 ")))
        XCTAssertTrue(list.add(Relay(url: "https://relay.example.com:8443/", token: "t2")))
        XCTAssertFalse(list.add(Relay(url: "not a relay", token: nil)))
        XCTAssertEqual(list.own, [Relay(url: "https://relay.example.com:8443/", token: "t2")])
        XCTAssertEqual(list.name("https://relay.example.com:8443/"), "relay.example.com:8443")
        list.add(Relay(url: "http://10.0.0.2:3340", token: nil))
        XCTAssertEqual(list.all.map(\.url), [defaultRelayUrl(), "https://relay.example.com:8443/", "http://10.0.0.2:3340/"])
        list.remove("https://relay.example.com:8443/")
        XCTAssertEqual(list.own.map(\.url), ["http://10.0.0.2:3340/"])
    }

    /// A host's code with its relay: the pairing pattern takes all of it, the name stays after "#".
    func testACodeWithARelayIsOneTicket() throws {
        let plain = "mau1:\(id)-\(secret)"
        let ticket = try XCTUnwrap(ticketWithRelay(ticket: plain, relay: Relay(url: "relay.example.com", token: "a&b")))
        XCTAssertEqual(ticketRelay(ticket: ticket), Relay(url: "https://relay.example.com/", token: "a&b"))
        let scanned = "\(ticket)#my-server"
        XCTAssertEqual(scanned.firstMatch(of: AppModel.ticketPattern).map { String($0.output) }, ticket)
        XCTAssertEqual(MacStorage.mac(of: ticket), String(id.prefix(16)))
        XCTAssertEqual(ticketWithRelay(ticket: ticket, relay: nil), plain)
    }

    /// A kept code has no token: it is in the keychain, and comes back for the link.
    func testAKeptCodeHoldsNoToken() throws {
        let saved = TicketTokens.account
        TicketTokens.account = nil
        defer { TicketTokens.account = saved }
        let plain = "mau1:\(id)-\(secret)"
        let ticket = try XCTUnwrap(ticketWithRelay(ticket: plain, relay: Relay(url: "relay.example.com", token: "s3cret")))
        let kept = try XCTUnwrap(TicketTokens.stripped(ticket))
        XCTAssertFalse(kept.contains("s3cret"))
        XCTAssertEqual(ticketRelay(ticket: kept), Relay(url: "https://relay.example.com/", token: nil))
        XCTAssertEqual(try TicketTokens.completed(kept), ticket)
        // Ours and token-less relays are kept as they are.
        XCTAssertEqual(TicketTokens.stripped(plain), plain)
        XCTAssertEqual(try TicketTokens.completed(plain), plain)
        // The host forgotten: its relay's token goes.
        TicketTokens.prune(keeping: [kept])
        XCTAssertEqual(try TicketTokens.completed(kept), ticket)
        TicketTokens.prune(keeping: [plain])
        XCTAssertEqual(try TicketTokens.completed(kept), kept)
    }
}
