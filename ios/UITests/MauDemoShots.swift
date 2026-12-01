import XCTest

/// Screenshots of the demo screens for a design look (TEST_RUNNER_SHOT_DIR).
@MainActor
final class MauDemoShots: XCTestCase {
    private var app: XCUIApplication!
    private var dir = ""

    private func shot(_ name: String) {
        let png = XCUIScreen.main.screenshot().pngRepresentation
        try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
    }

    private func open(_ title: String) {
        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS %@", title)).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        row.tap()
        let chat = app.descendants(matching: .any).matching(identifier: "segment-chat").firstMatch
        if chat.waitForExistence(timeout: 3) { chat.tap() }
        sleep(1)
    }

    func testCloseDialog() throws {
        guard let d = ProcessInfo.processInfo.environment["SHOT_DIR"] else { throw XCTSkip("TEST_RUNNER_SHOT_DIR not set") }
        dir = d
        app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launch()
        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Relay reconnect'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        row.swipeLeft()
        sleep(1)
        shot("close-swiped")
        let close = app.buttons.matching(NSPredicate(format: "label IN {'Close', 'Закрыть'}")).firstMatch
        if !close.exists { print("BUTTONS:", app.buttons.allElementsBoundByIndex.map { $0.label }) }
        close.tap()
        sleep(1)
        shot("close-dialog")
    }

    func testOlder() throws {
        guard let d = ProcessInfo.processInfo.environment["SHOT_DIR"] else { throw XCTSkip("TEST_RUNNER_SHOT_DIR not set") }
        dir = d
        app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchArguments += ["-sessionsTab2", "spaces"]
        app.launch()
        sleep(2)
        app.swipeUp()
        app.swipeUp()
        sleep(1)
        let older = app.descendants(matching: .any).matching(identifier: "older").firstMatch
        XCTAssertTrue(older.waitForExistence(timeout: 5))
        shot("older-folded")
        older.tap()
        sleep(1)
        app.swipeUp()
        sleep(1)
        shot("older-open")
    }

    func testShots() throws {
        guard let d = ProcessInfo.processInfo.environment["SHOT_DIR"] ?? ProcessInfo.processInfo.environment["TEST_RUNNER_SHOT_DIR"] else {
            throw XCTSkip("TEST_RUNNER_SHOT_DIR not set")
        }
        dir = d
        app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launch()
        sleep(1)
        shot("01-list")

        open("Fix flaky login")
        shot("02-blocked-chat")
        let steps = app.descendants(matching: .any).matching(identifier: "steps").firstMatch
        if steps.waitForExistence(timeout: 3) {
            steps.tap()
            sleep(1)
            shot("03-steps-open")
            let failed = app.buttons.matching(NSPredicate(format: "label CONTAINS 'log-failed'")).firstMatch
            if failed.exists { failed.tap(); sleep(1); shot("04-step-output") }
        }
        app.swipeDown()
        sleep(1)
        shot("05-scrolled-up")
        app.navigationBars.buttons.firstMatch.tap()

        app.buttons["menu"].tap()
        let voice = app.buttons["Voice"].exists ? app.buttons["Voice"] : app.buttons["Голос"]
        if voice.waitForExistence(timeout: 3) {
            voice.tap()
            sleep(1)
            shot("08-voice-local")
            let engine = app.segmentedControls.firstMatch
            if engine.exists { engine.buttons.element(boundBy: 1).tap(); sleep(1); shot("09-voice-openrouter") }
            engine.buttons.element(boundBy: 0).tap()
            let done = app.buttons["Done"].exists ? app.buttons["Done"] : app.buttons["Готово"]
            done.tap()
            sleep(1)
        }

        open("Migrate settings")
        shot("06-working")
        app.buttons["stop"].tap()
        sleep(1)
        shot("07-stopping")
    }

    func testDictationShots() throws {
        guard let d = ProcessInfo.processInfo.environment["SHOT_DIR"] ?? ProcessInfo.processInfo.environment["TEST_RUNNER_SHOT_DIR"] else {
            throw XCTSkip("TEST_RUNNER_SHOT_DIR not set")
        }
        dir = d
        for phase in ["recording", "transcribing"] {
            app = XCUIApplication()
            app.launchEnvironment["MAU_DEMO"] = "1"
            app.launchEnvironment["MAU_DEMO_OPEN"] = "demo:2"
            app.launchEnvironment["MAU_DEMO_DICTATION"] = phase
            app.launch()
            sleep(2)
            shot("10-dictation-\(phase)")
            app.terminate()
        }
    }

    /// Scrolling checks on a long chat: in and out of a session, reading back, a new session.
    /// Run with the screen recorded; the app writes its scroll trace (MAU_TRACE).
    func testScrollWalk() throws {
        guard ProcessInfo.processInfo.environment["SCROLL_WALK"] != nil else { throw XCTSkip("TEST_RUNNER_SCROLL_WALK not set") }
        app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_LONG"] = "1"
        app.launchEnvironment["MAU_TRACE"] = "1"
        app.launch()
        func mark(_ s: String) { print("WALK \(Date().timeIntervalSince1970) \(s)") }
        func enter() {
            let row = app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Relay reconnect'")).firstMatch
            XCTAssertTrue(row.waitForExistence(timeout: 10))
            mark("enter"); row.tap(); sleep(3)
        }
        func back() { mark("back"); app.navigationBars.buttons.firstMatch.tap(); sleep(2) }
        sleep(2)
        enter(); back()
        enter()
        mark("read-up"); app.swipeDown(); sleep(1); app.swipeDown(); sleep(2)
        back()
        enter(); back()
        mark("new-session")
        app.buttons["new-session"].tap()
        let folder = app.descendants(matching: .any).matching(identifier: "folder-row").firstMatch
        XCTAssertTrue(folder.waitForExistence(timeout: 5)); folder.tap()
        mark("start"); app.buttons["start"].tap(); sleep(3)
        let field = app.textFields["composer"].exists ? app.textFields["composer"] : app.textViews["composer"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.tap(); field.typeText("First message in a new session")
        mark("send"); app.buttons["send"].tap(); sleep(5)
        mark("done")
    }
    /// A real chat (TEST_RUNNER_DEMO_ITEMS, the host's items as JSON), working: entered a few
    /// times while its news comes, with screenshots right after each entry (TEST_RUNNER_SHOT_DIR).
    func testRealChatWhileWorking() throws {
        let env = ProcessInfo.processInfo.environment
        guard let items = env["DEMO_ITEMS"], let d = env["SHOT_DIR"] else { throw XCTSkip("TEST_RUNNER_DEMO_ITEMS / SHOT_DIR not set") }
        dir = d
        app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_ITEMS"] = items
        if env["DEMO_BURST"] != nil { app.launchEnvironment["MAU_DEMO_ITEMS_BURST"] = "1" }
        if env["DEMO_RESET"] != nil { app.launchEnvironment["MAU_DEMO_ITEMS_RESET"] = "1" }
        if env["DEMO_FLIP"] != nil { app.launchEnvironment["MAU_DEMO_ITEMS_FLIP"] = "1" }
        app.launch()
        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Relay reconnect'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        for round in 1...3 {
            sleep(2)
            row.tap()
            for (i, ms) in [150, 400, 800, 1500, 3000].enumerated() {
                usleep(useconds_t(ms - ([0, 150, 400, 800, 1500][i])) * 1000)
                shot("r\(round)-\(ms)")
            }
            app.navigationBars.buttons.firstMatch.tap()
        }
    }
}
