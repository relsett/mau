import XCTest

/// Exploratory walk against the real host on this Mac: opens the real sessions read-only and
/// saves screenshots to TEST_RUNNER_SHOT_DIR. Sends only to a tmux session titled
/// "Fake session" (scripts/fake-agent/claude) if one exists.
@MainActor
final class MauLiveTests: XCTestCase {
    private var app: XCUIApplication!
    private var dir = ""
    private var n = 0

    override func setUp() async throws {
        continueAfterFailure = true
        let env = ProcessInfo.processInfo.environment
        guard let ticket = env["MAU_TICKET"] ?? env["TEST_RUNNER_MAU_TICKET"], !ticket.isEmpty,
              let shots = env["SHOT_DIR"] ?? env["TEST_RUNNER_SHOT_DIR"] else {
            throw XCTSkip("Set TEST_RUNNER_MAU_TICKET and TEST_RUNNER_SHOT_DIR")
        }
        dir = shots
        app = XCUIApplication()
        app.launchEnvironment["MAU_TICKET"] = ticket
        addUIInterruptionMonitor(withDescription: "System alert") { alert in
            for label in ["Allow", "OK", "Allow While Using App"] where alert.buttons[label].exists {
                alert.buttons[label].tap()
                return true
            }
            return false
        }
        app.launch()
    }

