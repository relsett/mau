import UIKit
import XCTest

/// End-to-end tests against a real Mac host. The host must have a tmux session whose pane
/// runs scripts/fake-agent/claude (title "✳ Fake session").
///
/// Run: TEST_RUNNER_MAU_TICKET=mau1:… xcodebuild test -scheme Mau -destination 'platform=iOS Simulator,name=iPhone 17 Pro'
/// Tests run in name order; each one leaves the fake agent waiting for a new line.
@MainActor
final class MauUITests: XCTestCase {
    private var app: XCUIApplication!
    private let long: TimeInterval = 30

    override func setUp() async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        guard let ticket = env["MAU_TICKET"] ?? env["TEST_RUNNER_MAU_TICKET"], !ticket.isEmpty else {
            throw XCTSkip("Set TEST_RUNNER_MAU_TICKET to a host ticket")
        }
        app = XCUIApplication()
        app.launchEnvironment["MAU_TICKET"] = ticket
        // A second computer (scripts/test-ios with SECOND=1): its own host, agent and folder.
        if let t2 = env["MAU_TICKET2"], !t2.isEmpty {
            app.launchEnvironment["MAU_TICKET2"] = t2
            app.launchEnvironment["MAU_TICKET2_NAME"] = env["MAU_TICKET2_NAME"] ?? "UITestServer"
        }
        if env["MAU_TRACE"] == "1" { app.launchEnvironment["MAU_TRACE"] = "1" }
        // Every holder shown, whatever a demo test left hidden.
        app.launchArguments += ["-hiddenHolders", ""]
        // System alerts (local network, notifications) would block taps.
        addUIInterruptionMonitor(withDescription: "System alert") { alert in
            for label in ["Allow", "OK", "Allow While Using App", "Allow Paste"] where alert.buttons[label].exists {
                alert.buttons[label].tap()
                return true
            }
            return false
        }
        app.launch()
        // These tests find their sessions on Recent, whatever tab a test before left: a holder's
        // tab holds its quiet ones a screen deeper, in their workspace. Tapped, not a launch
        // argument, which would hold the tab there for the whole test.
        let recent = app.buttons["tab-recent"]
        if recent.waitForExistence(timeout: 10) { recent.tap() }
    }

    // MARK: Helpers

    private func element(_ id: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    private func text(containing s: String) -> XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", s)).firstMatch
    }

    private func count(containing s: String) -> Int {
        app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", s)).count
    }

    private func openFakeSession() {
        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fake session'"))
            .firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: long), "no row titled Fake session")
        row.tap()
        XCTAssertTrue(composer.waitForExistence(timeout: 10), "session screen did not open")
    }

    private func token(_ prefix: String) -> String {
        "\(prefix) \(UUID().uuidString.prefix(6).lowercased())"
    }

    /// Fails if `text` is ever missing from the screen during `seconds`.
    private func staysVisible(_ text: String, for seconds: Double) {
        let deadline = Date().addingTimeInterval(seconds)
        while Date() < deadline {
            XCTAssertTrue(self.text(containing: text).exists, "\(text) vanished")
            usleep(150_000)
        }
    }

    private var composer: XCUIElement {
        let types = [XCUIElement.ElementType.textField.rawValue, XCUIElement.ElementType.textView.rawValue]
        return app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'composer' AND elementType IN %@", types)).firstMatch
    }

    private func send(_ line: String) {
        let field = composer
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.tap()
        // A draft left over from an earlier run would be sent along.
        if let value = field.value as? String, !value.isEmpty, value != field.placeholderValue {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: value.count))
        }
        field.typeText(line)
        let button = app.buttons["send"]
        XCTAssertTrue(button.waitForExistence(timeout: 5))
        button.tap()
    }

    // MARK: Tests

    func test1_listOpensSessionInChat() {
        openFakeSession()
        XCTAssertFalse(app.segmentedControls.firstMatch.exists, "no Chat/Terminal switch any more")
        send("hello there")
        XCTAssertTrue(text(containing: "ECHO: hello there").waitForExistence(timeout: long), "the reply is not in the chat")
    }

    func test2_sendEchoes() {
        openFakeSession()
        let token = "hello \(UUID().uuidString.prefix(6).lowercased())"
        send(token)
        XCTAssertTrue(text(containing: "ECHO: \(token)").waitForExistence(timeout: long), "no echo for \(token)")
    }

    func test3_choicesAnswer() {
        openFakeSession()
        let before = count(containing: "Answered 1.")
        send("ask")
        let yes = app.buttons["choice-1"]
        XCTAssertTrue(yes.waitForExistence(timeout: long), "choices did not appear")
        XCTAssertTrue(yes.label.contains("Yes"), "first choice is \(yes.label)")
        yes.tap()
        let answered = expectation(for: NSPredicate { _, _ in self.count(containing: "Answered 1.") > before },
                                   evaluatedWith: nil)
        wait(for: [answered], timeout: long)
        XCTAssertTrue(app.buttons["choice-1"].waitForNonExistence(timeout: 10), "choices still shown")
    }

    func test4a_antigravityFromHost() {
        let plus = app.buttons["new-session"]
        XCTAssertTrue(plus.waitForExistence(timeout: long))
        plus.tap()
        let agent = app.buttons["agent-agy"]
        XCTAssertTrue(agent.waitForExistence(timeout: long))
        XCTAssertEqual(agent.label, "Antigravity")
        agent.tap()
        XCTAssertTrue(agent.isSelected)
        XCTAssertTrue(app.buttons["start"].exists)
        app.buttons["agent-claude"].tap()
        app.buttons["Cancel"].firstMatch.tap()
    }

    func test4_newSessionListsFolders() {
        let plus = app.buttons["new-session"]
        XCTAssertTrue(plus.waitForExistence(timeout: long))
        plus.tap()
        let folder = element("folder")
        XCTAssertTrue(folder.waitForExistence(timeout: long), "no folder")
        XCTAssertTrue(app.buttons["start"].exists)
        folder.tap()
        XCTAssertTrue(element("folder-row").waitForExistence(timeout: long), "no folders")
        app.navigationBars.buttons.firstMatch.tap()
        app.buttons["Cancel"].firstMatch.tap()
    }

    /// Any folder on the Mac can be picked by walking down to it.
    func test4b_newSessionOtherFolder() {
        let plus = app.buttons["new-session"]
        XCTAssertTrue(plus.waitForExistence(timeout: long))
        plus.tap()
        let folder = element("folder")
        XCTAssertTrue(folder.waitForExistence(timeout: long), "no folder")
        folder.tap()
        let other = element("other-folder")
        XCTAssertTrue(other.waitForExistence(timeout: long), "no Other row")
        other.tap()
        let row = element("browse-row")
        XCTAssertTrue(row.waitForExistence(timeout: long), "the browser shows no folders")
        let name = row.label
        row.tap()
        XCTAssertTrue(app.navigationBars[name].waitForExistence(timeout: long), "did not go into \(name)")
        app.buttons["choose-folder"].tap()
        XCTAssertTrue(app.buttons["start"].waitForExistence(timeout: 5), "Choose did not come back to the new session")
        XCTAssertTrue("\(folder.label) \(folder.value as? String ?? "")".contains(name), "\(name) is not the folder: \(folder.label)")
        folder.tap()
        let picked = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'folder-row' AND label BEGINSWITH %@", name)).firstMatch
        XCTAssertTrue(picked.waitForExistence(timeout: 5), "\(name) is not among the folders")
        XCTAssertTrue(picked.isSelected, "\(name) is not chosen")
        app.navigationBars.buttons.firstMatch.tap()
        app.buttons["Cancel"].firstMatch.tap()
    }

    func test5_sentMessageStaysVisible() {
        openFakeSession()
        let t = token("note")
        send(t)
        XCTAssertTrue(text(containing: t).waitForExistence(timeout: 2), "sent message not shown at once")
        staysVisible(t, for: 5)
        XCTAssertTrue(text(containing: "ECHO: \(t)").waitForExistence(timeout: long), "no reply in the chat")
    }

    func test6_queuedWhileWorking() {
        openFakeSession()
        send("work 8")
        XCTAssertTrue(element("working").waitForExistence(timeout: long), "no working row")
        let t = token("queued")
        send(t)
        XCTAssertTrue(text(containing: t).waitForExistence(timeout: 2), "queued message not shown")
        staysVisible(t, for: 4)
        XCTAssertTrue(text(containing: "DONE").waitForExistence(timeout: long), "turn did not finish")
        XCTAssertTrue(text(containing: t).exists, "queued message lost after the turn")
    }

    func test7_stopInterrupts() {
        openFakeSession()
        send("work 30")
        let stop = app.buttons["stop"]
        XCTAssertTrue(stop.waitForExistence(timeout: long), "no Stop while working")
        stop.tap()
        XCTAssertTrue(text(containing: "Interrupted").waitForExistence(timeout: long), "no interrupt note")
        XCTAssertTrue(stop.waitForNonExistence(timeout: 10), "Stop still shown")
        // The stopped prompt is back in the agent's box: the next message still goes as itself.
        send("after the stop")
        XCTAssertTrue(text(containing: "ECHO: after the stop").waitForExistence(timeout: long), "joined to the stopped prompt")
    }

    func test8_opensAtBottomAndJumps() {
        openFakeSession()
        send("chat 120")
        XCTAssertTrue(text(containing: "reply 120").waitForExistence(timeout: long))
        app.navigationBars.buttons.element(boundBy: 0).tap()
        openFakeSession()
        let last = text(containing: "reply 120")
        XCTAssertTrue(last.waitForExistence(timeout: 10))
        XCTAssertTrue(NSPredicate(format: "isHittable == true").evaluate(with: last) || {
            sleep(2); return last.isHittable
        }(), "chat did not open at the end")
        for _ in 0..<4 { app.swipeDown() }
        let down = element("to-bottom")
        XCTAssertTrue(down.waitForExistence(timeout: 5), "no jump button after scrolling up")
        down.tap()
        sleep(1)
        XCTAssertTrue(last.isHittable, "one tap did not reach the end")
        XCTAssertTrue(down.waitForNonExistence(timeout: 3), "jump button still shown at the end")
    }

    /// Times stand between messages after a pause, not under each one.
    func test9_noTimeUnderEachMessage() {
        openFakeSession()
        send("echo quiet")
        XCTAssertTrue(text(containing: "quiet").waitForExistence(timeout: long))
        let time = app.staticTexts.matching(NSPredicate(format: "label MATCHES %@", "^[0-9]{1,2}:[0-9]{2}( ?[AP]M)?$")).firstMatch
        XCTAssertFalse(time.exists, "a time under a message")
    }

    func test10_unreadMark() {
        openFakeSession()
        send("work 4")
        XCTAssertTrue(element("working").waitForExistence(timeout: long))
        app.navigationBars.buttons.element(boundBy: 0).tap()
        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fake session'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        let unread = row.descendants(matching: .any).matching(identifier: "unread").firstMatch
        XCTAssertTrue(unread.waitForExistence(timeout: long) || row.label.contains("Unread") || row.label.contains("Не прочитано"),
                      "no unread mark after the agent replied")
        row.tap()
        XCTAssertTrue(composer.waitForExistence(timeout: 10))
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        sleep(2)
        XCTAssertFalse(row.label.contains("Unread") || row.label.contains("Не прочитано"), "still unread after opening")
    }

    func test11_planAndMeta() {
        openFakeSession()
        send("plan")
        let plan = element("plan")
        XCTAssertTrue(plan.waitForExistence(timeout: long), "no plan card")
        XCTAssertTrue(text(containing: "Read the code").waitForExistence(timeout: 5), "current step not shown")
        plan.tap()
        XCTAssertTrue(element("plan-steps").waitForExistence(timeout: 5), "plan did not open")
        XCTAssertTrue(text(containing: "Run the tests").exists, "steps missing")
        let meta = element("meta-line")
        XCTAssertTrue(meta.waitForExistence(timeout: long), "no model line under the title")
        XCTAssertTrue(meta.label.contains("Opus 5.5"), "meta line: \(meta.label)")
        element("session-header").tap()
        element("session-settings").tap()
        XCTAssertTrue(text(containing: "Context").waitForExistence(timeout: 5) || text(containing: "Контекст").exists, "no details")
    }

    private func row(titled title: String) -> XCUIElement {
        app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS %@", title)).firstMatch
    }

    private func rename(_ row: XCUIElement, to name: String) {
        row.swipeLeft()
        let button = app.buttons["Rename"].exists ? app.buttons["Rename"] : app.buttons["Переименовать"]
        XCTAssertTrue(button.waitForExistence(timeout: 5), "no Rename action")
        button.tap()
        let alert = app.alerts.firstMatch
        XCTAssertTrue(alert.waitForExistence(timeout: 5), "no rename dialog")
        let field = alert.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5), "no name field")
        if let v = field.value as? String, !v.isEmpty, v != field.placeholderValue {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: v.count))
        }
        // No name: the agent's own.
        if !name.isEmpty { field.typeText(name) }
        let save = alert.buttons["Save"].exists ? alert.buttons["Save"] : alert.buttons["Сохранить"]
        save.tap()
    }

    func test12_renameAndClose() {
        let fake = row(titled: "Fake session")
        XCTAssertTrue(fake.waitForExistence(timeout: long))
        let name = token("Renamed")
        rename(fake, to: name)
        XCTAssertTrue(row(titled: name).waitForExistence(timeout: 10), "new name not shown")
        rename(row(titled: name), to: "")
        XCTAssertTrue(row(titled: "Fake session").waitForExistence(timeout: 10), "name not restored")

        // A new session, closed again.
        let before = Set(app.descendants(matching: .any).matching(identifier: "session-row").allElementsBoundByIndex.compactMap { $0.value as? String })
        app.buttons["new-session"].tap()
        XCTAssertTrue(element("folder").waitForExistence(timeout: long))
        app.buttons["start"].tap()
        XCTAssertTrue(composer.waitForExistence(timeout: long), "new session did not open")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        var added: XCUIElement?
        let deadline = Date().addingTimeInterval(long)
        while added == nil && Date() < deadline {
            added = app.descendants(matching: .any).matching(identifier: "session-row").allElementsBoundByIndex
                .first { ($0.value as? String).map { !before.contains($0) } ?? false }
            if added == nil { sleep(1) }
        }
        guard let added else { return XCTFail("new session not listed") }
        let id = added.value as? String ?? ""
        added.swipeLeft()
        let close = app.buttons["Close"].exists ? app.buttons["Close"] : app.buttons["Закрыть"]
        XCTAssertTrue(close.waitForExistence(timeout: 5))
        close.tap()
        let confirm = app.buttons["Close session"].exists ? app.buttons["Close session"] : app.buttons["Закрыть сессию"]
        XCTAssertTrue(confirm.waitForExistence(timeout: 5), "no confirmation")
        confirm.tap()
        let gone = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'session-row' AND value == %@", id)).firstMatch
        XCTAssertTrue(gone.waitForNonExistence(timeout: long), "closed session still listed")
    }

    func test13_photo() {
        app.terminate()
        app.launchEnvironment["MAU_TEST_PHOTO"] = "1"
        app.launch()
        openFakeSession()
        XCTAssertTrue(element("attached").waitForExistence(timeout: 10), "photo not attached")
        let sendButton = app.buttons["send"]
        XCTAssertTrue(sendButton.isEnabled, "cannot send a photo alone")
        sendButton.tap()
        XCTAssertTrue(element("photo").waitForExistence(timeout: 5), "photo not in the chat at once")
        XCTAssertTrue(text(containing: ".config/mau/uploads/").waitForExistence(timeout: long), "the agent did not get the path")
        sleep(1)
        XCTAssertTrue(element("photo").exists, "photo gone after the transcript caught up")
    }

    func test14_questionForm() {
        openFakeSession()
        send("form")
        let blue = element("form-option-2")
        XCTAssertTrue(blue.waitForExistence(timeout: long), "no question form")
        XCTAssertTrue(text(containing: "Which color?").exists)
        blue.tap()
        XCTAssertTrue(text(containing: "Which sizes?").waitForExistence(timeout: 5), "did not move to the next question")
        element("form-option-1").tap()
        element("form-option-3").tap()
        let answer = element("form-next")
        XCTAssertTrue(answer.isEnabled)
        answer.tap()
        XCTAssertTrue(text(containing: "FORM: Color=Blue; Sizes=S, L").waitForExistence(timeout: long), "form not answered")
        XCTAssertTrue(element("form-option-1").waitForNonExistence(timeout: 10), "form still shown")
    }

    func test15_search() {
        let fake = row(titled: "Fake session")
        XCTAssertTrue(fake.waitForExistence(timeout: long))
        let search = app.searchFields.firstMatch
        if !search.exists { app.swipeDown() }
        XCTAssertTrue(search.waitForExistence(timeout: 5), "no search field")
        search.tap()
        search.typeText("fake")
        XCTAssertTrue(fake.waitForExistence(timeout: 5), "match hidden")
        search.typeText("zzz")
        XCTAssertTrue(fake.waitForNonExistence(timeout: 5), "non-match still shown")
    }

    func test16_attachMenu() {
        openFakeSession()
        let clip = element("attach")
        XCTAssertTrue(clip.waitForExistence(timeout: 10))
        clip.tap()
        let photo = app.buttons["Photo"].exists ? app.buttons["Photo"] : app.buttons["Фото"]
        let file = app.buttons["File"].exists ? app.buttons["File"] : app.buttons["Файл"]
        XCTAssertTrue(photo.waitForExistence(timeout: 5), "no Photo in the menu")
        XCTAssertTrue(file.exists, "no File in the menu")
    }

    func test17_subagent() {
        openFakeSession()
        send("agent")
        let card = element("subagent")
        XCTAssertTrue(card.waitForExistence(timeout: long), "no subagent card")
        XCTAssertTrue(card.label.contains("Look around"), "card: \(card.label)")
        // The agent writes on below the card; a chat that follows it moves the card up then.
        // Tap it once the turn is over, not while it may still move.
        XCTAssertTrue(text(containing: "AGENT DONE").waitForExistence(timeout: long), "the agent's turn did not end")
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = "subagent-card"
        shot.lifetime = .keepAlways
        add(shot)
        card.tap()
        XCTAssertTrue(text(containing: "SUB DONE").waitForExistence(timeout: long), "subagent chat not shown")
        XCTAssertTrue(text(containing: "Find the config").exists, "subagent's task not shown")
        XCTAssertFalse(element("composer").exists, "a subagent takes no messages")
        app.navigationBars.buttons.firstMatch.tap()
        XCTAssertTrue(element("subagent").waitForExistence(timeout: 5), "back to the session")
    }

    func test18_recap() {
        openFakeSession()
        send("recap")
        // The card, not your message "recap": a query by identifier also matches a label.
        let card = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'recap'")).firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: long), "no recap card")
        let filled = expectation(for: NSPredicate(format: "label CONTAINS %@", "the login test is fixed"), evaluatedWith: card)
        XCTAssertEqual(XCTWaiter.wait(for: [filled], timeout: 5), .completed, "recap: \(card.label)")
    }

    func test19_remoteImage() {
        openFakeSession()
        send("picture")
        let image = element("remote-image")
        XCTAssertTrue(image.waitForExistence(timeout: long), "no picture under the reply")
        let loaded = NSPredicate(format: "value == 'loaded'")
        expectation(for: loaded, evaluatedWith: image)
        waitForExpectations(timeout: long)
        image.tap()
        XCTAssertTrue(app.buttons["Close"].waitForExistence(timeout: 5) || app.buttons["Закрыть"].exists, "picture did not open")
    }

    func test20_background() {
        openFakeSession()
        send("bg")
        let card = element("background")
        XCTAssertTrue(card.waitForExistence(timeout: long), "no background card")
        card.tap()
        XCTAssertTrue(text(containing: "Run the slow suite").waitForExistence(timeout: 5), "task not listed")
        // Its output, live.
        let rows = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "Run the slow suite")).allElementsBoundByIndex
        // The lowest one on screen: the row in the card (the chat's step has the same words).
        guard let row = rows.filter({ $0.isHittable }).max(by: { $0.frame.minY < $1.frame.minY }) else {
            return XCTFail("the task's row is not listed")
        }
        row.tap()
        let output = element("task-output")
        if !output.waitForExistence(timeout: long) {
            let shot = XCTAttachment(screenshot: app.screenshot())
            shot.name = "no-output"
            shot.lifetime = .keepAlways
            add(shot)
            XCTFail("no output")
            return
        }
        XCTAssertTrue(text(containing: "suite line 50").exists, "the output's end is not shown")
        app.buttons["Done"].firstMatch.tap()
        send("bgdone")
        let gone = NSPredicate(format: "exists == false")
        expectation(for: gone, evaluatedWith: card)
        waitForExpectations(timeout: long)
    }

    func test21_sendNow() {
        openFakeSession()
        send("work 30")
        XCTAssertTrue(element("working").waitForExistence(timeout: long), "not working")
        send("right now")
        let button = element("send-now")
        XCTAssertTrue(button.waitForExistence(timeout: long), "no Send now on the queued message")
        button.tap()
        XCTAssertTrue(text(containing: "NOW: right now").waitForExistence(timeout: long), "the queued message was not taken")
        // Leave the agent idle for the next test.
        let stop = app.buttons["stop"]
        if stop.waitForExistence(timeout: 3) { stop.tap() }
        XCTAssertTrue(element("working").waitForNonExistence(timeout: long), "the turn did not stop")
    }

    // MARK: Smoothness: news while you read

    /// A message on screen, scrolled into view from the end of the chat.
    /// Drags the chat down in short steps until `label` can be tapped. Steps, not swipes: with
    /// the keyboard up only a few rows show, and a full swipe (with its glide) can carry the
    /// message past them between two looks.
    private func scrollUntilHittable(_ label: String, steps: Int = 60) -> XCUIElement {
        let el = text(containing: label)
        let window = app.windows.firstMatch
        let from = window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.22))
        let to = window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.34))
        var n = 0
        while !(el.exists && el.isHittable) && n < steps {
            // Held at the end: no glide after the finger lifts.
            from.press(forDuration: 0.05, thenDragTo: to, withVelocity: .slow, thenHoldForDuration: 0.2)
            n += 1
        }
        return el
    }

    /// Reading further up: messages arriving below never move what you read, and the jump
    /// button counts them.
    func test22_newsWhileReadingKeepsPlace() {
        openFakeSession()
        let tag = "read-" + String(UUID().uuidString.prefix(6)).lowercased()
        send("anchor \(tag)")
        XCTAssertTrue(text(containing: "ECHO: anchor \(tag)").waitForExistence(timeout: long))
        send("chat 12")
        XCTAssertTrue(text(containing: "reply 12").waitForExistence(timeout: long))
        send("drip 10 \(tag)")
        let anchor = scrollUntilHittable("ECHO: anchor \(tag)")
        XCTAssertTrue(anchor.isHittable, "could not scroll up to the anchor")
        sleep(1)
        let before = anchor.frame.minY
        sleep(4)
        let after = anchor.frame.minY
        XCTAssertEqual(before, after, accuracy: 2, "the chat moved while you read (\(before) → \(after))")
        let down = element("to-bottom")
        XCTAssertTrue(down.exists, "no jump button")
        XCTAssertTrue(Int((down.value as? String) ?? "0") ?? 0 > 0, "the jump button does not count new messages: \(String(describing: down.value))")
        // The chat draws lazily: what is below the screen is not there until you go down.
        down.tap()
        let last = text(containing: "news 10 \(tag)")
        XCTAssertTrue(last.waitForExistence(timeout: long), "drip did not finish at the end")
        let reached = expectation(for: NSPredicate(format: "isHittable == true"), evaluatedWith: last)
        wait(for: [reached], timeout: 3)
    }

    /// Resting at the end: each new message comes into view by itself.
    func test23_newsAtTheEndFollows() {
        openFakeSession()
        // A message the chat never showed stays under everything newer, and with the keyboard
        // up it leaves the news little room: none may be left by a test before.
        XCTAssertFalse(element("outbox-failed").exists, "an unsent message from an earlier test at the chat's end")
        let tag = "end-" + String(UUID().uuidString.prefix(6)).lowercased()
        send("drip 4 \(tag)")
        for i in 1...4 {
            let msg = text(containing: "news \(i) \(tag)")
            XCTAssertTrue(msg.waitForExistence(timeout: long), "news \(i) did not come")
            // On screen, between the top bar and the composer (it may still be fading in).
            let window = app.windows.firstMatch.frame
            let shown = expectation(for: NSPredicate { _, _ in
                let f = msg.frame
                return msg.exists && f.minY > 80 && f.maxY < window.maxY - 60
            }, evaluatedWith: nil)
            if XCTWaiter.wait(for: [shown], timeout: 5) != .completed {
                let shot = XCTAttachment(screenshot: app.screenshot())
                shot.name = "drip-\(i)-not-shown"
                shot.lifetime = .keepAlways
                add(shot)
                let down = element("to-bottom")
                XCTFail("news \(i) did not come into view (to-bottom shown: \(down.exists))")
                return
            }
        }
        XCTAssertFalse(element("to-bottom").exists, "the chat did not stay at the end")
    }

    /// Holding the list while news comes: it waits for your finger and does not yank the chat
    /// away under it.
    func test24_newsWhileDraggingWaits() {
        openFakeSession()
        let tag = "drag-" + String(UUID().uuidString.prefix(6)).lowercased()
        send("anchor \(tag)")
        XCTAssertTrue(text(containing: "ECHO: anchor \(tag)").waitForExistence(timeout: long))
        send("chat 6")
        XCTAssertTrue(text(containing: "reply 6").waitForExistence(timeout: long))
        send("drip 6 \(tag)")
        let anchor = scrollUntilHittable("ECHO: anchor \(tag)")
        XCTAssertTrue(anchor.isHittable, "could not scroll up to the anchor")
        let window = app.windows.firstMatch
        let y = anchor.frame.midY / window.frame.height
        let start = window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: y))
        let end = window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: y + 0.03))
        // Finger down on the message and still for three seconds while news arrives.
        start.press(forDuration: 0.1, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: 3)
        XCTAssertTrue(anchor.isHittable, "the chat was moved away from under your finger")
        XCTAssertEqual(anchor.frame.midY / window.frame.height, y + 0.03, accuracy: 0.06, "the message is not where your finger left it")
    }

    /// The agent at work (steps and text arriving twice a second): reading further up holds
    /// still, the jump button takes you to the very end, and the end then stays in view above
    /// the controls, not under them, until the turn is over.
    func test32_scrollWhileWorking() {
        openFakeSession()
        let tag = "busy-" + String(UUID().uuidString.prefix(6)).lowercased()
        send("chat 15 \(tag)")
        XCTAssertTrue(text(containing: "reply 15 \(tag)").waitForExistence(timeout: long))
        send("busy 50 \(tag)")
        XCTAssertTrue(text(containing: "Progress 5 \(tag)").waitForExistence(timeout: long), "the turn did not start")
        let window = app.windows.firstMatch
        let bar = element("bottom-bar")
        /// The newest row: its bottom must be above the controls (a little under their glass edge is fine).
        func endShown(_ what: String) {
            let rows = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'steps' OR label CONTAINS %@", tag))
            var lowest: CGRect = .zero
            // Rows come and go while this looks (steps fold into one card).
            for row in rows.allElementsBoundByIndex where row.exists {
                let f = row.frame
                if f.maxY > lowest.maxY && f.minY < window.frame.maxY { lowest = f }
            }
            XCTAssertLessThanOrEqual(lowest.maxY, bar.frame.minY + 16, "\(what): the newest row is under the controls (row \(lowest), controls at \(bar.frame.minY))")
            XCTAssertFalse(element("to-bottom").exists, "\(what): the jump button is showing at the end")
        }
        // At the end while it works: the end stays in view.
        for i in 0..<6 { usleep(500_000); endShown("following \(i)") }
        // Up to an older message: it holds still while the turn goes on below.
        let anchor = scrollUntilHittable("reply 8 \(tag)")
        XCTAssertTrue(anchor.isHittable, "could not scroll up to the anchor")
        sleep(1)
        let before = anchor.frame.minY
        for _ in 0..<6 {
            usleep(500_000)
            XCTAssertEqual(anchor.frame.minY, before, accuracy: 2, "the chat moved while you read")
        }
        // Down by hand, part way, then the button.
        app.swipeUp(velocity: .slow)
        sleep(1)
        let down = element("to-bottom")
        XCTAssertTrue(down.waitForExistence(timeout: 3), "no jump button while reading up")
        down.tap()
        sleep(1)
        for i in 0..<6 { usleep(500_000); endShown("after the jump \(i)") }
        // The turn ends: its last word is in view.
        let done = text(containing: "BUSY DONE \(tag)")
        XCTAssertTrue(done.waitForExistence(timeout: long), "the turn did not finish")
        sleep(2)
        XCTAssertLessThanOrEqual(done.frame.maxY, bar.frame.minY + 16, "the last message is under the controls")
        XCTAssertGreaterThan(done.frame.minY, 80, "the last message is above the screen")
    }

    /// The jump button right after your finger lets go of the list, while the agent works
    /// (rows of every height arriving below): it goes to the very end, and the end stays.
    func test33_jumpRightAfterLettingGo() {
        openFakeSession()
        let tag = "flick-" + String(UUID().uuidString.prefix(6)).lowercased()
        send("chat 20 \(tag)")
        XCTAssertTrue(text(containing: "reply 20 \(tag)").waitForExistence(timeout: long))
        send("busy 70 \(tag)")
        XCTAssertTrue(text(containing: "Progress 5 \(tag)").waitForExistence(timeout: long), "the turn did not start")
        let down = element("to-bottom")
        let bar = element("bottom-bar")
        let window = app.windows.firstMatch
        let top = window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.25))
        let low = window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7))
        for round in 1...4 {
            // Up by hand, a screen and more, then the button as soon as the finger is off.
            top.press(forDuration: 0.05, thenDragTo: low, withVelocity: .fast, thenHoldForDuration: 0)
            top.press(forDuration: 0.05, thenDragTo: low, withVelocity: .fast, thenHoldForDuration: 0)
            guard down.exists else { XCTFail("round \(round): no jump button after reading up"); return }
            down.tap()
            sleep(2)
            let rows = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'steps' OR label CONTAINS %@", tag))
            var lowest: CGFloat = 0
            for row in rows.allElementsBoundByIndex where row.exists {
                let f = row.frame
                if f.minY < window.frame.maxY { lowest = max(lowest, f.maxY) }
            }
            if down.exists || lowest > bar.frame.minY + 16 {
                let shot = XCTAttachment(screenshot: app.screenshot()); shot.lifetime = .keepAlways; add(shot)
                return XCTFail("round \(round): the jump did not hold the end (jump button: \(down.exists), newest row ends at \(lowest), controls at \(bar.frame.minY))")
            }
        }
    }

    /// Typing: the field grows with the lines and shrinks when they go, suggestions come and
    /// go above it. The chat's end follows the controls up and back down: never under them,
    /// never with empty space left below it.
    func test34_typingKeepsTheEndInPlace() {
        openFakeSession()
        let tag = "type-" + String(UUID().uuidString.prefix(6)).lowercased()
        send("chat 20 \(tag)")
        let last = text(containing: "reply 20 \(tag)")
        XCTAssertTrue(last.waitForExistence(timeout: long))
        sleep(1)
        let bar = element("bottom-bar")
        func check(_ what: String) {
            // The field grows with what was just typed: give it a moment to come to rest.
            var gap = bar.frame.minY - last.frame.maxY
            for _ in 0..<15 {
                usleep(200_000)
                gap = bar.frame.minY - last.frame.maxY
                if let rest, abs(gap - rest) <= 3 { break }
            }
            print("TYPING \(what): gap \(gap), bar \(bar.frame), last \(last.frame), composer \(composer.frame)")
            if let dir = ProcessInfo.processInfo.environment["SHOTS"] {
                try? app.screenshot().pngRepresentation.write(to: URL(fileURLWithPath: "\(dir)/\(what).png"))
            }
            // Where the end rests at first; it must rest there whatever the controls do.
            if rest == nil { rest = gap }
            if gap < -2 || abs(gap - (rest ?? gap)) > 3 {
                let shot = XCTAttachment(screenshot: app.screenshot()); shot.name = what; shot.lifetime = .keepAlways; add(shot)
                XCTFail("\(what): \(gap) pt between the last message and the controls, \(rest ?? 0) at first")
            }
        }
        var rest: CGFloat?
        let field = composer
        field.tap()
        check("keyboard up")
        field.typeText(String(repeating: "a long line of words that wraps ", count: 8))
        check("six lines")
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 300))
        check("lines gone")
        field.typeText("/")
        check("suggestions up")
        field.typeText(XCUIKeyboardKey.delete.rawValue)
        check("suggestions gone")
    }

    /// Back from the home screen to a quiet session: once the Mac answers, "Updating…" goes,
    /// though the session has nothing new to say.
    func test35_backFromHomeIsNotUpdatingForever() {
        openFakeSession()
        send("quiet \(UUID().uuidString.prefix(6))")
        sleep(4)
        XCUIDevice.shared.press(.home)
        sleep(8)
        app.activate()
        XCTAssertTrue(composer.waitForExistence(timeout: 10))
        let updating = element("connection")
        let gone = expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: updating)
        wait(for: [gone], timeout: 8)
        for _ in 0..<10 {
            usleep(300_000)
            XCTAssertFalse(updating.exists, "\"Updating…\" came back on a quiet session")
        }
    }

    /// A burst of messages all comes in (one by one, a beat apart: too quick for this test to
    /// see; checked on screen recordings).
    func test25_burstComesOneByOne() {
        openFakeSession()
        let tag = "burst-" + String(UUID().uuidString.prefix(6)).lowercased()
        send("chat 3 \(tag)")
        let first = text(containing: "question 1 \(tag)")
        let last = text(containing: "reply 3 \(tag)")
        XCTAssertTrue(first.waitForExistence(timeout: long), "the burst did not come")
        XCTAssertTrue(last.waitForExistence(timeout: 3), "the burst did not finish coming in")
    }

    /// A session started from the phone opens at once, and its first message, typed there
    /// like any other, shows with its reply without leaving and coming back.
    func test26_newSessionShowsFirstMessage() {
        let plus = app.buttons["new-session"]
        XCTAssertTrue(plus.waitForExistence(timeout: long))
        plus.tap()
        XCTAssertTrue(element("folder").waitForExistence(timeout: long), "no folder")
        XCTAssertFalse(element("prompt").exists, "New Session still asks for the first message")
        let tag = "first-" + String(UUID().uuidString.prefix(6)).lowercased()
        app.buttons["start"].tap()
        XCTAssertTrue(composer.waitForExistence(timeout: long), "the new session did not open")
        send(tag)
        XCTAssertTrue(text(containing: tag).waitForExistence(timeout: 3), "the first message is not shown at once")
        if !text(containing: "ECHO: \(tag)").waitForExistence(timeout: long) {
            let shot = XCTAttachment(screenshot: app.screenshot())
            shot.name = "new-session-empty"
            shot.lifetime = .keepAlways
            add(shot)
            return XCTFail("the reply to the first message is not shown")
        }
        // A message typed in the new session shows at once and gets its reply.
        let second = "second-" + String(UUID().uuidString.prefix(6)).lowercased()
        send(second)
        XCTAssertTrue(text(containing: second).waitForExistence(timeout: 3), "the sent message is not shown")
        XCTAssertTrue(text(containing: "ECHO: \(second)").waitForExistence(timeout: long), "no reply in the new session")
    }

    // MARK: Composer, mode, changes, resume

    /// "/" lists commands and "@" the project's files; a pick goes into the field.
    func test27_suggestions() {
        openFakeSession()
        send("edit")
        XCTAssertTrue(text(containing: "EDITED").waitForExistence(timeout: long))
        let field = composer
        field.tap()
        field.typeText("/comp")
        let compact = element("suggestion-/compact")
        XCTAssertTrue(compact.waitForExistence(timeout: long), "no /compact suggestion")
        compact.tap()
        XCTAssertTrue((field.value as? String ?? "").hasPrefix("/compact"), "the pick did not go into the field: \(String(describing: field.value))")
        field.clearAndType("look at @not")
        let file = app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'suggestion-@'")).firstMatch
        XCTAssertTrue(file.waitForExistence(timeout: long), "no file suggestions after @")
        field.clearAndType("")
    }

    /// The mode switch in the session's settings changes Claude's mode (Shift+Tab on the Mac).
    func test28_mode() {
        openFakeSession()
        element("session-header").tap()
        element("session-settings").tap()
        let plan = app.buttons["Plan"].exists ? app.buttons["Plan"] : app.buttons["План"]
        if !plan.waitForExistence(timeout: 10) {
            let shot = XCTAttachment(screenshot: app.screenshot()); shot.lifetime = .keepAlways; add(shot)
            let tree = XCTAttachment(string: app.debugDescription); tree.lifetime = .keepAlways; add(tree)
            return XCTFail("no mode switch")
        }
        plan.tap()
        let line = element("meta-line")
        app.buttons["Done"].firstMatch.tap()
        let planned = expectation(for: NSPredicate(format: "label CONTAINS 'Plan' OR label CONTAINS 'План'"), evaluatedWith: line)
        wait(for: [planned], timeout: long)
        // Back to the usual mode for the other tests.
        element("session-header").tap()
        element("session-settings").tap()
        let ask = app.buttons["Ask"].exists ? app.buttons["Ask"] : app.buttons["Спрашивать"]
        XCTAssertTrue(ask.waitForExistence(timeout: 10))
        ask.tap()
        app.buttons["Done"].firstMatch.tap()
        let usual = expectation(for: NSPredicate(format: "NOT (label CONTAINS 'Plan' OR label CONTAINS 'План')"), evaluatedWith: line)
        wait(for: [usual], timeout: long)
    }

    /// After a turn with edits, the changed files are one tap away with their diffs.
    func test29_changes() {
        openFakeSession()
        send("edit")
        let card = element("changes")
        if !card.waitForExistence(timeout: long) {
            let shot = XCTAttachment(screenshot: app.screenshot()); shot.lifetime = .keepAlways; add(shot)
            return XCTFail("no changes card")
        }
        card.tap()
        XCTAssertTrue(text(containing: "notes.txt").waitForExistence(timeout: 5), "the changed file is not listed")
        XCTAssertTrue(text(containing: "a = 2").exists, "no diff")
        app.buttons["Done"].firstMatch.tap()
    }

    /// A past conversation is listed and opens again.
    func test30_resume() {
        openFakeSession()
        send("past")
        sleep(2)
        app.navigationBars.buttons.element(boundBy: 0).tap()
        let plus = app.buttons["new-session"]
        XCTAssertTrue(plus.waitForExistence(timeout: long))
        plus.tap()
        let past = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'past-session' AND label CONTAINS 'An old conversation'")).firstMatch
        XCTAssertTrue(past.waitForExistence(timeout: long), "no past conversations")
        // Continue lists only the agent picked above.
        app.buttons["Codex"].tap()
        XCTAssertTrue(past.waitForNonExistence(timeout: 5), "a Claude conversation under Codex")
        app.buttons["Claude"].tap()
        XCTAssertTrue(past.waitForExistence(timeout: 5))
        past.tap()
        XCTAssertTrue(composer.waitForExistence(timeout: long), "the resumed session did not open")
    }

    /// A holder's tab lists its workspaces; a tap opens one's sessions, Back returns to the list.
    func test31_workspaceOpens() {
        let holder = app.buttons["tab-tmux"]
        XCTAssertTrue(holder.waitForExistence(timeout: long), "no tmux tab")
        holder.tap()
        // Below the sessions waiting, unread or working.
        let workspace = element("workspace")
        for _ in 0..<5 where !(workspace.exists && workspace.isHittable) { app.swipeUp() }
        XCTAssertTrue(workspace.waitForExistence(timeout: 5), "no workspace row")
        workspace.tap()
        let rows = app.descendants(matching: .any).matching(identifier: "session-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 5), "the workspace has no sessions")
        XCTAssertFalse(element("workspace").exists, "workspace rows over a workspace")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(workspace.waitForExistence(timeout: 5), "Back did not return to the list")
    }

    /// Not a check: a long chat read down from far up, then the jump button (screen recording).
    func testZ_down() throws {
        guard let replay = ProcessInfo.processInfo.environment["REPLAY"] else { throw XCTSkip("TEST_RUNNER_REPLAY not set") }
        openFakeSession()
        self.send("replay \(replay)"); sleep(10)
        func mark(_ s: String) { print("WALK \(Date().timeIntervalSince1970) \(s)") }
        mark("up"); for _ in 0..<12 { app.swipeDown(velocity: .fast) }; sleep(2)
        mark("down"); for _ in 0..<25 { app.swipeUp(velocity: .fast) }; sleep(2)
        let down = element("to-bottom")
        print("WALK to-bottom after reading down: \(down.exists)")
        mark("up2"); for _ in 0..<12 { app.swipeDown(velocity: .fast) }; sleep(2)
        mark("tap"); if down.exists { down.tap() }; sleep(3)
        print("WALK to-bottom after tap: \(down.exists)")
        if down.exists { down.tap(); sleep(3); print("WALK to-bottom after 2nd tap: \(down.exists)") }
    }

    /// Not a check: sideways drags on the chat, for a screen recording.
    func testZ_sideways() throws {
        guard let replay = ProcessInfo.processInfo.environment["REPLAY"] else { throw XCTSkip("TEST_RUNNER_REPLAY not set") }
        openFakeSession()
        self.send("replay \(replay)"); sleep(6)
        app.swipeDown(); sleep(1)
        let mid = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        for (dx, dy) in [(-0.3, 0.0), (0.3, 0.0), (-0.3, 0.08), (0.3, -0.08), (0.45, 0.0)] {
            let to = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5 + dx, dy: 0.5 + dy))
            mid.press(forDuration: 0.1, thenDragTo: to, withVelocity: 150, thenHoldForDuration: 1.0)
            sleep(2)
        }
    }

    /// Not a check: a walk through the screens that jump, for a screen recording and the
    /// app's scroll trace (TEST_RUNNER_SCROLL_WALK=1 TEST_RUNNER_MAU_TRACE=1).
    func testZ_walk() throws {
        guard ProcessInfo.processInfo.environment["SCROLL_WALK"] != nil else { throw XCTSkip("TEST_RUNNER_SCROLL_WALK not set") }
        func mark(_ s: String) { print("WALK \(Date().timeIntervalSince1970) \(s)") }
        func back() { mark("back"); app.navigationBars.buttons.element(boundBy: 0).tap(); sleep(2) }
        func enter() { mark("enter"); openFakeSession(); sleep(3) }
        enter()
        if let replay = ProcessInfo.processInfo.environment["REPLAY"] {
            mark("replay"); self.send("replay \(replay)"); sleep(8)
        } else {
            mark("chat"); self.send("chat 150")
            XCTAssertTrue(text(containing: "reply 150").waitForExistence(timeout: long)); sleep(2)
        }
        back(); enter(); back(); enter()
        mark("read-up"); app.swipeDown(); sleep(1); app.swipeDown(); sleep(2)
        back(); enter()
        mark("drip"); self.send("drip 4"); sleep(6)
        mark("echo"); self.send("hello at the end"); sleep(4)
        back()
        mark("new-session")
        app.buttons["new-session"].tap()
        XCTAssertTrue(element("folder").waitForExistence(timeout: long))
        mark("start"); app.buttons["start"].tap(); sleep(6)
        mark("first"); self.send("first in a new session"); sleep(6)
        mark("second"); self.send("second in a new session"); sleep(6)
        mark("third"); self.send("third in a new session"); sleep(6)
        back()
        mark("done")
    }

    /// Other… → a folder found with the search → Choose: back on the new session with that
    /// folder ticked.
    func test36_chooseOtherFolder() {
        let new = element("new-session")
        XCTAssertTrue(new.waitForExistence(timeout: long))
        new.tap()
        let folder = element("folder")
        XCTAssertTrue(folder.waitForExistence(timeout: 15), "no folder")
        folder.tap()
        let other = element("other-folder")
        XCTAssertTrue(other.waitForExistence(timeout: 15), "no Other…")
        other.tap()
        let rows = app.descendants(matching: .any).matching(identifier: "browse-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 10), "no folders in home")
        let name = rows.element(boundBy: 1).label
        let filter = element("folder-filter")
        if filter.waitForExistence(timeout: 5) { filter.tap(); filter.typeText(String(name.prefix(6))) }
        let row = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'browse-row' AND label == %@", name)).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 5), "\(name) not found")
        row.tap()
        let choose = element("choose-folder")
        XCTAssertTrue(choose.waitForExistence(timeout: 10))
        sleep(2)
        choose.tap()
        XCTAssertTrue(element("start").waitForExistence(timeout: 5), "not back on the new session")
        XCTAssertTrue("\(folder.label) \(folder.value as? String ?? "")".contains(name), "Choose did not come back with \(name): \(folder.label)")
        app.buttons["Cancel"].firstMatch.tap()
    }

    /// The agent finishes while the list is on screen: its card's cat goes from reading to
    /// dozing and keeps moving, in Recent (where the card stays and changes in place) as in
    /// its holder's tab (tmux, where it moves to New replies); also when it finished while the app was away.
    func test37_dozingCatMovesInRecent() {
        for (tab, away) in [("tab-recent", false), ("tab-recent", true), ("tab-tmux", false)] {
            let button = element(tab)
            XCTAssertTrue(button.waitForExistence(timeout: long), "no \(tab)")
            button.tap()
            // A holder's tab keeps a quiet session in its workspace: open it from there, and
            // come back to the tab, where the working one shows on top.
            // The fake session's own: tmux's session "fake" (scripts/test-ios), maybe below the fold.
            let workspace = app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'workspace' AND label CONTAINS 'fake'")).firstMatch
            let inWorkspace = tab != "tab-recent"
            if inWorkspace {
                for _ in 0..<5 where !(workspace.exists && workspace.isHittable) { app.swipeUp() }
                XCTAssertTrue(workspace.waitForExistence(timeout: long), "no workspace \"fake\" in \(tab)")
                workspace.tap()
            }
            openFakeSession()
            send("work 4")
            XCTAssertTrue(element("working").waitForExistence(timeout: long))
            app.navigationBars.buttons.element(boundBy: 0).tap()
            if inWorkspace {
                app.navigationBars.buttons.element(boundBy: 0).tap()
                XCTAssertTrue(button.waitForExistence(timeout: 10), "not back on \(tab)")
            }
            if away {
                sleep(1)
                XCUIDevice.shared.press(.home)
                sleep(10)
                app.activate()
            }
            let row = app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fake session'")).firstMatch
            XCTAssertTrue(row.waitForExistence(timeout: 10))
            let finished = NSPredicate(format: "label CONTAINS 'Finished' OR label CONTAINS 'Закончено'")
            expectation(for: finished, evaluatedWith: row)
            waitForExpectations(timeout: long)
            sleep(2)
            XCTAssertTrue(moves(row), "the dozing cat stands still in \(tab)")
            // Read again, for the next round and the next test.
            row.tap()
            XCTAssertTrue(composer.waitForExistence(timeout: 10))
            app.navigationBars.buttons.element(boundBy: 0).tap()
        }
    }

    /// In Recent the card of an agent that finishes moves up over a newer one: its cat dozes
    /// and keeps moving after the move.
    func test38_dozingCatMovesAfterMovingUp() {
        let tabButton = element("tab-recent")
        XCTAssertTrue(tabButton.waitForExistence(timeout: long))
        tabButton.tap()
        let rows = app.descendants(matching: .any).matching(identifier: "session-row")
        func card(_ id: String) -> XCUIElement {
            app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'session-row' AND value == %@", id)).firstMatch
        }
        let fake = row(titled: "Fake session")
        XCTAssertTrue(fake.waitForExistence(timeout: long))
        let fakeID = fake.value as? String ?? ""
        XCTAssertFalse(fakeID.isEmpty, "rows carry no id")
        // A second session (B), started here: the card that was not there before.
        let before = Set(rows.allElementsBoundByIndex.compactMap { $0.value as? String })
        app.buttons["new-session"].tap()
        XCTAssertTrue(element("folder").waitForExistence(timeout: long), "no folder")
        let tag = token("second")
        app.buttons["start"].tap()
        XCTAssertTrue(composer.waitForExistence(timeout: long), "B did not open")
        send(tag)
        XCTAssertTrue(text(containing: "ECHO: \(tag)").waitForExistence(timeout: long), "B did not answer")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        var bID = ""
        let deadline = Date().addingTimeInterval(long)
        while bID.isEmpty && Date() < deadline {
            bID = rows.allElementsBoundByIndex.compactMap { $0.value as? String }.first { !before.contains($0) } ?? ""
            if bID.isEmpty { sleep(1) }
        }
        XCTAssertFalse(bID.isEmpty, "B is not in the list")
        // A works for a while; meanwhile B gets the newest message, so A is below B …
        card(fakeID).tap()
        send("work 20")
        XCTAssertTrue(element("working").waitForExistence(timeout: long))
        app.navigationBars.buttons.element(boundBy: 0).tap()
        card(bID).tap()
        let ping = token("ping")
        send(ping)
        XCTAssertTrue(text(containing: "ECHO: \(ping)").waitForExistence(timeout: long))
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(card(fakeID).waitForExistence(timeout: 10))
        // … until it finishes and its reply puts it on top.
        let finished = NSPredicate(format: "label CONTAINS 'Finished' OR label CONTAINS 'Закончено'")
        expectation(for: finished, evaluatedWith: card(fakeID))
        waitForExpectations(timeout: long)
        sleep(2)
        let onTop = rows.firstMatch.value as? String == fakeID
        let moved = moves(card(fakeID))
        // A read again, B closed, before the verdict: the next tests find the fake session alone.
        card(fakeID).tap()
        XCTAssertTrue(composer.waitForExistence(timeout: 10))
        app.navigationBars.buttons.element(boundBy: 0).tap()
        let b = card(bID)
        XCTAssertTrue(b.waitForExistence(timeout: 10))
        b.swipeLeft()
        let close = app.buttons["Close"].exists ? app.buttons["Close"] : app.buttons["Закрыть"]
        XCTAssertTrue(close.waitForExistence(timeout: 5))
        close.tap()
        let confirm = app.buttons["Close session"].exists ? app.buttons["Close session"] : app.buttons["Закрыть сессию"]
        XCTAssertTrue(confirm.waitForExistence(timeout: 5), "no confirmation")
        confirm.tap()
        XCTAssertTrue(b.waitForNonExistence(timeout: long), "B still listed")
        XCTAssertTrue(onTop, "A did not move to the top")
        XCTAssertTrue(moved, "the dozing cat stands still after moving up")
    }

    /// The cat's corner of a card changes within `seconds`: the trailing 72 points, where the
    /// cat sits, apart from the age and the words.
    private func moves(_ e: XCUIElement, seconds: Double = 5) -> Bool {
        func corner() -> Data? { Self.trailing(e.screenshot().image, 72) }
        let first = corner()
        let deadline = Date().addingTimeInterval(seconds)
        while Date() < deadline {
            usleep(250_000)
            if corner() != first { return true }
        }
        return false
    }

    /// The trailing `points` of a picture, bottom part (the cat under the age), as PNG.
    static func trailing(_ image: UIImage, _ points: CGFloat) -> Data? {
        guard let cg = image.cgImage else { return nil }
        let scale = CGFloat(cg.width) / image.size.width
        let w = Int(points * scale), h = cg.height / 2
        return cg.cropping(to: CGRect(x: cg.width - w, y: cg.height - h, width: w, height: h))
            .map { UIImage(cgImage: $0).pngData() } ?? nil
    }
    // MARK: Several computers (SECOND=1 scripts/test-ios)

    /// A second computer's session is in the same list, under that computer's name, and a
    /// message to it goes to its agent, not to the Mac's.
    func test40_secondComputer() throws {
        let env = ProcessInfo.processInfo.environment
        guard env["MAU_TICKET2"]?.isEmpty == false else { throw XCTSkip("Set TEST_RUNNER_MAU_TICKET2 (SECOND=1 scripts/test-ios)") }
        let name = env["MAU_TICKET2_NAME"] ?? "UITestServer"
        let serverRow = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Server session'")).firstMatch
        XCTAssertTrue(serverRow.waitForExistence(timeout: long), "the second computer's session is not listed")
        let macRow = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fake session'")).firstMatch
        XCTAssertTrue(macRow.waitForExistence(timeout: long), "the Mac's session is not listed any more")
        // Its tmux session, "fake" like the Mac's: a group of its own, under the host's name.
        XCTAssertTrue(text(containing: "\(name) · fake").waitForExistence(timeout: 10), "no group under the host's name")
        // The row above the list shows one host at a time, and all again.
        let chip = app.buttons.matching(NSPredicate(format: "identifier == 'host-chip' AND label CONTAINS %@", name)).firstMatch
        XCTAssertTrue(chip.waitForExistence(timeout: 5), "no \(name) above the list")
        chip.tap()
        XCTAssertTrue(macRow.waitForNonExistence(timeout: 5), "the Mac's session still shows with only \(name) picked")
        XCTAssertTrue(serverRow.exists, "\(name)'s session went with only \(name) picked")
        app.buttons.matching(NSPredicate(format: "identifier == 'host-chip' AND label CONTAINS %@", "All computers")).firstMatch.tap()
        XCTAssertTrue(macRow.waitForExistence(timeout: 5), "All computers does not show the Mac's session again")
        serverRow.tap()
        XCTAssertTrue(composer.waitForExistence(timeout: 10), "the second computer's session did not open")
        let t = token("far")
        send(t)
        XCTAssertTrue(text(containing: "ECHO: \(t)").waitForExistence(timeout: long), "the second computer's agent did not answer")
        app.navigationBars.buttons.firstMatch.tap()
        // The Mac's agent never got it.
        openFakeSession()
        XCTAssertFalse(text(containing: "ECHO: \(t)").waitForExistence(timeout: 3), "the message reached the Mac's agent too")
        app.navigationBars.buttons.firstMatch.tap()
        // New Session asks which computer, and lists the folders of the one picked.
        app.buttons["new-session"].tap()
        let computer = element("host")
        XCTAssertTrue(computer.waitForExistence(timeout: long), "New Session does not offer the computers")
        computer.tap()
        let option = app.buttons[name].firstMatch
        XCTAssertTrue(option.waitForExistence(timeout: 5), "\(name) is not among the computers")
        option.tap()
        let folders = app.descendants(matching: .any).matching(identifier: "folder").firstMatch
        XCTAssertTrue(folders.waitForExistence(timeout: long), "no Folder row")
        folders.tap()
        let serverFolder = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'folder-row' AND label CONTAINS 'server-project'")).firstMatch
        XCTAssertTrue(serverFolder.waitForExistence(timeout: long), "the second computer's folders are not offered")
        app.navigationBars.buttons.firstMatch.tap()
        app.buttons["Cancel"].firstMatch.tap()
        // Settings → Hosts lists it.
        element("menu").tap()
        element("menu-hosts").tap()
        let item = app.buttons.matching(NSPredicate(format: "label == %@ AND identifier != 'host-chip'", name)).firstMatch
        XCTAssertTrue(item.waitForExistence(timeout: 5), "the menu does not list \(name)")
        // Forgetting it takes its sessions out of the list and leaves the Mac's.
        item.tap()
        let forget = app.buttons["forget-host"].firstMatch
        XCTAssertTrue(forget.waitForExistence(timeout: 5), "no Forget on \(name)'s page")
        forget.tap()
        // The confirmation's own Forget.
        let confirm = app.buttons.matching(identifier: "Forget").element(boundBy: 0)
        XCTAssertTrue(confirm.waitForExistence(timeout: 5), "no confirmation")
        confirm.tap()
        app.buttons["Done"].firstMatch.tap()
        XCTAssertTrue(serverRow.waitForNonExistence(timeout: 10), "the forgotten computer's session is still listed")
        XCTAssertTrue(macRow.exists, "the Mac's session went too")
    }
    // MARK: Forgetting the Mac (last: the host does not know this phone afterwards)

    /// Forgetting the Mac revokes the phone there: its code again, the secret in it long spent
    /// (an old screenshot of the QR), no longer lets the phone in. Before, the Mac kept the
    /// phone's identity, and the phone kept it too.
    func test99_forgetTheMacRevokesThePhone() throws {
        let ticket = ProcessInfo.processInfo.environment["MAU_TICKET"] ?? ProcessInfo.processInfo.environment["TEST_RUNNER_MAU_TICKET"] ?? ""
        let name = ticket.split(separator: "#").dropFirst().first.map(String.init) ?? "Host"
        // The test code button comes with the next launch; the host knows the phone by then.
        app.terminate()
        app.launchEnvironment["MAU_TEST_CODE"] = ticket
        app.launch()
        let macRow = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fake session'")).firstMatch
        XCTAssertTrue(macRow.waitForExistence(timeout: long), "the Mac's session is not listed")
        func tap(_ e: XCUIElement, _ what: String) {
            XCTAssertTrue(e.waitForExistence(timeout: 10), "no \(what)")
            e.tap()
        }
        tap(element("menu"), "menu")
        tap(element("menu-hosts"), "Computers in the menu")
        tap(app.buttons.matching(NSPredicate(format: "label == %@ AND identifier != 'host-chip'", name)).firstMatch, "\(name) in Hosts")
        tap(app.buttons["forget-host"].firstMatch, "Forget on \(name)'s page")
        tap(app.buttons.matching(identifier: "Forget").element(boundBy: 0), "the confirmation's Forget")
        XCTAssertTrue(element("scan-qr").waitForExistence(timeout: 10), "no pairing screen after Forget")
        XCTAssertFalse(macRow.exists, "the forgotten Mac's session is still listed")
        // Its old code again.
        tap(element("test-code"), "the test code")
        XCTAssertTrue(text(containing: "refused this iPhone").waitForExistence(timeout: long),
                      "the old code still lets the phone in after Forget")
        XCTAssertFalse(macRow.exists, "the forgotten Mac's sessions came back with its old code")
    }

    /// Adding a host by pasting its code: the pairing sheet says it is connecting, then that it
    /// is in, and shows only its sessions. Before test40: its code's secret works once, and
    /// test40 forgets the host at the end.
    func test39_addHostByPaste() throws {
        let env = ProcessInfo.processInfo.environment
        guard let t2 = env["MAU_TICKET2"], !t2.isEmpty else { throw XCTSkip("Set TEST_RUNNER_MAU_TICKET2 (SECOND=1 scripts/test-ios)") }
        app.terminate()
        app.launchEnvironment["MAU_TICKET2"] = nil
        app.launch()
        let serverRow = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Server session'")).firstMatch
        let macRow = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fake session'")).firstMatch
        XCTAssertTrue(macRow.waitForExistence(timeout: long), "the Mac's session is not listed")
        XCTAssertFalse(serverRow.exists, "the second host is listed before it was added")
        func tap(_ e: XCUIElement, _ what: String) {
            XCTAssertTrue(e.waitForExistence(timeout: 10), "no \(what)")
            e.tap()
        }
        tap(element("menu"), "menu")
        tap(app.buttons["menu-hosts"].firstMatch, "Computers in the menu")
        tap(app.buttons["add-host"].firstMatch, "Add computer")
        UIPasteboard.general.string = t2 + "#UITestServer"
        // Pasting is in the scanner, under the camera.
        tap(element("scan-qr"), "Scan QR code on the pairing sheet")
        tap(app.buttons["Paste"].firstMatch, "Paste in the scanner")
        // iOS asks whether Mau may paste what the test runner copied.
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let done = app.buttons["Show sessions"].firstMatch
        let deadline = Date().addingTimeInterval(long)
        while Date() < deadline, !done.exists {
            for allow in [springboard.buttons["Allow Paste"], app.buttons["Allow Paste"]] where allow.exists { allow.tap() }
            usleep(300_000)
        }
        guard done.exists else {
            let shot = XCTAttachment(screenshot: app.screenshot())
            shot.lifetime = .keepAlways
            add(shot)
            let tree = "state \(app.state.rawValue)\n" + String(app.debugDescription.prefix(3000)) + "\nSPRINGBOARD\n" + String(springboard.debugDescription.prefix(1500))
            return XCTFail("no word that the host is in:\n\(tree)")
        }
        XCTAssertTrue(text(containing: "Connected to UITestServer").exists, "the sheet does not name the host")
        tap(app.buttons["Show sessions"].firstMatch, "Show sessions")
        XCTAssertTrue(serverRow.waitForExistence(timeout: long), "the added host's session is not listed")
        XCTAssertTrue(macRow.waitForNonExistence(timeout: 5), "showing its sessions still shows the Mac's")
        tap(app.buttons.matching(NSPredicate(format: "identifier == 'host-chip' AND label CONTAINS %@", "All computers")).firstMatch, "All computers")
        XCTAssertTrue(macRow.waitForExistence(timeout: 5), "All computers does not show the Mac's session")
        // Settings → Hosts lists the Mac too, next to the added host.
        tap(element("menu"), "menu")
        tap(app.buttons["menu-hosts"].firstMatch, "Computers in the menu")
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "label == 'UITestServer' AND identifier != 'host-chip'")).firstMatch
            .waitForExistence(timeout: 5), "the menu does not list the added host")
        // The first host by the name its code gives ("Host" when it gives none).
        let ticket = env["MAU_TICKET"] ?? env["TEST_RUNNER_MAU_TICKET"] ?? ""
        let first = ticket.split(separator: "#").dropFirst().first.map(String.init) ?? "Host"
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "label == %@ AND identifier != 'host-chip'", first)).firstMatch.exists,
                      "the menu does not list the first host")
    }
}

extension XCUIElement {
    /// Empties a text field and types `text`.
    func clearAndType(_ text: String) {
        tap()
        if let current = value as? String, !current.isEmpty {
            typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: current.count))
        }
        if !text.isEmpty { typeText(text) }
    }



}
