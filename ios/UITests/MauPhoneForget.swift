import XCTest

/// Forgetting the primary host on the real iPhone (Debug build: the test hooks). The host is one
/// made for the test, never the owner's Mac: a `mau-host` with its own config folder and tmux
/// socket, given as FORGET_HOST_TICKET, launched as the only host (MAU_TICKET, under the test's
/// own identity, so the owner's Mac keeps knowing the phone). At the end the app is launched as
/// usual again and reconnects to the owner's Mac.
///
///   tmux -L mau-forgettest new-session -d -s fake "python3 scripts/fake-agent/claude"
///   MAU_CONFIG_DIR=/tmp/h MAU_TMUX_SOCKET=mau-forgettest MAU_NO_HERDR=1 mau-host &
///   CONFIG=Debug scripts/phone-test -b MauPhoneForget FORGET_HOST_TICKET="$(MAU_CONFIG_DIR=/tmp/h mau-host pair | grep -m1 '^mau1:')"
///
/// The code's secret is good for 3 minutes: make it right before the run (no `-b`, built before).
/// Afterwards `MAU_CONFIG_DIR=/tmp/h mau-host phones` lists no phone: the app asked it to forget
/// this one.
///
/// `testSwitchingHostsTellsTheOldOne` takes a second test host as SWITCH_HOST_TICKET (its own
/// config folder and tmux socket, e.g. /tmp/h2 and mau-switchtest), fresh too. The test sees the
/// new identity (the first host turns the phone away afterwards); that the first host was told
/// to forget the old one shows on the Mac: `MAU_CONFIG_DIR=/tmp/h mau-host phones` lists no phone.
@MainActor
final class MauPhoneForget: XCTestCase {
    private var app: XCUIApplication!
    private var shots = 0
    private let long: TimeInterval = 60

    override func setUp() async throws {
        continueAfterFailure = false
        guard let ticket = ProcessInfo.processInfo.environment["FORGET_HOST_TICKET"], !ticket.isEmpty else {
            throw XCTSkip("Set FORGET_HOST_TICKET")
        }
        app = XCUIApplication()
        app.launchEnvironment["MAU_TRACE"] = "1"
        app.launchEnvironment["MAU_TICKET"] = ticket
        app.launchEnvironment["MAU_TEST_CODE"] = ticket
        app.launch()
    }

    override func tearDown() async throws {
        // Back to the owner's own hosts (and the Mac's push key) for the next launch. Skipped
        // (no ticket): nothing was launched.
        guard let app else { return }
        app.terminate()
        app.launchEnvironment["MAU_TICKET"] = nil
        app.launchEnvironment["MAU_TEST_CODE"] = nil
        app.launchEnvironment["MAU_TEST_REPAIR"] = nil
        app.launch()
        sleep(5)
    }

    private func shot(_ name: String) {
        shots += 1
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = String(format: "%02d-%@", shots, name)
        a.lifetime = .keepAlways
        add(a)
    }

    private func element(_ id: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    private func tap(_ e: XCUIElement, _ what: String) {
        XCTAssertTrue(e.waitForExistence(timeout: 15), "no \(what)")
        e.tap()
    }

    /// Paired with the first host, the second one's code is taken as the new primary: it pairs
    /// under a new identity, and the first is asked to forget the old one. Launched with the first
    /// host again afterwards, the phone is turned away by it: before, the phone kept its identity,
    /// and the first host let it back in.
    func testSwitchingHostsTellsTheOldOne() throws {
        guard let second = ProcessInfo.processInfo.environment["SWITCH_HOST_TICKET"], !second.isEmpty else {
            throw XCTSkip("Set SWITCH_HOST_TICKET")
        }
        let first = app.launchEnvironment["MAU_TICKET"] ?? ""
        let rows = app.descendants(matching: .any).matching(identifier: "session-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: long), "the first host's session is not listed")
        let firstRow = rows.firstMatch.label
        // The pairing screen over the first host, as after "Scan again"; the link to it is up.
        app.terminate()
        app.launchEnvironment["MAU_TEST_REPAIR"] = "1"
        app.launchEnvironment["MAU_TEST_CODE"] = second
        app.launch()
        XCTAssertTrue(element("test-code").waitForExistence(timeout: 15), "no pairing screen over the first host")
        sleep(5)
        shot("repairing")
        tap(element("test-code"), "the second host's code")
        let secondRows = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label != %@", firstRow)).firstMatch
        XCTAssertTrue(secondRows.waitForExistence(timeout: long), "the second host's sessions are not listed")
        XCTAssertFalse(element("unpaired").exists, "the second host did not let the phone in")
        shot("switched")
        // Leave takes a moment to reach the first host.
        sleep(8)
        app.terminate()
        app.launchEnvironment["MAU_TEST_REPAIR"] = nil
        app.launchEnvironment["MAU_TEST_CODE"] = nil
        app.launchEnvironment["MAU_TICKET"] = first
        app.launch()
        XCTAssertTrue(element("unpaired").waitForExistence(timeout: long), "the first host still lets the phone in after the switch")
        shot("first-again")
    }

    /// Forget, then the host's old code (its secret spent when the phone paired): turned away.
    func testForgetRevokesThePhone() {
        let ticket = app.launchEnvironment["MAU_TICKET"] ?? ""
        let name = ticket.split(separator: "#").dropFirst().first.map(String.init) ?? "Host"
        let rows = app.descendants(matching: .any).matching(identifier: "session-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: long), "the test host's session is not listed")
        XCTAssertFalse(element("unpaired").exists, "the test host does not know the phone to begin with")
        shot("paired")
        tap(element("menu"), "menu")
        tap(element("menu-hosts"), "Computers in the menu")
        tap(app.buttons.matching(NSPredicate(format: "label == %@ AND identifier != 'host-chip'", name)).firstMatch, "\(name) in Hosts")
        shot("host-menu")
        tap(app.buttons["forget-host"].firstMatch, "Forget on \(name)'s page")
        tap(app.buttons.matching(identifier: "Forget").element(boundBy: 0), "the confirmation's Forget")
        XCTAssertTrue(element("scan-qr").waitForExistence(timeout: 10), "no pairing screen after Forget")
        shot("forgotten")
        tap(element("test-code"), "the test code")
        let refused = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "refused this iPhone")).firstMatch
        let turnedAway = refused.waitForExistence(timeout: long)
        shot("old-code")
        XCTAssertTrue(turnedAway, "the old code still lets the phone in after Forget")
        XCTAssertFalse(rows.firstMatch.exists, "the forgotten host's sessions came back with its old code")
    }
}