    private func shot(_ name: String) {
        n += 1
        let png = XCUIScreen.main.screenshot().pngRepresentation
        try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent(String(format: "%02d-%@.png", n, name)))
    }

    private var rows: XCUIElementQuery {
        app.descendants(matching: .any).matching(identifier: "session-row")
    }

    private func back() {
        let b = app.navigationBars.buttons.element(boundBy: 0)
        if b.exists { b.tap() }
        _ = rows.firstMatch.waitForExistence(timeout: 10)
    }

    private func walk(row: XCUIElement, tag: String) {
        let started = Date()
        row.tap()
        let content = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'steps' OR identifier == 'working'")).firstMatch
        _ = content.waitForExistence(timeout: 20)
        print("OPEN \(tag): \(String(format: "%.2f", Date().timeIntervalSince(started))) s")
        let chat = app.descendants(matching: .any).matching(identifier: "segment-chat").firstMatch
        if chat.waitForExistence(timeout: 3) { chat.tap() }
        sleep(3)
        shot("\(tag)-chat")
        app.swipeDown()
        app.swipeDown()
        sleep(1)
        shot("\(tag)-chat-scrolled")
        let term = app.descendants(matching: .any).matching(identifier: "segment-terminal").firstMatch
        if term.waitForExistence(timeout: 3) {
            term.tap()
            sleep(2)
            shot("\(tag)-terminal")
            let view = app.descendants(matching: .any).matching(identifier: "terminal").firstMatch
            for _ in 0..<25 { view.swipeDown(velocity: .fast) }
            sleep(1)
            shot("\(tag)-terminal-top")
        }
        back()
    }

    func testWalk() {
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 30), "no sessions")
        sleep(2)
        shot("list")
        app.swipeUp()
        sleep(1)
        shot("list-scrolled")
        app.swipeDown()
        app.swipeDown()

        let labels = (0..<min(rows.count, 2)).map { rows.element(boundBy: $0).label }
        print("ROWS: \(labels)")
        for (i, label) in labels.enumerated() {
            let row = rows.matching(NSPredicate(format: "label == %@", label)).firstMatch
            guard row.waitForExistence(timeout: 5) else { continue }
            walk(row: row, tag: "s\(i)")
        }

        // Interaction only with the fake agent.
        let fake = rows.matching(NSPredicate(format: "label CONTAINS 'Fake session'")).firstMatch
        for _ in 0..<40 where !(fake.exists && fake.isHittable) { app.swipeUp() }
        shot("list-bottom")
        print("VISIBLE: \((0..<rows.count).map { rows.element(boundBy: $0).label })")
        if fake.waitForExistence(timeout: 5) {
            fake.tap()
            let field = app.descendants(matching: .any).matching(identifier: "composer").firstMatch
            XCTAssertTrue(field.waitForExistence(timeout: 10))
            field.tap()
            field.typeText("hello from the phone")
            shot("fake-typing")
            app.buttons["send"].tap()
            sleep(2)
            shot("fake-sent-chat")
            app.descendants(matching: .any).matching(identifier: "segment-terminal").firstMatch.tap()
            sleep(1)
            shot("fake-sent-terminal")
            field.tap()
            field.typeText("ask")
            app.buttons["send"].tap()
            let yes = app.buttons["choice-1"]
            XCTAssertTrue(yes.waitForExistence(timeout: 20), "no choices")
            shot("fake-choices")
            yes.tap()
            sleep(2)
            shot("fake-answered")
            app.descendants(matching: .any).matching(identifier: "segment-chat").firstMatch.tap()
            sleep(1)
            shot("fake-answered-chat")
            back()
        }

        let plus = app.buttons["new-session"]
        if plus.waitForExistence(timeout: 5) {
            plus.tap()
            sleep(3)
            shot("new-session")
            app.buttons["Cancel"].firstMatch.tap()
        }
        let menu = app.buttons["menu"]
        if menu.waitForExistence(timeout: 3) {
            menu.tap()
            sleep(1)
            shot("menu")
        }
    }

    /// Voice settings → Download: the model comes through the Mac, with progress, then ready.
    func testVoiceDownload() {
        let menu = app.buttons["menu"]
        XCTAssertTrue(menu.waitForExistence(timeout: 30))
        menu.tap()
        let voice = app.buttons["Voice"].exists ? app.buttons["Voice"] : app.buttons["Голос"]
        XCTAssertTrue(voice.waitForExistence(timeout: 5))
        voice.tap()
        let engine = app.segmentedControls.firstMatch
        if engine.waitForExistence(timeout: 5) { engine.buttons.element(boundBy: 0).tap() }
        let download = app.buttons["voice-download"]
        if download.waitForExistence(timeout: 5) { download.tap() }
        var n = 0
        let deadline = Date().addingTimeInterval(600)
        while Date() < deadline {
            n += 1
            shot("voice-\(n)")
            if app.images["checkmark"].exists || app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Ready' OR label BEGINSWITH 'Готово'")).firstMatch.exists { break }
            if app.descendants(matching: .any)["voice-error"].exists { XCTFail("download failed"); break }
            sleep(n < 6 ? 2 : 20)
        }
        shot("voice-final")
    }

    /// A new Claude session started from the phone in the folder named by
    /// TEST_RUNNER_NEW_FOLDER: screenshots while its first message and reply come in, then
    /// closes it.
    func testNewSessionFirstMessage() throws {
        let env = ProcessInfo.processInfo.environment
        guard let folder = env["NEW_FOLDER"] ?? env["TEST_RUNNER_NEW_FOLDER"] else { throw XCTSkip("Set TEST_RUNNER_NEW_FOLDER") }
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 30), "no sessions")
        app.buttons["new-session"].tap()
        let folders = app.descendants(matching: .any).matching(identifier: "folder").firstMatch
        XCTAssertTrue(folders.waitForExistence(timeout: 20), "no Folder row")
        folders.tap()
        let row = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'folder-row' AND label CONTAINS %@", folder)).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 20), "no folder \(folder)")
        row.tap()
        app.buttons["start"].tap()
        // The first message is typed in the session, like any other.
        let field = app.descendants(matching: .any).matching(identifier: "composer").firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 30), "the new session did not open")
        field.tap()
        field.typeText("Ответь одним словом: привет")
        app.buttons["send"].tap()
        let started = Date()
        for i in 0..<10 {
            sleep(3)
            shot("new-\(i)")
            print("NEW \(i): \(Int(Date().timeIntervalSince(started))) s, first message shown: \(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Ответь одним словом'")).firstMatch.exists)")
        }
    }
}

