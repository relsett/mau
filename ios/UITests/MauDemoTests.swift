import XCTest

/// Checks the screens and accessibility identifiers against the built-in demo data
/// (MAU_DEMO=1), so it runs without a Mac host.
@MainActor
final class MauDemoTests: XCTestCase {
    func testAntigravityQuestions() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment = ["MAU_DEMO": "1", "MAU_DEMO_OPEN": "demo:1", "MAU_DEMO_AGY": "1"]
        app.launch()
        let elements = app.descendants(matching: .any)
        XCTAssertTrue(elements["check-computer"].waitForExistence(timeout: 10))
        XCTAssertFalse(elements["choice-1"].exists)
        app.terminate()
        app.launchEnvironment["MAU_DEMO_FORM"] = "1"
        app.launch()
        XCTAssertTrue(elements["form-option-2"].waitForExistence(timeout: 10))
        elements["form-option-2"].tap()
        XCTAssertTrue(elements["form-option-3"].waitForExistence(timeout: 5))
        elements["form-option-1"].tap()
        elements["form-option-3"].tap()
        elements["form-next"].tap()
        XCTAssertTrue(elements["form-option-3"].waitForNonExistence(timeout: 5))
        XCTAssertFalse(elements["check-computer"].exists)
    }

    func testPeerMessageShowsSenderBadge() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment = ["MAU_DEMO": "1", "MAU_DEMO_OPEN": "demo:1", "MAU_DEMO_PEER": "1"]
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let card = app.descendants(matching: .any)["peer-message"]
        XCTAssertTrue(card.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["t77"].exists)
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'DONE [03-dynamic-packages]'")).firstMatch.exists)
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label CONTAINS '<hc'")).firstMatch.exists)
        XCTAssertLessThan(card.frame.minX, app.frame.midX / 2)
        keep("peer-message")
    }

    func testDemoScreens() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()

        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fix flaky login'"))
            .firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        row.tap()

        let choice = app.buttons["choice-1"]
        XCTAssertTrue(choice.waitForExistence(timeout: 5))
        XCTAssertTrue(choice.label.contains("Yes"))

        let field = app.textFields["composer"].exists ? app.textFields["composer"] : app.textViews["composer"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.tap()
        field.typeText("/co")
        XCTAssertTrue(app.buttons["suggestion-/compact"].waitForExistence(timeout: 3))
        app.buttons["suggestion-/compact"].tap()
        app.buttons["send"].tap()
        let sent = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "/compact")).firstMatch
        XCTAssertTrue(sent.waitForExistence(timeout: 5), "the sent message is not in the chat")
        XCTAssertTrue(app.descendants(matching: .any)["outbox-pending"].waitForNonExistence(timeout: 5))

        choice.tap()
        XCTAssertTrue(choice.waitForNonExistence(timeout: 5))

        app.navigationBars.buttons.firstMatch.tap()
        app.buttons["new-session"].tap()
        XCTAssertTrue(app.descendants(matching: .any).matching(identifier: "folder").firstMatch.waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["start"].isEnabled)
    }

    /// Paired, and nothing runs yet: the list says how an agent shows up, in English and
    /// Russian, and its button opens the new session sheet.
    /// What is left of each account, always there; a tap opens every limit, those of an agent
    /// the app does not know too.
    func testLimits() {
        let app = XCUIApplication()
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launch()
        let line = app.buttons["usage"]
        XCTAssertTrue(line.waitForExistence(timeout: 20))
        XCTAssertEqual(line.label, "Left: Claude 39%, Codex 12%, Kimi $12")
        keep("limits-line")
        line.tap()
        let limit = { (text: String) in app.descendants(matching: .any).matching(identifier: "limit").matching(NSPredicate(format: "label CONTAINS %@", text)).firstMatch }
        XCTAssertTrue(limit("5 hours").waitForExistence(timeout: 5))
        XCTAssertTrue(limit("66%").exists)
        XCTAssertTrue(app.staticTexts["Tokens in 7 days"].firstMatch.exists)
        keep("limits-sheet")
        app.swipeUp()
        XCTAssertTrue(limit("K2 · Month").waitForExistence(timeout: 5))
        keep("limits-sheet-down")
        app.buttons["limits-done"].tap()
        XCTAssertTrue(line.waitForExistence(timeout: 5))
    }

    func testEmptyListAfterPairing() {
        continueAfterFailure = false
        for (lang, title, button) in [("en", "No agents yet", "Start agent"), ("ru", "Пока нет агентов", "Запустить агента")] {
            let app = XCUIApplication()
            app.launchEnvironment["MAU_DEMO"] = "1"
            app.launchEnvironment["MAU_DEMO_EMPTY"] = "1"
            app.launchArguments += ["-AppleLanguages", "(\(lang))", "-AppleLocale", lang == "ru" ? "ru_RU" : "en_US"]
            app.launch()
            let empty = app.descendants(matching: .any)["sessions-empty"]
            XCTAssertTrue(empty.waitForExistence(timeout: 10), "no empty state (\(lang))")
            XCTAssertTrue(app.staticTexts[title].exists, "no '\(title)'")
            XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'tmux'")).firstMatch.exists, "no line on how an agent appears (\(lang))")
            let start = app.buttons["empty-start"]
            XCTAssertTrue(start.exists, "no way to start an agent (\(lang))")
            XCTAssertEqual(start.label, button)
            keep("empty-\(lang)")
            start.tap()
            XCTAssertTrue(app.buttons["start"].waitForExistence(timeout: 5), "the new session sheet did not open (\(lang))")
            XCTAssertEqual(app.buttons["start"].label, button)
            app.terminate()
        }
    }

    /// The files an agent made: a card under its message opens one, and the session's list has them all.
    func testAgentFiles() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launch()

        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Release notes'"))
            .firstMatch
        // Further down Recent, whichever tab the last run left picked.
        XCTAssertTrue(app.buttons["tab-recent"].waitForExistence(timeout: 10))
        app.buttons["tab-recent"].tap()
        for _ in 0..<4 where !row.isHittable { app.swipeUp() }
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        row.tap()

        let card = app.buttons.matching(identifier: "file-card").firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 5), "no card for the files the message names")
        XCTAssertEqual(app.buttons.matching(identifier: "file-card").count, 2)
        keep("files-1-cards")
        card.tap()
        XCTAssertTrue(app.staticTexts["Mau 2.4"].waitForExistence(timeout: 5), "the Markdown file did not open")
        XCTAssertTrue(app.buttons["file-share"].exists)
        keep("files-2-markdown")
        app.buttons["Done"].tap()

        // The session's files are in its title menu.
        app.buttons["session-header"].tap()
        app.buttons["session-files"].tap()
        let files = app.descendants(matching: .any).matching(identifier: "session-file")
        XCTAssertTrue(files.firstMatch.waitForExistence(timeout: 5))
        XCTAssertEqual(files.count, 2)
        keep("files-3-list")
        files.firstMatch.tap()
        XCTAssertTrue(app.webViews.staticTexts["Mau 2.4"].waitForExistence(timeout: 15), "the page did not open")
        keep("files-4-page")
        // Nothing from the web until asked: then the page loads again, and the button goes.
        let remote = app.buttons["file-remote"]
        XCTAssertTrue(remote.exists, "no button to load from the web")
        remote.tap()
        XCTAssertTrue(remote.waitForNonExistence(timeout: 5))
        XCTAssertTrue(app.webViews.staticTexts["Mau 2.4"].waitForExistence(timeout: 15), "the page did not open again")
    }

    /// A command the agent asks you to run (`! command`) has a button that sends it; a long
    /// press on a message copies all of it or opens it to select a part.
    func testRunCommandAndCopy() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launch()

        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Release notes'"))
            .firstMatch
        XCTAssertTrue(app.buttons["tab-recent"].waitForExistence(timeout: 10))
        app.buttons["tab-recent"].tap()
        for _ in 0..<4 where !row.isHittable { app.swipeUp() }
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        row.tap()

        // The block's command and the one in the text; not the template.
        let run = app.buttons.matching(identifier: "run-command")
        XCTAssertTrue(run.firstMatch.waitForExistence(timeout: 5), "no run button")
        XCTAssertEqual(run.count, 2)
        keep("run-1-buttons")
        run.firstMatch.tap()
        // A block that is only the command shows as its button, not as text too: the one text
        // is your message, at the end.
        let texts = app.staticTexts.matching(NSPredicate(format: "label == '! scripts/publish-notes 2.4'"))
        let one = expectation(for: NSPredicate(format: "count == 1"), evaluatedWith: texts)
        XCTAssertEqual(XCTWaiter.wait(for: [one], timeout: 5), .completed, "the command was not sent, or its block still shows")
        let sent = texts.element(boundBy: 0)
        keep("run-2-sent")
        // Sent once; again only when asked.
        run.firstMatch.tap()
        XCTAssertTrue(app.buttons["Run Again"].waitForExistence(timeout: 5), "a second tap ran it without asking")
        keep("run-2b-again")
        app.buttons["Run Again"].tap()
        let two = expectation(for: NSPredicate(format: "count == 2"), evaluatedWith: texts)
        XCTAssertEqual(XCTWaiter.wait(for: [two], timeout: 5), .completed, "Run Again did not send it")

        // Your message: copy.
        sent.press(forDuration: 1.2)
        XCTAssertTrue(app.buttons["Copy"].waitForExistence(timeout: 5), "no menu on your message")
        app.buttons["Copy"].tap()

        // The agent's: select a part of it.
        let message = app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'To put the page online'")).firstMatch
        XCTAssertTrue(message.waitForExistence(timeout: 5))
        message.press(forDuration: 1.2)
        XCTAssertTrue(app.buttons["Select Text"].waitForExistence(timeout: 5), "no menu on the agent's message")
        keep("run-3-menu")
        app.buttons["Select Text"].tap()
        let text = app.textViews["select-text"]
        XCTAssertTrue(text.waitForExistence(timeout: 5))
        XCTAssertTrue((text.value as? String ?? "").contains("! scripts/publish-notes 2.4"))
        XCTAssertFalse((text.value as? String ?? "").contains("```"), "the Markdown marks came along")
        keep("run-4-select")
        app.buttons["Done"].tap()
        XCTAssertFalse(text.waitForExistence(timeout: 2))
    }

    /// A file in a folder macOS keeps from the host (Documents): the phone says what to do on the Mac.
    func testFileMacOSKeepsOut() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_KEPT_OUT"] = "1"
        app.launch()

        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Release notes'"))
            .firstMatch
        XCTAssertTrue(app.buttons["tab-recent"].waitForExistence(timeout: 10))
        app.buttons["tab-recent"].tap()
        for _ in 0..<4 where !row.isHittable { app.swipeUp() }
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        row.tap()

        let card = app.buttons.matching(identifier: "file-card").firstMatch
        XCTAssertTrue(card.waitForExistence(timeout: 5))
        card.tap()
        XCTAssertTrue(app.descendants(matching: .any)["file-failed"].waitForExistence(timeout: 5), "the refusal did not show")
        let advice = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Full Disk Access' AND label CONTAINS '/Users/me/.local/bin/mau-host'")).firstMatch
        XCTAssertTrue(advice.exists, "no advice to give the host Full Disk Access")
        keep("files-kept-out")
    }

    /// Recent on the left, then a tab for each holder; only a holder's tab lists
    /// its workspaces, and the tab you pick is the one the app opens with next time. (Recent being
    /// the first one shown is the default of `SessionsView.tab`: other tests here leave Herdr
    /// picked.)
    func testRecentAndWorkspaces() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let recent = app.buttons["tab-recent"], spaces = app.buttons["tab-herdr"]
        XCTAssertTrue(recent.waitForExistence(timeout: 10))
        XCTAssertLessThan(recent.frame.minX, spaces.frame.minX, "Recent is not on the left")
        // Herdr only: no tab for a holder with no sessions.
        XCTAssertFalse(app.buttons["tab-tmux"].exists, "a tab for tmux without its sessions")
        // A workspace's row: only a holder's tab has them (below the sections on top: scroll to it).
        let group = app.descendants(matching: .any).matching(identifier: "workspace").firstMatch
        let row = app.descendants(matching: .any)["session-row"]
        func findGroup() -> Bool {
            for _ in 0..<4 where !group.waitForExistence(timeout: 2) { app.swipeUp() }
            return group.exists
        }
        recent.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        let titles = ["Waiting for you", "New replies", "Working", "Others"]
        var previous: XCUIElement?
        for title in titles {
            let header = app.staticTexts[title]
            if !header.exists { app.swipeUp() }
            XCTAssertTrue(header.waitForExistence(timeout: 3), "Recent lacks \(title)")
            if let previous, previous.exists { XCTAssertLessThan(previous.frame.minY, header.frame.minY) }
            previous = header
        }
        XCTAssertFalse(findGroup(), "Recent lists workspaces")
        app.swipeDown(); app.swipeDown()
        spaces.tap()
        XCTAssertTrue(spaces.isSelected)
        XCTAssertTrue(findGroup(), "Herdr does not group")
        // Kept for the next launch.
        app.terminate()
        app.launch()
        XCTAssertTrue(spaces.waitForExistence(timeout: 10))
        XCTAssertTrue(spaces.isSelected, "the tab picked is not kept")
        XCTAssertTrue(findGroup(), "Herdr not shown again")
        app.swipeDown(); app.swipeDown()
        recent.tap()
        XCTAssertTrue(recent.isSelected)
    }

    /// A holder's tab lists its workspaces; one opens only its own sessions on a screen of its own,
    /// which keeps the row you were at through a chat and back, and through going back to the list.
    func testKeepsPlaceInLongWorkspace() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_MANY"] = "1"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let recent = app.buttons["tab-recent"], herdr = app.buttons["tab-herdr"]
        XCTAssertTrue(herdr.waitForExistence(timeout: 10))
        herdr.tap()
        let rows = app.descendants(matching: .any).matching(identifier: "session-row")
        func row(_ title: String) -> XCUIElement {
            rows.matching(NSPredicate(format: "label CONTAINS %@", title)).firstMatch
        }
        let mau = app.descendants(matching: .any).matching(identifier: "workspace")
            .matching(NSPredicate(format: "label BEGINSWITH 'Mau'")).firstMatch
        for _ in 0..<4 where !(mau.exists && mau.isHittable) { app.swipeUp() }
        XCTAssertTrue(mau.isHittable, "no Mau workspace")
        XCTAssertEqual(app.descendants(matching: .any).matching(identifier: "workspace").count, 3)
        mau.tap()
        XCTAssertTrue(herdr.waitForNonExistence(timeout: 5), "the workspace did not open")
        XCTAssertTrue(row("Fix flaky login").waitForExistence(timeout: 5))
        XCTAssertFalse(row("Release notes").exists, "a session of Notes in Mau")
        let deep = row("Notes #20")
        let searchTop = app.searchFields.firstMatch.exists ? app.searchFields.firstMatch.frame.minY : app.frame.maxY
        for _ in 0..<8 where !deep.exists || !deep.isHittable || deep.frame.maxY > searchTop - 24 {
            app.swipeUp(velocity: .slow)
        }
        XCTAssertTrue(deep.isHittable)
        let y = deep.frame.minY
        let back = app.navigationBars.buttons.element(boundBy: 0)
        deep.tap()
        XCTAssertTrue(back.waitForExistence(timeout: 5))
        back.tap()
        XCTAssertTrue(deep.waitForExistence(timeout: 5))
        XCTAssertEqual(deep.frame.minY, y, accuracy: 3)
        // Back to the list, and in again.
        back.tap()
        XCTAssertTrue(herdr.waitForExistence(timeout: 5))
        XCTAssertTrue(mau.waitForExistence(timeout: 5))
        mau.tap()
        XCTAssertTrue(deep.waitForExistence(timeout: 5))
        XCTAssertEqual(deep.frame.minY, y, accuracy: 3)
        back.tap()
        XCTAssertTrue(recent.waitForExistence(timeout: 5))
        recent.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        XCTAssertTrue(recent.wait(for: \.isSelected, toEqual: true, timeout: 4))
    }

    /// Sessions in Herdr and in tmux: a tab for each, each holding only its own sessions in its
    /// own groups (tmux's by its session's name), Recent with all of them; a holder hidden in
    /// Settings leaves the tabs and Recent, and the last one shown can't be hidden.
    func testHolderTabs() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_TMUX"] = "1"
        // Not as launch arguments: those would win over what the app keeps.
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let herdr = app.buttons["tab-herdr"], tmux = app.buttons["tab-tmux"]
        let tmuxSwitch = app.switches["holder-tmux"], herdrSwitch = app.switches["holder-herdr"]
        func flip(_ toggle: XCUIElement) { toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap() }
        XCTAssertTrue(herdr.waitForExistence(timeout: 10))
        if !tmux.exists {
            // A run before stopped with tmux hidden.
            app.buttons["menu"].tap()
            XCTAssertTrue(tmuxSwitch.waitForExistence(timeout: 5))
            flip(tmuxSwitch)
            app.buttons["settings-done"].tap()
        }
        XCTAssertTrue(tmux.waitForExistence(timeout: 10), "no tab for tmux")
        app.buttons["tab-recent"].tap()
        XCTAssertLessThan(herdr.frame.minX, tmux.frame.minX, "Herdr's tab is not before tmux's")
        func row(_ title: String) -> XCUIElement {
            app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS %@", title)).firstMatch
        }
        func workspace(_ name: String) -> XCUIElement {
            app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'workspace' AND label CONTAINS %@", name)).firstMatch
        }
        // The quiet tmux card lives in Others, below the three sections on top.
        func recentHasTmux() -> Bool {
            let backup = row("Nightly backup")
            for _ in 0..<3 where !backup.exists { app.swipeUp(velocity: .slow) }
            return backup.exists
        }
        XCTAssertTrue(row("Fix flaky login").waitForExistence(timeout: 10), "Recent leaves Herdr out")
        XCTAssertTrue(recentHasTmux(), "Recent leaves tmux out")
        app.swipeDown()
        tmux.tap()
        XCTAssertTrue(workspace("ops").waitForExistence(timeout: 10), "tmux's session is not a workspace")
        XCTAssertFalse(row("Fix flaky login").exists, "Herdr's session in tmux's tab")
        workspace("ops").tap()
        XCTAssertTrue(row("Disk usage").waitForExistence(timeout: 5), "tmux's workspace is missing a session")
        XCTAssertFalse(row("Fix flaky login").exists, "Herdr's session in tmux's workspace")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(herdr.waitForExistence(timeout: 5))
        herdr.tap()
        XCTAssertTrue(row("Fix flaky login").waitForExistence(timeout: 10))
        XCTAssertFalse(row("Nightly backup").exists, "tmux's session in Herdr's tab")

        // Hide tmux.
        app.buttons["menu"].tap()
        XCTAssertTrue(tmuxSwitch.waitForExistence(timeout: 5), "no switch for tmux in Settings")
        flip(tmuxSwitch)
        XCTAssertEqual(tmuxSwitch.value as? String, "0")
        XCTAssertFalse(herdrSwitch.isEnabled, "the last holder shown can be hidden")
        app.buttons["settings-done"].tap()
        XCTAssertTrue(herdr.waitForExistence(timeout: 5))
        XCTAssertFalse(tmux.exists, "a hidden holder keeps its tab")
        app.buttons["tab-recent"].tap()
        XCTAssertTrue(row("Fix flaky login").waitForExistence(timeout: 10))
        XCTAssertFalse(recentHasTmux(), "a hidden holder's session in Recent")
        // Shown again, for the next run.
        app.buttons["menu"].tap()
        XCTAssertTrue(tmuxSwitch.waitForExistence(timeout: 5))
        flip(tmuxSwitch)
        app.buttons["settings-done"].tap()
        XCTAssertTrue(tmux.waitForExistence(timeout: 5), "tmux's tab is not back")
    }

    /// Five tabs (Recent and four holders) keep full labels and scroll sideways instead of crowding.
    func testManyHolderTabsScrollWithoutCrowding() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_HOLDERS"] = "1"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()

        let ids = ["tab-recent", "tab-herdr", "tab-herdr-gui", "tab-codex-app", "tab-tmux"]
        let buttons = ids.map { app.buttons[$0] }
        for b in buttons { XCTAssertTrue(b.waitForExistence(timeout: 10), "missing \(b.identifier)") }
        let strip = app.descendants(matching: .any)["sessions-tab"]
        for i in 0..<(buttons.count - 1) {
            XCTAssertLessThanOrEqual(buttons[i].frame.maxX, buttons[i + 1].frame.minX,
                                     "\(ids[i]) overlaps \(ids[i + 1])")
        }
        XCTAssertGreaterThan(buttons[2].frame.width, 90, "Herdr GUI tab was squeezed: \(buttons[2].frame)")
        keep("many-tabs-start")

        let tmux = app.buttons["tab-tmux"]
        for _ in 0..<3 where !tmux.isHittable { strip.swipeLeft() }
        XCTAssertTrue(tmux.isHittable, "tmux tab never scrolled into reach")
        tmux.tap()
        let ops = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'workspace' AND label CONTAINS 'ops'")).firstMatch
        XCTAssertTrue(ops.waitForExistence(timeout: 5), "tmux tab did not open")
        keep("many-tabs-tmux")

        let recent = app.buttons["tab-recent"]
        for _ in 0..<3 where !recent.isHittable { strip.swipeRight() }
        recent.tap()
        let login = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fix flaky login'")).firstMatch
        XCTAssertTrue(login.waitForExistence(timeout: 5), "Recent tab did not return")
    }

    /// Scrolling up and down on a holder tab leaves no extra gap below the tab strip, and
    /// pressing and dragging across the native segmented control switches tabs with the lens.
    func testTabsPressDragAndScrollKeepsHeaderFlush() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_HOLDERS"] = "1"
        app.launchEnvironment["MAU_DEMO_MANY"] = "1"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()

        let nav = app.navigationBars.firstMatch
        let strip = app.descendants(matching: .any)["sessions-tab"]
        let herdr = app.buttons["tab-herdr"]
        XCTAssertTrue(herdr.waitForExistence(timeout: 10))
        herdr.tap()

        // Tab strip stays flush below the inline navigation bar through scroll up and down.
        let stripY = strip.frame.minY
        XCTAssertEqual(stripY, nav.frame.maxY, accuracy: 2, "gap between nav bar and tab strip")
        let firstRow = app.descendants(matching: .any).matching(identifier: "session-row").firstMatch
        XCTAssertTrue(firstRow.waitForExistence(timeout: 5))
        let topRowY = firstRow.frame.minY
        app.swipeUp()
        app.swipeDown()
        app.swipeDown()
        XCTAssertEqual(strip.frame.minY, stripY, accuracy: 1, "tab strip shifted after scroll")
        XCTAssertEqual(firstRow.frame.minY, topRowY, accuracy: 2, "top row shifted after scrolling back up")

        // Herdr GUI stays snug below the tab strip without extra section top padding.
        let gui = app.buttons["tab-herdr-gui"]
        gui.tap()
        let group = app.descendants(matching: .any).matching(identifier: "workspace").firstMatch
        XCTAssertTrue(group.waitForExistence(timeout: 5))
        let guiGroupY = group.frame.minY
        app.swipeUp()
        app.swipeDown()
        XCTAssertEqual(strip.frame.minY, stripY, accuracy: 1)
        XCTAssertEqual(group.frame.minY, guiGroupY, accuracy: 2)

        // Press-and-hold on the tab strip and drag to Codex with the native Liquid Glass lens.
        let codex = app.buttons["tab-codex-app"]
        XCTAssertTrue(codex.exists)
        gui.press(forDuration: 0.35, thenDragTo: codex)
        XCTAssertTrue(codex.wait(for: \.isSelected, toEqual: true, timeout: 4),
                      "press-and-drag did not switch to Codex")

        // Reset persisted tab choice so subsequent demo tests start on Recent.
        let recent = app.buttons["tab-recent"]
        for _ in 0..<3 where !recent.isHittable { strip.swipeRight() }
        recent.tap()
        XCTAssertTrue(recent.wait(for: \.isSelected, toEqual: true, timeout: 4))
    }

    /// The computer stops answering: a card with the sleeping cat says so over the list.
    func testOfflineCardWhenTheComputerStopsAnswering() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_LOST"] = "1"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let card = app.descendants(matching: .any)["offline-card"]
        XCTAssertTrue(card.waitForExistence(timeout: 30), "no card when the computer stopped answering")
        XCTAssertTrue(app.staticTexts["Can't reach the computer"].exists, "missing offline card title")
        let retry = app.buttons["try-again"]
        XCTAssertTrue(retry.exists, "no Try again button on offline card")
        keep("offline-card")
        retry.tap()
        XCTAssertTrue(card.waitForNonExistence(timeout: 5), "Try again did not start reconnecting")
    }

    /// The session waiting for you says so on its card; a working one has its plan's step in
    /// the working line (no plan card of its own), Stop beside it, the steps on a tap.
    func testWaitingCardAndThePlanInTheWorkingLine() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let waiting = app.staticTexts["Waiting for an answer"]
        XCTAssertTrue(waiting.waitForExistence(timeout: 10), "the waiting card does not say so")
        // The cats stand for the status to VoiceOver too.
        let asking = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fix flaky login'")).firstMatch
        XCTAssertTrue(asking.label.contains("Waiting for you"), "row: \(asking.label)")
        let busy = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Migrate settings'")).firstMatch
        XCTAssertTrue(busy.label.contains("Working"), "row: \(busy.label)")
        let done = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Speed up search'")).firstMatch
        XCTAssertTrue(done.label.contains("Finished"), "a reply not read has the dozing cat: \(done.label)")
        keep("waiting-card")

        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Migrate settings'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        row.tap()
        let working = app.descendants(matching: .any)["working"]
        XCTAssertTrue(working.waitForExistence(timeout: 10))
        let step = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'plan' AND label CONTAINS '/4 · '")).firstMatch
        XCTAssertTrue(step.waitForExistence(timeout: 5), "no plan step in the working line")
        XCTAssertTrue(working.buttons["stop"].exists, "no Stop beside it")
        XCTAssertEqual(app.buttons.matching(identifier: "plan").count, 1, "a plan card besides the working line")
        app.buttons["plan"].tap()
        XCTAssertTrue(app.descendants(matching: .any)["plan-steps"].waitForExistence(timeout: 5), "the steps did not open")
        keep("working-line-plan")
    }

    /// A working session says "Working…" in its own words, not the agent's status line, and its
    /// long title stays clear of the back button.
    func testWorkingSaysItsOwnWordsAndTheTitleFits() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_OPEN"] = "demo:2"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let working = app.descendants(matching: .any)["working"]
        XCTAssertTrue(working.waitForExistence(timeout: 10))
        let words = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Working…'")).firstMatch
        XCTAssertTrue(words.exists, "no 'Working…' on the card")
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Working 42s'")).firstMatch.exists,
                       "the agent's own status line is on screen")
        let back = app.navigationBars.buttons.firstMatch
        let header = app.descendants(matching: .any)["session-header"]
        XCTAssertTrue(header.exists)
        XCTAssertGreaterThanOrEqual(header.frame.minX, back.frame.maxX, "the title runs under the back button")
        keep("working-title")
    }

    private func keep(_ name: String) {
        let a = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }

    /// Without a Mac (App Review): the first screen offers the demo, and so does the pairing
    /// screen after it; the demo leads back to pairing. Run on a simulator never paired. Any
    /// MAU_ variable keeps the statistics off.
    func testTryTheDemoFromPairing() {
        let app = XCUIApplication()
        app.launchEnvironment["MAU_UITEST"] = "1"
        app.launchEnvironment["MAU_SHOW_GUIDE"] = "1"
        app.launch()
        XCTAssertTrue(app.buttons["guide-demo"].waitForExistence(timeout: 10), "no demo on the first screen (paired already?)")
        app.buttons["guide-skip"].tap()
        let demo = app.buttons["try-demo"]
        XCTAssertTrue(demo.waitForExistence(timeout: 5), "no demo on the pairing screen")
        let note = app.descendants(matching: .any)["relay-price-note"]
        XCTAssertTrue(note.exists, "no word on the relay's price")
        XCTAssertTrue(note.label.contains("14"), "the trial's length is not on the pairing screen: \(note.label)")
        demo.tap()
        XCTAssertTrue(app.descendants(matching: .any)["demo-banner"].waitForExistence(timeout: 5), "no demo banner")
        // App Review's way to the purchase: the relay screen says where the demo stands, no error.
        app.buttons["menu"].tap()
        XCTAssertTrue(app.descendants(matching: .any)["menu-privacy"].waitForExistence(timeout: 5), "no privacy policy in Settings")
        app.buttons["menu-relays"].tap()
        let standing = app.staticTexts["relay-standing"]
        for _ in 0..<3 where !standing.exists { app.swipeUp() }
        XCTAssertTrue(standing.waitForExistence(timeout: 5), "no standing on the relay screen")
        XCTAssertEqual(standing.label, String(localized: "Free for 14 days"))
        XCTAssertTrue(app.buttons["relay-buy"].exists)
        app.buttons["Done"].tap()
        let row = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Fix flaky login'")).firstMatch
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        row.tap()
        XCTAssertTrue(app.buttons["choice-1"].waitForExistence(timeout: 5), "demo session did not open")
        app.navigationBars.buttons.firstMatch.tap()
        app.buttons["leave-demo"].tap()
        XCTAssertTrue(app.buttons["try-demo"].waitForExistence(timeout: 5), "not back on the pairing screen")
    }

    /// The first launch: three pages, the install command to copy, and the last page's Scan QR
    /// opens the scanner over the pairing screen. Closed once, it does not come back by itself.
    func testGuideOnFirstLaunch() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_UITEST"] = "1"
        app.launchEnvironment["MAU_SHOW_GUIDE"] = "1"
        app.launch()
        let next = app.buttons["guide-next"]
        XCTAssertTrue(next.waitForExistence(timeout: 10), "no guide on the first launch")
        XCTAssertTrue(app.buttons["guide-demo"].exists, "no demo on the first page")
        keep("guide-1")
        next.tap()
        let command = app.staticTexts["guide-command"]
        XCTAssertTrue(command.waitForExistence(timeout: 5), "no install command")
        XCTAssertTrue(command.label.contains("install.sh | sh"))
        XCTAssertTrue(app.buttons["guide-copy"].exists)
        XCTAssertTrue(app.buttons["guide-share"].exists)
        app.buttons["guide-copy"].tap()
        keep("guide-2")
        app.buttons["guide-next"].tap()
        let scan = app.buttons["guide-scan"]
        XCTAssertTrue(scan.waitForExistence(timeout: 5), "no Scan QR on the last page")
        keep("guide-3")
        scan.tap()
        // The scanner over the pairing screen (the simulator has no camera: it says so), with
        // the code to paste instead.
        let close = app.buttons["scanner-close"]
        XCTAssertTrue(close.waitForExistence(timeout: 10), "Scan QR did not open the scanner")
        XCTAssertTrue(app.buttons["paste-code"].exists, "no Paste in the scanner")
        close.tap()
        XCTAssertTrue(app.buttons["scan-qr"].waitForExistence(timeout: 5), "not on the pairing screen")
        // Seen: the next launch goes straight to pairing.
        app.terminate()
        app.launchEnvironment["MAU_SHOW_GUIDE"] = nil
        app.launch()
        XCTAssertTrue(app.buttons["scan-qr"].waitForExistence(timeout: 10), "no pairing screen on the next launch")
        XCTAssertFalse(app.buttons["guide-next"].exists, "the guide came back")
    }

    /// The guide from Settings, over the sessions: it only shows, and closes.
    func testGuideFromTheMenu() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launch()
        XCTAssertTrue(app.buttons["menu"].waitForExistence(timeout: 10))
        app.buttons["menu"].tap()
        app.buttons["menu-guide"].tap()
        XCTAssertTrue(app.buttons["guide-next"].waitForExistence(timeout: 5), "no guide from the menu")
        XCTAssertFalse(app.buttons["guide-demo"].exists, "the demo offered over the sessions")
        app.buttons["guide-next"].tap()
        app.buttons["guide-next"].tap()
        let done = app.buttons["guide-done"]
        XCTAssertTrue(done.waitForExistence(timeout: 5), "no Done on the last page")
        done.tap()
        XCTAssertTrue(app.buttons["settings-done"].waitForExistence(timeout: 5), "the guide did not close")
        app.buttons["settings-done"].tap()
        XCTAssertTrue(app.buttons["new-session"].waitForExistence(timeout: 5), "Settings did not close")
    }

    /// OpenRouter is chosen only after saying where recordings go: Cancel keeps Whisper.
    func testVoiceAsksBeforeOpenRouter() {
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_VOICE_FRESH"] = "1"
        app.launch()
        XCTAssertTrue(app.buttons["menu"].waitForExistence(timeout: 10))
        app.buttons["menu"].tap()
        app.buttons["menu-voice"].tap()
        let picker = app.descendants(matching: .any)["voice-engine"]
        XCTAssertTrue(picker.waitForExistence(timeout: 5))
        let local = picker.buttons.element(boundBy: 0), cloud = picker.buttons.element(boundBy: 2)
        XCTAssertTrue(local.isSelected)
        cloud.tap()
        XCTAssertTrue(app.buttons["voice-cloud-cancel"].firstMatch.waitForExistence(timeout: 5), "no question before OpenRouter")
        app.buttons["voice-cloud-cancel"].firstMatch.tap()
        XCTAssertTrue(local.isSelected, "Cancel did not keep Whisper")
        XCTAssertFalse(app.descendants(matching: .any)["voice-key"].exists)
        cloud.tap()
        app.buttons["voice-cloud-agree"].firstMatch.tap()
        XCTAssertTrue(app.descendants(matching: .any)["voice-key"].waitForExistence(timeout: 5), "OpenRouter not chosen")
        XCTAssertTrue(app.descendants(matching: .any)["voice-cloud-note"].exists, "no word on where recordings go")
        // Asked once only.
        local.tap()
        cloud.tap()
        XCTAssertFalse(app.buttons["voice-cloud-cancel"].firstMatch.waitForExistence(timeout: 2), "asked again")
        local.tap()
        app.buttons["voice-done"].tap()
    }

    /// On the computer: chosen in Voice (Whisper's download goes, as it is not needed), a take
    /// waits while the demo's computer gets its speech model ready, then its text is sent. A new
    /// phone starts on the phone's own Whisper. In English and Russian, back on the phone after.
    func testDictationOnTheComputer() {
        continueAfterFailure = false
        for (lang, said) in [("en", "read on the computer"), ("ru", "прочитано на компьютере")] {
            let app = XCUIApplication()
            app.launchEnvironment["MAU_DEMO"] = "1"
            app.launchEnvironment["MAU_VOICE_FRESH"] = "1"
            app.launchEnvironment["MAU_FAKE_DICTATION"] = "\(said)|2|3"
            app.launchArguments += ["-AppleLanguages", "(\(lang))", "-AppleLocale", lang == "ru" ? "ru_RU" : "en_US"]
            app.launch()
            XCTAssertTrue(app.buttons["menu"].waitForExistence(timeout: 10))
            app.buttons["menu"].tap()
            app.buttons["menu-voice"].tap()
            let picker = app.descendants(matching: .any)["voice-engine"]
            XCTAssertTrue(picker.waitForExistence(timeout: 5))
            let local = picker.buttons.element(boundBy: 0), computer = picker.buttons.element(boundBy: 1)
            XCTAssertTrue(local.isSelected, "a new phone is not on its own Whisper (\(lang))")
            XCTAssertEqual(computer.label, lang == "ru" ? "На компьютере" : "On computer")
            computer.tap()
            XCTAssertTrue(computer.isSelected)
            XCTAssertFalse(app.buttons["voice-download"].exists, "the phone's model shows for the computer")
            XCTAssertFalse(app.staticTexts["Whisper"].exists, "the phone's model shows for the computer")
            XCTAssertTrue(app.switches["voice-send-at-once"].exists)
            keep("voice-computer-\(lang)")
            // Done closes Settings too.
            app.buttons["voice-done"].tap()

            let row = app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'session-row'")).firstMatch
            XCTAssertTrue(row.waitForExistence(timeout: 10))
            row.tap()
            XCTAssertTrue(app.buttons["mic"].waitForExistence(timeout: 5), "no microphone (\(lang))")
            app.buttons["mic"].tap()
            XCTAssertTrue(app.descendants(matching: .any)["recording"].waitForExistence(timeout: 5), "not recording")
            app.buttons["dictation-done"].tap()
            let ready = app.staticTexts["computer-preparing"]
            XCTAssertTrue(ready.waitForExistence(timeout: 3), "no word of the computer getting ready (\(lang))")
            XCTAssertTrue(ready.label.hasPrefix(lang == "ru" ? "Компьютер готовит модель речи…" : "Getting the speech model ready on your computer…"), ready.label)
            XCTAssertTrue(ready.label.hasSuffix("%"), ready.label)
            keep("dictation-computer-ready-\(lang)")
            XCTAssertTrue(ready.waitForNonExistence(timeout: 6), "the computer stays getting ready")
            XCTAssertTrue(app.buttons["transcribe-cancel"].exists, "not transcribing after getting ready")
            let sent = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", said)).firstMatch
            XCTAssertTrue(sent.waitForExistence(timeout: 8), "the computer's text was not sent (\(lang))")

            app.navigationBars.buttons.firstMatch.tap()
            app.buttons["menu"].tap()
            app.buttons["menu-voice"].tap()
            XCTAssertTrue(picker.waitForExistence(timeout: 5))
            local.tap()
            app.buttons["voice-done"].tap()
            app.terminate()
        }
    }

    /// Codex Desktop is a place for Codex, offered only when its models come from the host.
    /// Starting it uses its own models, no Herdr workspace or terminal Codex conversation, and
    /// survives losing it.
    func testNewSessionCodexApp() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_CODEX_APP"] = "1"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let plus = app.buttons["new-session"]
        XCTAssertTrue(plus.waitForExistence(timeout: 10))
        plus.tap()

        let codex = app.buttons["agent-codex"]
        XCTAssertTrue(codex.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["agent-codex-app"].exists, "Codex app is still an agent")
        // The Codex app is a place for Codex only, the first on its switch.
        let inApp = app.buttons["holder-codex-app"]
        let inHerdr = app.buttons["holder-herdr"]
        app.buttons["agent-claude"].tap()
        XCTAssertTrue(inHerdr.waitForExistence(timeout: 5), "no switch of places")
        XCTAssertFalse(inApp.exists, "Claude in the Codex app")
        codex.tap()
        XCTAssertTrue(inApp.waitForExistence(timeout: 5), "the Codex app is not a place for Codex")
        XCTAssertLessThan(inApp.frame.minX, inHerdr.frame.minX, "the Codex app is not first")
        // In a terminal: its spaces and its own past conversations.
        inHerdr.tap()
        let place = app.descendants(matching: .any)["space"]
        XCTAssertTrue(place.waitForExistence(timeout: 5), "no Workspace row for terminal Codex")
        let terminalPast = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'past-session' AND label CONTAINS 'Migrate settings screen'")).firstMatch
        XCTAssertTrue(terminalPast.waitForExistence(timeout: 5), "no terminal Codex conversation in the demo")
        func shown(_ e: XCUIElement) -> String { "\(e.label) \(e.value as? String ?? "")" }
        inApp.tap()
        XCTAssertTrue(inApp.isSelected, "the Codex app is not picked")
        XCTAssertTrue(place.waitForNonExistence(timeout: 5), "a space for the Codex app")
        XCTAssertTrue(terminalPast.waitForNonExistence(timeout: 5), "terminal Codex conversation offered under Codex app")
        // Claude has no Codex app; back on Codex it is picked still.
        app.buttons["agent-claude"].tap()
        XCTAssertTrue(inApp.waitForNonExistence(timeout: 5), "Claude in the Codex app")
        codex.tap()
        XCTAssertTrue(inApp.waitForExistence(timeout: 5))
        XCTAssertTrue(inApp.isSelected, "the picked place was lost")
        let model = app.descendants(matching: .any)["model"]
        XCTAssertTrue(model.waitForExistence(timeout: 5), "no Codex app Model row")
        model.tap()
        let rows = app.descendants(matching: .any).matching(identifier: "model-row")
        let appModel = rows.matching(NSPredicate(format: "label CONTAINS 'GPT-6-App'")).firstMatch
        XCTAssertTrue(appModel.waitForExistence(timeout: 5), "Codex app's model is not listed")
        XCTAssertFalse(rows.matching(NSPredicate(format: "label CONTAINS 'GPT-6-Astra'")).firstMatch.exists, "terminal Codex's model in Codex app's list")
        XCTAssertFalse(rows.matching(NSPredicate(format: "label CONTAINS 'Sonnet'")).firstMatch.exists, "Claude's model in Codex app's list")
        appModel.tap()
        XCTAssertTrue(model.waitForExistence(timeout: 5))
        XCTAssertTrue(shown(model).contains("GPT-6-App"), "the Codex app model is not shown: \(shown(model))")

        XCTAssertTrue(app.descendants(matching: .any)["folder"].firstMatch.waitForExistence(timeout: 5))
        let start = app.buttons["start"]
        XCTAssertTrue(start.isEnabled)
        start.tap()
        XCTAssertTrue(app.descendants(matching: .any)["bottom-bar"].waitForExistence(timeout: 5), "Codex app session did not open")
        app.navigationBars.buttons.firstMatch.tap()
        app.buttons["tab-recent"].tap()
        let created = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'mau · Codex'")).firstMatch
        let labels = app.descendants(matching: .any).matching(identifier: "session-row").allElementsBoundByIndex.map(\.label)
        XCTAssertTrue(created.waitForExistence(timeout: 5), "the new session is not listed: \(labels)")
        app.buttons["tab-codex-app"].tap()
        // Its workspace, then the session in it.
        let workspace = app.descendants(matching: .any).matching(identifier: "workspace").firstMatch
        XCTAssertTrue(workspace.waitForExistence(timeout: 5), "no workspace under the Codex app holder")
        workspace.tap()
        let holderRow = app.descendants(matching: .any).matching(identifier: "session-row").firstMatch
        XCTAssertTrue(holderRow.waitForExistence(timeout: 5), "the new session is not under the Codex app holder")
        XCTAssertTrue(holderRow.label.contains("Codex"), "wrong holder row: \(holderRow.label)")

        // The place is remembered, but a computer without Codex Desktop does not list it: Codex
        // starts where the computer has room.
        app.terminate()
        app.launchEnvironment["MAU_DEMO_CODEX_APP"] = nil
        app.launch()
        XCTAssertTrue(plus.waitForExistence(timeout: 10))
        plus.tap()
        XCTAssertTrue(codex.waitForExistence(timeout: 5))
        XCTAssertTrue(place.waitForExistence(timeout: 5), "Codex has no place without its app")
        XCTAssertTrue(codex.isSelected, "Codex was not kept")
        XCTAssertFalse(inApp.exists, "a missing Codex app is still a place")
    }

    /// Where a new session opens: the list's tab picks the holder on the switch under the
    /// agents; a Herdr's spaces are a list with a new one last, which asks its name; the folder
    /// follows the space, and stays where there is none to follow.
    func testNewSessionWhere() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_TMUX"] = "1"
        app.launchArguments += ["-AppleLanguages", "(en)", "-AppleLocale", "en_US"]
        app.launch()
        let tmux = app.buttons["tab-tmux"]
        XCTAssertTrue(app.buttons["tab-herdr"].waitForExistence(timeout: 10))
        if !tmux.exists {
            // A run before stopped with tmux hidden.
            app.buttons["menu"].tap()
            let toggle = app.switches["holder-tmux"]
            XCTAssertTrue(toggle.waitForExistence(timeout: 5))
            toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.92, dy: 0.5)).tap()
            app.buttons["settings-done"].tap()
        }
        func shown(_ e: XCUIElement) -> String { "\(e.label) \(e.value as? String ?? "")" }
        let place = app.descendants(matching: .any)["space"]
        let folder = app.descendants(matching: .any)["folder"]
        for (tab, holder) in [("tab-tmux", "holder-tmux"), ("tab-herdr", "holder-herdr")] {
            XCTAssertTrue(app.buttons[tab].waitForExistence(timeout: 5))
            app.buttons[tab].tap()
            app.buttons["new-session"].tap()
            XCTAssertTrue(app.buttons[holder].waitForExistence(timeout: 5), "no switch of places")
            XCTAssertTrue(app.buttons[holder].isSelected, "+ on \(tab) does not start in \(holder)")
            XCTAssertEqual(place.waitForExistence(timeout: 2), holder == "holder-herdr", "tmux has no spaces, Herdr has")
            app.buttons["Cancel"].tap()
        }
        app.buttons["new-session"].tap()
        XCTAssertTrue(place.waitForExistence(timeout: 5))
        XCTAssertFalse(app.descendants(matching: .any)["prompt"].exists, "New Session still asks for the first message")
        place.tap()
        let rows = app.descendants(matching: .any).matching(identifier: "place-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 5))
        XCTAssertEqual(rows.allElementsBoundByIndex.map(\.label), ["Mau", "Notes", "New workspace"])
        rows.matching(NSPredicate(format: "label == 'Notes'")).firstMatch.tap()
        XCTAssertTrue(place.waitForExistence(timeout: 5))
        XCTAssertTrue(shown(place).contains("Notes"), "the picked space is not shown: \(shown(place))")
        XCTAssertTrue(shown(folder).contains("~/notes"), "the folder did not follow the space: \(shown(folder))")
        let name = app.descendants(matching: .any)["space-name"]
        XCTAssertFalse(name.exists, "a name for a space that is there")
        // A new one: named here, in the folder it was in.
        place.tap()
        rows.matching(NSPredicate(format: "label == 'New workspace'")).firstMatch.tap()
        XCTAssertTrue(name.waitForExistence(timeout: 5), "a new space does not ask its name")
        XCTAssertTrue(shown(folder).contains("~/notes"), "the folder left for a new space: \(shown(folder))")
        XCTAssertTrue(name.isHittable)
        name.typeText("Returns") // Without tapping the field first.
        XCTAssertEqual(name.value as? String, "Returns")
        folder.tap()
        let mau = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'folder-row' AND label CONTAINS '~/src/mau'")).firstMatch
        XCTAssertTrue(mau.waitForExistence(timeout: 5))
        mau.tap()
        XCTAssertTrue(name.waitForExistence(timeout: 5))
        XCTAssertEqual(name.value as? String, "Returns")
        XCTAssertFalse(app.keyboards.firstMatch.waitForExistence(timeout: 1), "Folder reopened the keyboard")
        XCTAssertTrue(shown(place).contains("New"), "the new space is not shown: \(shown(place))")
        XCTAssertTrue(shown(folder).contains("~/src/mau"), "the chosen folder was lost")
        // tmux has neither; the folder stays.
        app.buttons["holder-tmux"].tap()
        XCTAssertTrue(place.waitForNonExistence(timeout: 5), "a space in tmux")
        XCTAssertFalse(name.exists)
        XCTAssertTrue(shown(folder).contains("~/src/mau"), "the folder left for tmux: \(shown(folder))")
        // Back in Herdr the space is the first again, with its folder.
        app.buttons["holder-herdr"].tap()
        XCTAssertTrue(place.waitForExistence(timeout: 5))
        XCTAssertTrue(shown(folder).contains(shown(place).contains("Notes") ? "~/notes" : "~/src/mau"), "Herdr's space did not bring its folder: \(shown(place)) \(shown(folder))")
    }

    /// The Herdr space for a new session is picked from a list and shows on its row.
    func testNewSessionSpace() {
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launch()
        let plus = app.buttons["new-session"]
        XCTAssertTrue(plus.waitForExistence(timeout: 10))
        plus.tap()
        // A run before may have left another holder as the last one.
        XCTAssertTrue(app.buttons["holder-herdr"].waitForExistence(timeout: 5), "no switch of places")
        app.buttons["holder-herdr"].tap()
        let space = app.descendants(matching: .any)["space"]
        XCTAssertTrue(space.waitForExistence(timeout: 5), "no Space row")
        space.tap()
        let notes = app.buttons["Notes"].exists ? app.buttons["Notes"] : app.staticTexts["Notes"]
        XCTAssertTrue(notes.waitForExistence(timeout: 5), "spaces are not listed")
        notes.tap()
        let row = app.descendants(matching: .any)["space"]
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        let shown = "\(row.label) \(row.value as? String ?? "")"
        XCTAssertTrue(shown.contains("Notes"), "the picked space is not shown: \(shown)")
    }

    /// New Session loads its lists side by side: slow past conversations (20 s here) don't hold
    /// the folders, models and spaces back, and a trip to the Model list doesn't lose them.
    func testNewSessionLoadsAtOnce() {
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_SLOW_RECENT"] = "1"
        app.launch()
        let plus = app.buttons["new-session"]
        XCTAssertTrue(plus.waitForExistence(timeout: 10))
        plus.tap()
        // The demo's past conversations and models are Claude's; a run before may have left another agent.
        let claude = app.buttons["Claude"]
        XCTAssertTrue(claude.waitForExistence(timeout: 5))
        claude.tap()
        // The switch of places comes with the spaces; Herdr, whichever holder was the last one.
        XCTAssertTrue(app.buttons["holder-herdr"].waitForExistence(timeout: 4), "spaces waited for the past conversations")
        app.buttons["holder-herdr"].tap()
        XCTAssertTrue(app.descendants(matching: .any)["space"].waitForExistence(timeout: 2), "no Workspace row in Herdr")
        XCTAssertTrue(app.descendants(matching: .any)["folder"].firstMatch.exists, "the folder waited for the past conversations")
        let model = app.descendants(matching: .any)["model"]
        XCTAssertTrue(model.exists, "models waited for the past conversations")
        let past = app.descendants(matching: .any)["past-session"].firstMatch
        XCTAssertFalse(past.exists, "the past conversations were not slow")
        // Away to the Model list and back while they load: they still come.
        model.tap()
        sleep(1)
        // The Model list's own back button: the first bar button is the list's Settings under the sheet.
        app.navigationBars["Model"].buttons["BackButton"].tap()
        XCTAssertTrue(app.navigationBars["Model"].waitForNonExistence(timeout: 5), "still in the Model list")
        app.swipeUp()
        XCTAssertTrue(past.waitForExistence(timeout: 30), "past conversations never came")
    }

    /// A new session's model is picked from the agent's list and shows on its row.
    func testNewSessionModel() {
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launch()
        let plus = app.buttons["new-session"]
        XCTAssertTrue(plus.waitForExistence(timeout: 10))
        plus.tap()
        let row = app.descendants(matching: .any)["model"]
        XCTAssertTrue(row.waitForExistence(timeout: 5), "no Model row")
        row.tap()
        let sonnet = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'model-row' AND label CONTAINS 'Sonnet'")).firstMatch
        XCTAssertTrue(sonnet.waitForExistence(timeout: 5), "models are not listed")
        sonnet.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        let shown = "\(row.label) \(row.value as? String ?? "")"
        XCTAssertTrue(shown.contains("Sonnet"), "the picked model is not shown: \(shown)")
    }

    /// A Codex session switches its model and effort from its settings: the list is Codex's,
    /// the one it runs is ticked, a pick is sent as `/model <slug>`, an effort as
    /// `/model --reasoning=<level>`. Not while it works.
    func testSessionModelCodex() {
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_OPEN"] = "demo:2"
        app.launch()
        let header = app.buttons["session-header"]
        XCTAssertTrue(header.waitForExistence(timeout: 10))
        header.tap()
        app.buttons["session-settings"].tap()
        let row = app.descendants(matching: .any)["model"]
        XCTAssertTrue(row.waitForExistence(timeout: 5), "no Model row for Codex")
        XCTAssertFalse(row.isEnabled, "the model can be switched while Codex works")
        XCTAssertFalse(app.descendants(matching: .any)["effort"].isEnabled, "the effort can be changed while Codex works")
        app.terminate()

        app.launchEnvironment["MAU_DEMO_OPEN"] = "demo:5"
        app.launch()
        XCTAssertTrue(header.waitForExistence(timeout: 10))
        header.tap()
        app.buttons["session-settings"].tap()
        XCTAssertTrue(row.waitForExistence(timeout: 5), "no Model row for Codex")
        XCTAssertTrue(row.isEnabled)
        // The effort, by Codex's `/model --reasoning=`.
        let effort = app.descendants(matching: .any)["effort"]
        XCTAssertTrue(effort.isEnabled)
        effort.tap()
        let high = app.buttons["High"]
        XCTAssertTrue(high.waitForExistence(timeout: 5), "no effort levels")
        high.tap()
        XCTAssertTrue("\(row.label) \(row.value as? String ?? "")".contains("GPT-6-Astra"), "the running model is not shown")
        row.tap()
        let rows = app.descendants(matching: .any).matching(identifier: "model-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 5), "models are not listed")
        XCTAssertFalse(rows.matching(NSPredicate(format: "label CONTAINS 'Sonnet'")).firstMatch.exists, "Claude's models in Codex's list")
        let sol = rows.matching(NSPredicate(format: "label CONTAINS 'GPT-6-Sol'")).firstMatch
        XCTAssertTrue(sol.exists)
        sol.tap()
        XCTAssertTrue(row.waitForExistence(timeout: 5))
        XCTAssertTrue("\(row.label) \(row.value as? String ?? "")".contains("GPT-6-Sol"), "the picked model is not shown")
        app.buttons["Done"].firstMatch.tap()
        let sent = app.staticTexts.matching(NSPredicate(format: "label CONTAINS '/model gpt-6-sol'")).firstMatch
        XCTAssertTrue(sent.waitForExistence(timeout: 10), "the switch was not sent")
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS '/model --reasoning=high'")).firstMatch.exists, "the effort was not sent")
    }

    /// Dictate in one session, Done, and go to another while it transcribes: the text is sent
    /// to the first session, not lost and not into the second (MAU_FAKE_DICTATION: no
    /// microphone, the text comes after 4 s). Meanwhile the second session can dictate too.
    func testDictationGoesOnInAnotherSession() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_FAKE_DICTATION"] = "dictated in the background|4"
        app.launch()

        func open(_ title: String) {
            let row = app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS %@", title))
                .firstMatch
            XCTAssertTrue(row.waitForExistence(timeout: 10), "no row \(title)")
            row.tap()
            XCTAssertTrue(app.buttons["mic"].waitForExistence(timeout: 5), "no microphone in \(title)")
        }
        func dictate() {
            app.buttons["mic"].tap()
            XCTAssertTrue(app.descendants(matching: .any)["recording"].waitForExistence(timeout: 5), "not recording")
            app.buttons["dictation-done"].tap()
            XCTAssertTrue(app.buttons["transcribe-cancel"].waitForExistence(timeout: 3), "not transcribing")
        }
        func back() { app.navigationBars.buttons.firstMatch.tap() }
        let said = NSPredicate(format: "label CONTAINS %@", "dictated in the background")

        open("Fix flaky login")
        dictate()
        back()
        open("Migrate settings")
        XCTAssertFalse(app.buttons["transcribe-cancel"].exists, "the other session's take shows here")
        dictate()
        // Fix flaky login's take finishes while we are here; this one's goes on too.
        sleep(6)
        XCTAssertTrue(app.staticTexts.matching(said).firstMatch.waitForExistence(timeout: 5),
                      "this session's own dictation did not come")
        XCTAssertEqual(app.staticTexts.matching(said).count, 1, "the other session's text landed here")
        back()
        open("Fix flaky login")
        XCTAssertTrue(app.staticTexts.matching(said).firstMatch.waitForExistence(timeout: 5),
                      "the dictation was not sent to its session")
        XCTAssertFalse(app.buttons["transcribe-cancel"].exists)
    }
}

