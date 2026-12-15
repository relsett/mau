import XCTest

/// Several computers on the real iPhone (Debug build: the test hooks): the paired Mac plus a
/// Linux server given as SERVER_TICKET (`mau-host pair` there, with its "#name"). The server
/// must run a Claude session made for the test in SERVER_FOLDER (default mau-test): the test
/// writes to that one only, and only reads the Mac's.
///
///   CONFIG=Debug scripts/phone-test -b MauPhoneHosts SERVER_TICKET='mau1:…#my-server'
@MainActor
final class MauPhoneHosts: XCTestCase {
    private var app: XCUIApplication!
    private let long: TimeInterval = 60
    private var shots = 0

    override func setUp() async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        guard let ticket = env["SERVER_TICKET"], !ticket.isEmpty else { throw XCTSkip("Set SERVER_TICKET") }
        app = XCUIApplication()
        app.launchEnvironment["MAU_TRACE"] = "1"
        app.launchEnvironment["MAU_TICKET2"] = ticket
        // The name after "#" in the code, as the app would take it from a scan.
        app.launchEnvironment["MAU_TICKET2_NAME"] = ticket.split(separator: "#").dropFirst().first.map(String.init) ?? "Server"
        app.launch()
    }

    private func shot(_ name: String) {
        shots += 1
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = String(format: "%02d-%@", shots, name)
        a.lifetime = .keepAlways
        add(a)
    }

    private func text(containing s: String) -> XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", s)).firstMatch
    }

    private var composer: XCUIElement {
        let types = [XCUIElement.ElementType.textField.rawValue, XCUIElement.ElementType.textView.rawValue]
        return app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'composer' AND elementType IN %@", types)).firstMatch
    }

    /// Leaves the server paired: forgetting it would forget the owner's own pairing too (this
    /// app's data is the owner's). Forgetting is in the simulator's test40.
    func testServerSessionNextToTheMacs() {
        let env = ProcessInfo.processInfo.environment
        let name = app.launchEnvironment["MAU_TICKET2_NAME"] ?? "Server"
        let folder = env["SERVER_FOLDER"] ?? "mau-test"
        // The Mac's sessions are listed as before.
        let rows = app.descendants(matching: .any).matching(identifier: "session-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: long), "no sessions listed")
        shot("list")
        // New Session offers the computers.
        XCTAssertTrue(app.buttons["new-session"].waitForExistence(timeout: 10), "no New Session button")
        app.buttons["new-session"].tap()
        let computer = app.descendants(matching: .any).matching(identifier: "host").firstMatch
        XCTAssertTrue(computer.waitForExistence(timeout: 15), "New Session does not offer the computers")
        computer.tap()
        let option = app.buttons[name].firstMatch
        XCTAssertTrue(option.waitForExistence(timeout: 5), "\(name) is not among the computers")
        option.tap()
        // Its folders, not the Mac's.
        let folders = app.descendants(matching: .any).matching(identifier: "folder").firstMatch
        XCTAssertTrue(folders.waitForExistence(timeout: long), "no Folder row")
        folders.tap()
        let serverFolder = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'folder-row' AND label CONTAINS %@", folder)).firstMatch
        let listed = serverFolder.waitForExistence(timeout: long)
        shot("new-session")
        XCTAssertTrue(listed, "the server's folders are not offered")
        app.navigationBars.buttons.firstMatch.tap()
        app.buttons["Cancel"].firstMatch.tap()
        // The server's session is in the same list: found by its folder (only the server has
        // /home/agent), and its card says the server's name.
        let search = app.searchFields.firstMatch
        if !search.exists { app.swipeDown() }
        XCTAssertTrue(search.waitForExistence(timeout: 10), "no search field")
        search.tap()
        search.typeText("agent/work/\(folder)")
        // Under the server's name: a header by space, or the place on its card in Recent.
        let marked = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", "\(name) · \(folder)")).firstMatch
        let found = marked.waitForExistence(timeout: long)
        shot("search")
        XCTAssertTrue(found, "the server's session is not listed under \(name)")
        let row = rows.firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 5), "no row for the server's session")
        row.tap()
        XCTAssertTrue(composer.waitForExistence(timeout: 15), "the server's session did not open")
        let token = "pong-\(UUID().uuidString.prefix(6).lowercased())"
        composer.tap()
        composer.typeText("Reply with exactly this word and nothing else: \(token)")
        app.buttons["send"].tap()
        // The agent's answer comes back from the server, in the chat.
        let answered = expectation(for: NSPredicate { _, _ in
            self.app.staticTexts.matching(NSPredicate(format: "label == %@", token)).count > 0
        }, evaluatedWith: nil)
        wait(for: [answered], timeout: 120)
        shot("server-chat")
        app.navigationBars.buttons.firstMatch.tap()
    }

    /// Adding the server by pasting its code, as you would: the sheet says it is connecting,
    /// then that it is in; "Show sessions" leaves only the server's in the list; the menu
    /// lists the Mac and the server. A server already added is paired again the same way.
    func testAddHostByPaste() {
        let env = ProcessInfo.processInfo.environment
        let ticket = env["SERVER_TICKET"] ?? ""
        let name = app.launchEnvironment["MAU_TICKET2_NAME"] ?? "Server"
        app.terminate()
        app.launchEnvironment["MAU_TICKET2"] = nil
        app.launchEnvironment["MAU_TEST_CODE"] = ticket
        app.launch()
        func tap(_ e: XCUIElement, _ what: String) {
            XCTAssertTrue(e.waitForExistence(timeout: 15), "no \(what)")
            e.tap()
        }
        let rows = app.descendants(matching: .any).matching(identifier: "session-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: long), "no sessions listed")
        shot("before")
        openHosts()
        shot("hosts-menu")
        tap(app.buttons["add-host"].firstMatch, "Add computer")
        shot("add-host")
        XCTAssertTrue(app.buttons["scan-qr"].exists, "no Scan QR code on the sheet")
        tap(app.buttons["test-code"], "the test code (as if pasted)")
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let done = app.buttons["Show sessions"].firstMatch
        let deadline = Date().addingTimeInterval(long)
        while Date() < deadline, !done.exists {
            for allow in [springboard.buttons["Allow Paste"], app.buttons["Allow Paste"]] where allow.exists { allow.tap() }
            usleep(300_000)
        }
        shot("connected")
        XCTAssertTrue(done.exists, "no word that \(name) is in")
        done.tap()
        // Only the server's sessions: its group, none of the Mac's.
        let group = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", "\(name) · ")).firstMatch
        XCTAssertTrue(group.waitForExistence(timeout: long), "the server's sessions are not shown")
        shot("server-only")
        let all = app.buttons.matching(NSPredicate(format: "identifier == 'host-chip' AND label CONTAINS %@", "All computers")).firstMatch
        tap(all, "All computers above the list")
        shot("all-hosts")
        openHosts()
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "label == %@ AND identifier != 'host-chip'", name)).firstMatch
            .waitForExistence(timeout: 5), "the menu does not list \(name)")
        shot("hosts-menu-after")
    }

    /// Settings → Hosts. A tap made while the sheet still opens is sometimes lost.
    private func openHosts() {
        let menu = app.descendants(matching: .any).matching(identifier: "menu").firstMatch
        XCTAssertTrue(menu.waitForExistence(timeout: 15), "no menu")
        menu.tap()
        let hosts = app.buttons["menu-hosts"].firstMatch
        XCTAssertTrue(hosts.waitForExistence(timeout: 5), "no Hosts in the menu")
        for _ in 0..<3 where !app.buttons["add-host"].exists {
            usleep(400_000)
            hosts.tap()
            _ = app.buttons["add-host"].waitForExistence(timeout: 2)
        }
    }
}
