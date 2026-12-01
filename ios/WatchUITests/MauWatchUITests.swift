import XCTest

/// The watch app's screens against the demo phone (`MAU_DEMO_PHONE`, Debug only): no iPhone,
/// no Mac. Each screen worth looking at is kept as a screenshot in the result
/// (`scripts/test-watch` puts them in build/watch/shots).
///
/// Run: scripts/test-watch [<test>]
@MainActor
final class MauWatchUITests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() async throws {
        continueAfterFailure = false
    }

    private func launch(_ scene: String, open: String? = nil) {
        app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO_PHONE"] = scene
        if let open { app.launchEnvironment["MAU_DEMO_OPEN"] = open }
        app.launch()
    }

    private func shot(_ name: String) {
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }

    private func text(_ s: String) -> XCUIElement {
        app.staticTexts[s].firstMatch
    }

    private var statusLine: XCUIElement { app.descendants(matching: .any)["status-line"].firstMatch }

    private func waitGone(_ e: XCUIElement, _ timeout: TimeInterval) -> Bool {
        let gone = expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: e)
        return XCTWaiter.wait(for: [gone], timeout: timeout) == .completed
    }

    // MARK: The list

    /// The phone puts the waiting ones first (`WatchLinkTests`); the watch shows them as they come.
    func testA_sessions() {
        launch("fine")
        XCTAssertTrue(text("Deploy the fix").waitForExistence(timeout: 10))
        XCTAssertTrue(text("Refactor the parser").exists)
        XCTAssertFalse(statusLine.exists, "all is well: no line about the phone")
        shot("list")
    }

    func testB_phoneAwaySaysSoAfterTwoMisses() {
        launch("away")
        XCTAssertTrue(statusLine.waitForExistence(timeout: 5))
        XCTAssertTrue(statusLine.label.contains("Connecting to iPhone"), statusLine.label)
        shot("connecting")
        // The second miss comes with the next look, 10 s on.
        let away = expectation(for: NSPredicate(format: "label CONTAINS 'not reachable'"), evaluatedWith: statusLine)
        wait(for: [away], timeout: 20)
        shot("phone-away")
    }

    func testC_noMacSaysHowToPair() {
        launch("unpaired")
        XCTAssertTrue(statusLine.waitForExistence(timeout: 10))
        let pair = expectation(for: NSPredicate(format: "label CONTAINS 'Pair iPhone'"), evaluatedWith: statusLine)
        wait(for: [pair], timeout: 5)
        XCTAssertFalse(text("No agents yet").exists, "the line says why there is nothing, not 'No agents yet'")
        XCTAssertFalse(statusLine.label.contains("Updated"), "not paired is not about an old list")
        shot("unpaired")
    }

    func testD_aLostMacSaysHowOldTheListIs() {
        launch("lost")
        XCTAssertTrue(text("Deploy the fix").waitForExistence(timeout: 10))
        XCTAssertTrue(statusLine.label.contains("No connection to the Mac"), statusLine.label)
        XCTAssertTrue(statusLine.label.contains("Updated"), statusLine.label)
        shot("mac-lost")
    }

    // MARK: A chat

    func testE_aChatStillLoadingShowsASpinner() {
        launch("fine", open: "parser")
        // The chat came (its activity shows) but has no messages yet: a spinner, not the Reply
        // button alone. (Before any answer the spinner shows too: this waits past that.)
        XCTAssertTrue(text("Thinking…").waitForExistence(timeout: 5))
        let loading = app.descendants(matching: .any)["chat-loading"].firstMatch
        XCTAssertTrue(loading.exists, "a spinner while the phone loads the chat")
        shot("chat-loading")
        let message = app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'lexer.rs'")).firstMatch
        XCTAssertTrue(message.waitForExistence(timeout: 10), "the messages, once the phone has them")
        XCTAssertFalse(loading.exists)
        shot("chat-loaded")
    }

    func testG_aLongMessageShowsWhole() {
        launch("fine", open: "docs")
        let end = app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'That is the end of the summary.'")).firstMatch
        XCTAssertTrue(end.waitForExistence(timeout: 10), "the whole message, not its start and an ellipsis")
        shot("long-message")
        app.swipeUp()
        app.swipeUp()
        shot("long-message-end")
    }

    func testF_anAnswerLocksTheChoicesUntilTheQuestionGoes() {
        launch("fine", open: "deploy")
        XCTAssertTrue(text("Run the migrations?").waitForExistence(timeout: 10))
        let yes = app.buttons["choice-1"].firstMatch
        let no = app.buttons["choice-2"].firstMatch
        XCTAssertTrue(yes.exists && no.exists)
        shot("question")
        yes.tap()
        XCTAssertTrue(app.descendants(matching: .any)["choice-sending"].firstMatch.waitForExistence(timeout: 2), "a spinner on the choice")
        XCTAssertFalse(no.isEnabled, "the other choice is locked meanwhile")
        shot("answering")
        XCTAssertTrue(waitGone(text("Run the migrations?"), 10), "the question goes once the Mac has the answer")
        XCTAssertFalse(app.descendants(matching: .any)["answer-failed"].exists)
        shot("answered")
    }
}
