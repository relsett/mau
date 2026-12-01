import XCTest

/// The App Store screenshots, from the demo (MAU_DEMO=1). Each test opens one screen and saves
/// it as a PNG into TEST_RUNNER_SHOT_DIR (on the simulator, a folder on the Mac);
/// TEST_RUNNER_SHOT_LANG=ru takes them in Russian. Without the folder they are skipped.
/// Take them on the 6.9" simulator (1320×2868) with its status bar set to 9:41.
@MainActor
final class MauStoreShots: XCTestCase {
    private var app: XCUIApplication!
    private var dir = ""

    override func setUp() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let d = env["SHOT_DIR"] ?? env["TEST_RUNNER_SHOT_DIR"] else { throw XCTSkip("TEST_RUNNER_SHOT_DIR not set") }
        dir = d
        try FileManager.default.createDirectory(atPath: d, withIntermediateDirectories: true)
        continueAfterFailure = false
    }

    /// The demo, opened at `open` (a session id) when given, in the language asked for.
    private func launch(open: String? = nil, _ extra: [String: String] = [:]) {
        app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        // The messages' times go with the status bar's 9:41.
        app.launchEnvironment["MAU_DEMO_CLOCK"] = "9:38"
        if let open { app.launchEnvironment["MAU_DEMO_OPEN"] = open }
        for (k, v) in extra { app.launchEnvironment[k] = v }
        let env = ProcessInfo.processInfo.environment
        if let lang = env["SHOT_LANG"] ?? env["TEST_RUNNER_SHOT_LANG"], !lang.isEmpty {
            app.launchArguments += ["-AppleLanguages", "(\(lang))", "-AppleLocale", lang == "ru" ? "ru_RU" : "en_US"]
        }
        app.launch()
    }

    private func shot(_ name: String) {
        let png = XCUIScreen.main.screenshot().pngRepresentation
        XCTAssertNoThrow(try png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png")), "\(name) not saved")
    }

    /// Every agent and every state: waiting for you, done with news, working.
    func test01List() {
        launch()
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "session-row").firstMatch.waitForExistence(timeout: 10))
        sleep(2)
        shot("01-list")
    }

    /// Claude asks before an edit: the diff and the answers.
    func test02Question() {
        launch(open: "demo:1")
        XCTAssertTrue(app.buttons["choice-1"].waitForExistence(timeout: 10))
        sleep(2)
        shot("02-question")
    }

    /// The agent's questions as a form.
    func test03Form() {
        launch(open: "demo:1", ["MAU_DEMO_FORM": "1"])
        XCTAssertTrue(app.descendants(matching: .any)["form-question"].waitForExistence(timeout: 10), "no form")
        sleep(2)
        shot("03-form")
    }

    /// What Oh My Pi changed, as diffs.
    func test04Changes() {
        launch(open: "demo:11")
        let changes = app.buttons["changes"]
        XCTAssertTrue(changes.waitForExistence(timeout: 10))
        sleep(1)
        changes.tap()
        sleep(2)
        shot("04-changes")
    }

    /// Codex at work: its steps, its plan, what runs in the background.
    func test05Working() {
        launch(open: "demo:2")
        let plan = app.buttons["plan"]
        XCTAssertTrue(plan.waitForExistence(timeout: 10))
        sleep(1)
        plan.tap()
        sleep(2)
        shot("05-working")
    }

    /// Dictating the next message to Oh My Pi, done.
    func test06Dictation() {
        launch(open: "demo:11", ["MAU_DEMO_DICTATION": "recording"])
        XCTAssertTrue(app.descendants(matching: .any)["recording"].waitForExistence(timeout: 10), "not recording")
        sleep(2)
        shot("06-dictation")
    }

    /// Relays: our relay for good with its price, or a relay of one's own for free (also the
    /// in-app purchase's review screenshot).
    func test07Relays() {
        launch(["MAU_DEMO_LICENSE": "trial", "MAU_DEMO_PRICE": "9.99"])
        XCTAssertTrue(app.buttons["menu"].waitForExistence(timeout: 10))
        app.buttons["menu"].tap()
        app.buttons["menu-relays"].tap()
        XCTAssertTrue(app.buttons["relay-buy"].waitForExistence(timeout: 5))
        sleep(2)
        shot("07-relays")
    }
}
