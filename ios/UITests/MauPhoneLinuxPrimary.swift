import XCTest

/// A Linux server as the only host, on the real iPhone (Debug build): the app as someone without
/// a Mac has it. SERVER_TICKET: a fresh `mau-host pair` there, with its "#name" (the test pairs
/// under an identity of its own, `phone-key.test`); the server runs a Claude session made for
/// the test in SERVER_FOLDER (default mau-test), the only one written to.
/// At the end the app is launched as usual again, so it reconnects to the owner's Mac.
///
///   CONFIG=Debug scripts/phone-test -b MauPhoneLinuxPrimary SERVER_TICKET='mau1:…#my-server'
@MainActor
final class MauPhoneLinuxPrimary: XCTestCase {
    private var app: XCUIApplication!
    private let long: TimeInterval = 60
    private var shots = 0

    override func setUp() async throws {
        continueAfterFailure = false
        guard let ticket = ProcessInfo.processInfo.environment["SERVER_TICKET"], !ticket.isEmpty else { throw XCTSkip("Set SERVER_TICKET") }
        app = XCUIApplication()
        app.launchEnvironment["MAU_TRACE"] = "1"
        app.launchEnvironment["MAU_TICKET"] = ticket
        app.launch()
    }

    override func tearDown() async throws {
        // Back to the owner's own hosts (and the Mac's push key) for the next launch.
        app.terminate()
        app.launchEnvironment["MAU_TICKET"] = nil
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

    private func tap(_ e: XCUIElement, _ what: String) {
        XCTAssertTrue(e.waitForExistence(timeout: 15), "no \(what)")
        e.tap()
    }

    func testLinuxAsTheOnlyHost() {
        let env = ProcessInfo.processInfo.environment
        let ticket = env["SERVER_TICKET"] ?? ""
        let name = ticket.split(separator: "#").dropFirst().first.map(String.init) ?? "Host"
        let folder = env["SERVER_FOLDER"] ?? "mau-test"
        // The server's session, as the primary's: its folder as the group, no host in front.
        let rows = app.descendants(matching: .any).matching(identifier: "session-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: long), "no sessions listed")
        // Its folder: a group header (Spaces) or the place on its card (Recent).
        let group = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", folder)).firstMatch
        let found = group.waitForExistence(timeout: 10)
        shot("list")
        XCTAssertTrue(found, "nothing in \(folder)")
        XCTAssertFalse(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", "\(name) · ")).firstMatch.exists,
                       "the only host's sessions carry its name in front")
        XCTAssertFalse(app.descendants(matching: .any).matching(identifier: "host-chip").firstMatch.exists, "a host row with one host")
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Mac'")).firstMatch.exists, "the list says Mac")
        // Settings → Hosts: this host by its name, and Add host.
        tap(app.descendants(matching: .any).matching(identifier: "menu").firstMatch, "menu")
        let hosts = app.buttons["menu-hosts"].firstMatch
        tap(hosts, "Computers")
        for _ in 0..<3 where !app.buttons["add-host"].exists { usleep(400_000); hosts.tap(); _ = app.buttons["add-host"].waitForExistence(timeout: 2) }
        XCTAssertTrue(app.buttons[name].firstMatch.exists, "the menu does not list \(name)")
        shot("hosts-menu")
        app.buttons["Done"].firstMatch.tap()
        // New Session: no host to pick, the server's folders.
        tap(app.buttons["new-session"], "New session")
        XCTAssertFalse(app.descendants(matching: .any).matching(identifier: "host").firstMatch.exists, "a host picker with one host")
        let folders = app.descendants(matching: .any).matching(identifier: "folder").firstMatch
        XCTAssertTrue(folders.waitForExistence(timeout: long), "no Folder row")
        folders.tap()
        let serverFolder = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'folder-row' AND label CONTAINS %@", folder)).firstMatch
        XCTAssertTrue(serverFolder.waitForExistence(timeout: long), "the server's folders are not offered")
        shot("new-session")
        app.navigationBars.buttons.firstMatch.tap()
        app.buttons["Cancel"].firstMatch.tap()
        // A message to its Claude, and the answer.
        let row = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'session-row'")).firstMatch
        tap(row, "the server's session")
        let types = [XCUIElement.ElementType.textField.rawValue, XCUIElement.ElementType.textView.rawValue]
        let composer = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'composer' AND elementType IN %@", types)).firstMatch
        tap(composer, "composer")
        let token = "pong-\(UUID().uuidString.prefix(6).lowercased())"
        composer.typeText("Reply with exactly this word and nothing else: \(token)")
        app.buttons["send"].tap()
        let answered = expectation(for: NSPredicate { _, _ in
            self.app.staticTexts.matching(NSPredicate(format: "label == %@", token)).count > 0
        }, evaluatedWith: nil)
        wait(for: [answered], timeout: 120)
        shot("chat")
    }
}