/// Our relay's license in the demo: the offer once the free trial is over (the free way first),
/// the last day's line, and the relay screen's part.
@MainActor
final class MauRelayLicenseTests: XCTestCase {
    private var shots = 0

    private func shot(_ app: XCUIApplication, _ name: String) {
        shots += 1
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = String(format: "%02d-%@", shots, name)
        a.lifetime = .keepAlways
        add(a)
    }

    private func launch(_ standing: String, fresh: Bool = false) -> XCUIApplication {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launchEnvironment["MAU_DEMO_LICENSE"] = standing
        if fresh { app.launchEnvironment["MAU_DEMO_FRESH"] = "1" }
        app.launch()
        return app
    }

    func testOfferOnceTheTrialIsOver() {
        let app = launch("over")
        XCTAssertTrue(app.buttons["offer-own"].waitForExistence(timeout: 10), "no offer after the free trial")
        XCTAssertTrue(app.buttons["offer-buy"].exists)
        XCTAssertTrue(app.buttons["offer-restore"].exists)
        // The free way comes first.
        XCTAssertLessThan(app.buttons["offer-own"].frame.minY, app.buttons["offer-buy"].frame.minY)
        shot(app, "offer")
        app.buttons["offer-later"].tap()
        XCTAssertTrue(app.buttons["offer-own"].waitForNonExistence(timeout: 5))

        app.buttons["menu"].tap()
        app.buttons["menu-relays"].tap()
        let standing = app.staticTexts["relay-standing"]
        for _ in 0..<3 where !standing.exists { app.swipeUp() }
        XCTAssertTrue(standing.waitForExistence(timeout: 5))
        shot(app, "relays-over")
        XCTAssertTrue(app.buttons["relay-buy"].exists)
        XCTAssertTrue(app.buttons["relay-restore"].exists)
        XCTAssertTrue(app.links["relay-own-guide"].exists || app.buttons["relay-own-guide"].exists)
    }

