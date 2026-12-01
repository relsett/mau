import XCTest

/// Moving a host to another relay, on the real iPhone (Debug build: the test hooks). The host is
/// one made for the test, never the user's: a `mau-host` with its own config folder and tmux
/// socket, given as RELAY_HOST_TICKET; RELAY_LOCAL is an `iroh-relay` on the Mac's network.
///
///   MAU_CONFIG_DIR=/tmp/h MAU_TMUX_SOCKET=mau-relaytest MAU_NO_HERDR=1 mau-host &
///   CONFIG=Debug scripts/phone-test -b MauPhoneRelay RELAY_HOST_TICKET="$(… mau-host pair)" \
///       RELAY_LOCAL=http://<the Mac's address>:<port>
@MainActor
final class MauPhoneRelay: XCTestCase {
    private var app: XCUIApplication!
    private var shots = 0
    private let hostName = "relay-test"

    override func setUp() async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        guard let ticket = env["RELAY_HOST_TICKET"], !ticket.isEmpty, env["RELAY_LOCAL"] != nil else {
            throw XCTSkip("Set RELAY_HOST_TICKET and RELAY_LOCAL")
        }
        app = XCUIApplication()
        app.launchEnvironment["MAU_TRACE"] = "1"
        app.launchEnvironment["MAU_TICKET2"] = ticket
        app.launchEnvironment["MAU_TICKET2_NAME"] = hostName
        app.launch()
    }

    private func shot(_ s: String) {
        shots += 1
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = String(format: "%02d-%@", shots, s)
        a.lifetime = .keepAlways
        add(a)
    }

    private func element(_ id: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    private func relayRow(_ s: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'relay-row' AND label CONTAINS %@", s)).firstMatch
    }

    /// The test host's 16 hex digits, as the relay screen names its picker.
    private var hostID: String {
        String((ProcessInfo.processInfo.environment["RELAY_HOST_TICKET"] ?? "").dropFirst(5).prefix(16))
    }

    /// The picker of the test host's relay, showing `relay`.
    private func picker(showing relay: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "identifier == %@ AND label CONTAINS %@", "relay-picker-\(hostID)", relay)).firstMatch
    }

    /// Picks `relay` for the test host and confirms the move.
    private func move(to relay: String, from current: String) {
        let row = picker(showing: current)
        XCTAssertTrue(row.waitForExistence(timeout: 30), "the test host is not on \(current)")
        row.tap()
        let choice = app.buttons.matching(NSPredicate(format: "label CONTAINS %@ AND NOT (identifier BEGINSWITH 'relay-picker-')", relay)).firstMatch
        XCTAssertTrue(choice.waitForExistence(timeout: 5), "no \(relay) to pick")
        choice.tap()
        let confirm = app.buttons["Move"].exists ? app.buttons["Move"] : app.buttons["Перенести"]
        XCTAssertTrue(confirm.waitForExistence(timeout: 5), "no confirmation")
        shot("confirm-\(relay)")
        confirm.tap()
    }

    /// Moves the test host to the Mac's relay and back to ours; the phone follows it each time.
    func testMoveAHost() throws {
        let local = try XCTUnwrap(ProcessInfo.processInfo.environment["RELAY_LOCAL"])
        let host = try XCTUnwrap(URL(string: local)?.host())
        let menu = element("menu")
        XCTAssertTrue(menu.waitForExistence(timeout: 30), "no menu")
        // Connected to the test host first.
        let chip = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'host-chip' AND label CONTAINS %@", hostName)).firstMatch
        XCTAssertTrue(chip.waitForExistence(timeout: 30), "the test host is not listed")
        menu.tap()
        element("menu-relays").tap()
        XCTAssertTrue(relayRow("Mau").waitForExistence(timeout: 5), "no relays")

        // The Mac's relay into the list, checked from the phone.
        if !relayRow(host).exists {
            element("add-relay").tap()
            let url = element("relay-url")
            XCTAssertTrue(url.waitForExistence(timeout: 5))
            url.tap()
            url.typeText(local)
            element("relay-add").tap()
            XCTAssertTrue(url.waitForNonExistence(timeout: 20), "the Mac's relay was not added")
        }
        XCTAssertTrue(relayRow(host).waitForExistence(timeout: 5))

        // Wait until the phone reaches the test host: a move needs it.
        sleep(5)
        move(to: host, from: "Mau")
        XCTAssertTrue(picker(showing: host).waitForExistence(timeout: 40), "the host did not move to \(host)")
        shot("moved-to-local")

        move(to: "Mau", from: host)
        XCTAssertTrue(picker(showing: "Mau").waitForExistence(timeout: 60), "the host did not come back to ours")
        shot("moved-back")

        // The Mac's relay out of the list again.
        relayRow(host).swipeLeft()
        let delete = app.buttons["Delete"].exists ? app.buttons["Delete"] : app.buttons["Удалить"]
        if delete.waitForExistence(timeout: 3) { delete.tap() }
        XCTAssertTrue(relayRow(host).waitForNonExistence(timeout: 5))
    }
}
