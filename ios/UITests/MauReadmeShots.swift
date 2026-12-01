import XCTest

/// The phone's half of the README and App Store shots (scripts/readme-shots): against a debug
/// host that sees only a Herdr session of scripted demo agents. Takes its screenshots into
/// TEST_RUNNER_SHOT_DIR and hands over to the script through files in TEST_RUNNER_SYNC_DIR,
/// so the Mac's screen is captured at the same moments. TEST_RUNNER_SHOT_LANG=ru runs the app
/// in Russian.
@MainActor
final class MauReadmeShots: XCTestCase {
    private var app: XCUIApplication!
    private var dir = ""
    private var sync = ""

    private func shot(_ name: String) {
        let png = XCUIScreen.main.screenshot().pngRepresentation
        try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
    }

    /// Tells the script the phone got to `step`.
    private func mark(_ step: String) {
        FileManager.default.createFile(atPath: "\(sync)/\(step)", contents: Data())
    }

    /// Waits for the script to finish `step`.
    private func waitFor(_ step: String, _ seconds: Int) {
        for _ in 0..<(seconds * 2) where !FileManager.default.fileExists(atPath: "\(sync)/\(step)") {
            usleep(500_000)
        }
    }

    private func element(_ id: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    private func row(_ title: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS %@", title)).firstMatch
    }

    private func text(_ s: String) -> XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", s)).firstMatch
    }

    private var composer: XCUIElement {
        let types = [XCUIElement.ElementType.textField.rawValue, XCUIElement.ElementType.textView.rawValue]
        return app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'composer' AND elementType IN %@", types)).firstMatch
    }

    private func back() {
        app.navigationBars.buttons.firstMatch.tap()
        sleep(2)
    }

    func testStory() throws {
        let env = ProcessInfo.processInfo.environment
        guard let ticket = env["MAU_TICKET"], let d = env["SHOT_DIR"], let s = env["SYNC_DIR"] else {
            throw XCTSkip("TEST_RUNNER_MAU_TICKET, TEST_RUNNER_SHOT_DIR and TEST_RUNNER_SYNC_DIR are for scripts/readme-shots")
        }
        dir = d
        sync = s
        let prompt = env["SHOT_PROMPT"] ?? "Add pull-to-refresh to the inbox screen"
        let voice = env["SHOT_VOICE"] ?? "Nice. Now show a small Offline badge on drafts that haven't synced yet."
        func launch(ticket: String?) {
            app = XCUIApplication()
            if let ticket { app.launchEnvironment["MAU_TICKET"] = ticket }
            // A fresh install opens on the guide: these shots start at pairing.
            app.launchEnvironment["MAU_SHOW_GUIDE"] = "0"
            // No microphone here: a take "transcribes" to `voice` (Voice.swift, DEBUG).
            app.launchEnvironment["MAU_FAKE_DICTATION"] = "\(voice)|3"
            // The new session's first message, filled in without a keyboard over the sheet.
            app.launchEnvironment["MAU_DEMO_PROMPT"] = prompt
            let lang = env["SHOT_LANG"] == "ru" ? "ru" : "en"
            app.launchArguments += ["-AppleLanguages", "(\(lang))", "-AppleLocale", lang == "ru" ? "ru_RU" : "en_US"]
            app.launch()
        }
        addUIInterruptionMonitor(withDescription: "System alert") { alert in
            for label in ["Allow", "OK", "Allow While Using App", "Разрешить"] where alert.buttons[label].exists {
                alert.buttons[label].tap()
                return true
            }
            return false
        }

        // A fresh install: the pairing screen, then paired by the code the Mac shows.
        launch(ticket: nil)
        XCTAssertTrue(element("scan-qr").waitForExistence(timeout: 30), "no pairing screen")
        sleep(2)
        shot("00-pair")
        app.terminate()
        launch(ticket: ticket)

        // The list, by Herdr workspace.
        for title in ["Pricing page redesign", "Rate limiting for search", "Offline drafts"] {
            XCTAssertTrue(row(title).waitForExistence(timeout: 60), "no row \(title)")
        }
        let tabs = element("sessions-tab")
        if tabs.exists { tabs.buttons["tab-spaces"].tap() }
        sleep(4)
        shot("01-list")
        mark("list")

        // The question the agent on the laptop waits on, answered here.
        row("Pricing page redesign").tap()
        let yes = app.buttons["choice-1"]
        XCTAssertTrue(yes.waitForExistence(timeout: 30), "no choices")
        sleep(3)
        shot("02-question")
        mark("question")
        yes.tap()
        XCTAssertTrue(text("All 12 pricing tests pass").waitForExistence(timeout: 90), "the agent did not finish")
        sleep(3)
        shot("03-answered")
        mark("answered")
        back()

        // A reply by voice to the agent that is done.
        row("Offline drafts").tap()
        let mic = app.buttons["mic"]
        XCTAssertTrue(mic.waitForExistence(timeout: 15), "no microphone")
        sleep(2)
        mark("voice-start")
        mic.tap()
        XCTAssertTrue(element("recording").waitForExistence(timeout: 10), "not recording")
        sleep(4)
        shot("04-voice-recording")
        app.buttons["dictation-done"].tap()
        if app.buttons["transcribe-cancel"].waitForExistence(timeout: 2) { shot("05-voice-transcribing") }
        let said = String(voice.prefix(24))
        let field = composer
        // By default the text goes at once; with "wait for edits" it lands in the field.
        let inField = { (field.value as? String)?.contains(said) == true }
        let arrived = expectation(for: NSPredicate { _, _ in inField() || self.text(said).exists }, evaluatedWith: nil)
        wait(for: [arrived], timeout: 20)
        sleep(1)
        shot("06-voice-text")
        if inField() { app.buttons["send"].tap() }
        XCTAssertTrue(text("Offline badge; it goes away").waitForExistence(timeout: 60), "no reply to the voice message")
        sleep(2)
        shot("07-voice-sent")
        mark("voice")
        back()

        // A new agent, in a Herdr workspace picked here.
        mark("new-start")
        element("new-session").tap()
        let folder = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'folder-row' AND label CONTAINS 'mobile'")).firstMatch
        XCTAssertTrue(folder.waitForExistence(timeout: 15), "no mobile folder")
        folder.tap()
        let space = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'space' AND elementType != %d", XCUIElement.ElementType.key.rawValue)).firstMatch
        XCTAssertTrue(space.waitForExistence(timeout: 10), "no space picker")
        let mobile = app.buttons.matching(NSPredicate(format: "label == 'mobile'")).firstMatch
        for _ in 0..<3 where !mobile.exists {
            space.tap()
            _ = mobile.waitForExistence(timeout: 3)
        }
        XCTAssertTrue(mobile.exists, "mobile is not in the spaces")
        mobile.tap()
        sleep(2)
        shot("08-new-sheet")
        mark("sheet")
        app.buttons["start"].tap()
        XCTAssertTrue(app.buttons["start"].waitForNonExistence(timeout: 60), "the session did not start")
        XCTAssertTrue(text(String(prompt.prefix(20))).waitForExistence(timeout: 60), "the new chat does not show the message")
        sleep(10)
        shot("09-new-chat")
        mark("started")

        // The script looks at the laptop meanwhile; then the list once more.
        waitFor("laptop", 180)
        back()
        sleep(2)
        shot("10-list-after")
        mark("done")
    }
}