    func testLastDayLineClosesForGood() {
        let app = launch("lastday", fresh: true)
        let banner = app.buttons["trial-banner"]
        XCTAssertTrue(banner.waitForExistence(timeout: 10), "no line on the last day")
        shot(app, "last-day")
        XCTAssertFalse(app.buttons["offer-own"].exists, "the offer came before the trial was over")
        // The line opens the ways on, saying the trial ends today (not that it is over).
        banner.tap()
        XCTAssertTrue(app.buttons["offer-own"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'ends today'")).firstMatch.exists)
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'is over'")).firstMatch.exists)
        app.buttons["offer-later"].tap()
        XCTAssertTrue(app.buttons["offer-own"].waitForNonExistence(timeout: 5))
        app.buttons["trial-banner-close"].tap()
        XCTAssertTrue(banner.waitForNonExistence(timeout: 5))
        app.terminate()
        app.launchEnvironment["MAU_DEMO_FRESH"] = nil
        app.launch()
        XCTAssertTrue(app.buttons["menu"].waitForExistence(timeout: 10))
        XCTAssertFalse(banner.waitForExistence(timeout: 2), "a closed line came back")
    }

    /// The demo as App Review sees it in a release build: no standing from the server, so the
    /// trial has not started, with the purchase and the free way next to it.
    func testDemoRelayScreen() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launchEnvironment["MAU_DEMO"] = "1"
        app.launch()
        XCTAssertTrue(app.buttons["menu"].waitForExistence(timeout: 10))
        app.buttons["menu"].tap()
        app.buttons["menu-relays"].tap()
        let standing = app.staticTexts["relay-standing"]
        for _ in 0..<3 where !standing.exists { app.swipeUp() }
        XCTAssertTrue(standing.waitForExistence(timeout: 5), "no standing in the demo")
        XCTAssertTrue(["Free for 14 days", "14 дней бесплатно"].contains(standing.label), standing.label)
        XCTAssertTrue(app.buttons["relay-buy"].exists)
        XCTAssertTrue(app.buttons["relay-restore"].exists)
        sleep(2)
        shot(app, "relays-demo")
    }

    func testNothingWhileLicensed() {
        let app = launch("licensed")
        XCTAssertTrue(app.buttons["menu"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["trial-banner"].exists)
        XCTAssertFalse(app.buttons["offer-own"].exists)
        app.buttons["menu"].tap()
        app.buttons["menu-relays"].tap()
        XCTAssertTrue(app.staticTexts["relay-standing"].waitForExistence(timeout: 5))
        shot(app, "relays-licensed")
        XCTAssertFalse(app.buttons["relay-buy"].exists)
    }
}
