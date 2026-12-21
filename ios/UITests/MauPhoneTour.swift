import XCTest

/// A tour of the whole app on the real phone, against its own Mac (TEST_RUNNER_MAU_PHONE=1).
/// Every screen it passes is kept as a screenshot in the result bundle, named in order, for a
/// person to look through. The user's own sessions are only read; anything that types, sends,
/// stops or renames happens in a session the tour opens in ~/mau-sandbox and closes again.
@MainActor
final class MauPhoneTour: XCTestCase {
    private var app: XCUIApplication!
    private var step = 0
    private var notes: [String] = []
    private let sandbox = "mau-sandbox"
    private var activeHolder: String?

    override func setUp() async throws {
        continueAfterFailure = true
        let env = ProcessInfo.processInfo.environment
        guard env["MAU_PHONE"] == "1" || env["TEST_RUNNER_MAU_PHONE"] == "1" else {
            throw XCTSkip("Set TEST_RUNNER_MAU_PHONE=1 to run on a paired phone")
        }
        app = XCUIApplication()
        app.launchEnvironment["MAU_TRACE"] = "1"
        // Every holder shown, whatever a demo test left hidden; pin to the Mac when asked.
        app.launchArguments += ["-hiddenHolders", "", "-hostFilter", env["SANDBOX_HOST"] ?? ""]
        app.launch()
        // The tour finds its sessions on Recent, whatever tab was left: a holder's tab holds its
        // quiet ones a screen deeper, in their workspace. `find` goes to the holder's tab itself.
        // Tapped, not a launch argument, which would hold the tab there for the whole run.
        let recent = app.buttons["tab-recent"]
        if recent.waitForExistence(timeout: 30) { recent.tap() }
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 30), "no sessions")
        sleep(2)
    }

    override func tearDown() async throws {
        say("notes: \(notes.count)")
        for n in notes { say("  NOTE \(n)") }
    }

    // MARK: Helpers

    private func say(_ s: String) {
        let t = Date().formatted(.dateTime.hour().minute().second())
        print("TOUR \(t) \(s)")
    }

    /// A screenshot kept in the result bundle, numbered so they sort in the order taken.
    private func shot(_ name: String) {
        step += 1
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = String(format: "%@-%03d-%@", String(describing: Swift.type(of: self)), step, name)
        a.lifetime = .keepAlways
        add(a)
        say("shot \(a.name ?? name)")
    }

    private func note(_ s: String) {
        say("NOTE \(s)")
        notes.append(s)
    }

    private func element(_ id: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    private var rows: XCUIElementQuery {
        app.descendants(matching: .any).matching(identifier: "session-row")
    }

    private func button(_ labels: String...) -> XCUIElement? {
        for l in labels {
            // A sheet's button can share its name with one under the sheet (New Session's
            // Codex and the list's Codex tab): the last one that can be tapped is the sheet's.
            let all = app.buttons.matching(NSPredicate(format: "identifier == %@ OR label == %@", l, l)).allElementsBoundByIndex
            if let b = all.last(where: { $0.isHittable }) ?? all.first(where: { $0.exists }) { return b }
        }
        return nil
    }

    private var composer: XCUIElement {
        let types = [XCUIElement.ElementType.textField.rawValue, XCUIElement.ElementType.textView.rawValue]
        return app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'composer' AND elementType IN %@", types)).firstMatch
    }

    private func back() {
        // The top screen's back button: in a sheet the first bar button is the list's Settings under it.
        let b = app.navigationBars.buttons.matching(identifier: "BackButton").allElementsBoundByIndex.last { $0.exists && $0.isHittable }
            ?? app.navigationBars.buttons.allElementsBoundByIndex.first { $0.exists && $0.isHittable }
        if let b { b.tap() } else { app.swipeRight() }
        sleep(1)
    }

    /// Done / Cancel on a sheet, or a swipe down.
    private func closeSheet() {
        // The top sheet's own button: one under it (Relays' Done under Add relay) is not hittable.
        let own = ["Done", "Cancel", "Готово", "Отмена"].map { app.buttons[$0] }.first { $0.exists && $0.isHittable }
        if let b = own { b.tap() } else {
            app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.15))
                .press(forDuration: 0.05, thenDragTo: app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.9)))
        }
        sleep(1)
    }

    private func tapOutside() {
        app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.06)).tap()
        sleep(1)
    }

    private func row(containing s: String) -> XCUIElement {
        app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS %@", s)).firstMatch
    }

    private func text(containing s: String) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", s)).firstMatch
    }

    private func wait(_ e: XCUIElement, _ seconds: TimeInterval) -> Bool { e.waitForExistence(timeout: seconds) }

    /// Clears the composer and types `s` (no send).
    private func type(_ s: String) {
        let field = composer
        guard wait(field, 10) else { return note("no composer") }
        field.tap()
        if let v = field.value as? String, !v.isEmpty, v != field.placeholderValue {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: v.count))
        }
        if !s.isEmpty { field.typeText(s) }
    }

    private func clearComposer() {
        let field = composer
        guard field.exists else { return }
        if let v = field.value as? String, !v.isEmpty, v != field.placeholderValue {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: v.count))
        }
    }

    private func send(_ s: String) {
        type(s)
        let send = element("send")
        guard wait(send, 5) else { return note("no send button after typing") }
        send.tap()
        say("sent: \(s)")
    }

    private func dismissKeyboard() {
        if app.keyboards.firstMatch.exists {
            let w = app.windows.firstMatch
            w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.35))
                .press(forDuration: 0.05, thenDragTo: w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75)))
            sleep(1)
        }
    }

    /// The names of the sessions on screen, without the sandbox.
    private func names(_ n: Int) -> [String] {
        rows.allElementsBoundByIndex.prefix(n + 2).map(\.label)
            .map { $0.components(separatedBy: ", ").first { $0 != "Unread" } ?? $0 }
            .filter { !$0.contains("sandbox") && !$0.contains("Phone tour") && !$0.contains("run") }
            .prefix(n).map { $0 }
    }

    // MARK: A. The list

    func testA_list() {
        shot("list")
        let list = app.collectionViews.firstMatch
        for i in 1...3 { list.swipeUp(); shot("list-down-\(i)") }
        for _ in 1...5 { list.swipeDown() }
        sleep(1)

        let first = rows.firstMatch
        first.swipeLeft(); sleep(1); shot("row-swiped")
        first.swipeRight(); sleep(1)
        first.press(forDuration: 1.0); sleep(1); shot("row-menu"); tapOutside()

        // A holder's tab: its workspaces, one opened and back, then Recent again.
        let holder = app.buttons[defaultTab()]
        if wait(holder, 5) {
            holder.tap(); sleep(1); shot("workspaces")
            let workspace = element("workspace")
            for _ in 0..<4 where !(workspace.exists && workspace.isHittable) { list.swipeUp() }
            if workspace.exists {
                workspace.tap(); sleep(1); shot("workspace")
                if !rows.firstMatch.waitForExistence(timeout: 5) { note("an empty workspace") }
                app.navigationBars.buttons.element(boundBy: 0).tap(); sleep(1)
            } else { note("no workspace rows") }
            let recent = element("tab-recent")
            if wait(recent, 5) { recent.tap(); sleep(1) }
        } else { note("no holder's tab") }

        let menu = element("menu")
        if wait(menu, 5) {
            menu.tap(); sleep(1); shot("menu")
            if let voice = button("Voice", "Голос") {
                voice.tap(); sleep(2); shot("voice-settings")
                app.swipeUp(); sleep(1); shot("voice-settings-down")
                closeSheet(); shot("after-voice")
            } else { note("no Voice in menu"); tapOutside() }
        } else { note("no menu button") }
    }

    // MARK: B. A new session, looked at and cancelled

    func testB_newSessionSheet() {
        let new = element("new-session")
        guard wait(new, 5) else { return note("no + button") }
        new.tap(); sleep(2); shot("new")
        for agent in ["Codex", "Oh My Pi", "Antigravity", "Claude"] {
            if let b = button(agent) { b.tap(); sleep(1); shot("new-\(agent)") } else { note("no agent \(agent)") }
        }
        // Under the agents, where it runs; the Codex app is one of Codex's.
        for holder in ["holder-tmux", "holder-herdr-gui", "holder-herdr"] where element(holder).exists {
            element(holder).tap(); sleep(1); shot("new-\(holder)")
        }
        if !element("holder-herdr").exists { note("no Herdr TUI on the switch") }
        let model = element("model")
        if reveal(model) { model.tap(); sleep(1); shot("new-model"); back() } else { note("no Model row") }
        let space = element("space")
        if reveal(space) {
            space.tap(); sleep(1); shot("new-spaces")
            // The holder's spaces, then a new one: picked, it shows on the row and asks its name.
            let made = app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'place-row' AND label IN %@", ["New workspace", "Новое пространство"])).firstMatch
            if reveal(made) {
                made.tap(); sleep(1)
                if app.navigationBars.buttons.matching(identifier: "BackButton").allElementsBoundByIndex.contains(where: { $0.exists && $0.isHittable }) {
                    note("picking a space didn't go back"); back()
                }
                let shown = "\(space.label) \(space.value as? String ?? "")"
                if !["New", "Новое"].contains(where: { shown.contains($0) }) {
                    note("the new space isn't on the row: \(shown)")
                }
                let name = element("space-name")
                // Done puts the keyboard away.
                if wait(name, 3) { name.tap(); name.typeText("Just looking\n"); sleep(1); shot("new-space-named") } else { note("no Name for a new space") }
            } else { note("no New workspace among the spaces"); back() }
        } else { note("no Workspace row") }
        let folder = element("folder")
        if reveal(folder) {
            folder.tap(); sleep(1); shot("new-folders")
            let other = element("other-folder")
            if wait(other, 10) {
                other.tap(); sleep(2); shot("browse-home")
                let r = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'browse-row' AND label CONTAINS 'mau'")).firstMatch
                if r.exists { r.tap(); sleep(2); shot("browse-mau"); back() }
                back()
            } else { note("no Other… folder row") }
            back()
        } else { note("no Folder row") }
        if element("prompt").exists { note("New Session still asks for the first message") }
        app.swipeUp(); sleep(1); shot("new-continue")
        if let cancel = button("Cancel", "Отмена") { cancel.tap() } else { note("no Cancel") }
        sleep(1)
        shot("after-new")
    }

    /// Scrolls the New Session list until `el` is clear of the floating Start button and the
    /// title bar, so a tap on it can't land on Start (that would start a session in a real folder).
    /// `above`: it is higher up the list than what shows now (a drag down at the list's top
    /// would close the sheet, and a row near the top is already there).
    private func reveal(_ el: XCUIElement, above: Bool = false) -> Bool {
        let w = app.windows.firstMatch
        let start = element("start")
        func drag(_ from: CGFloat, _ to: CGFloat) {
            w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: from))
                .press(forDuration: 0.05, thenDragTo: w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: to)))
            sleep(1)
        }
        let nav = app.navigationBars.firstMatch
        for _ in 0..<8 {
            let blockedByStart = start.exists && start.isHittable
            let floor = blockedByStart ? start.frame.minY - 8 : w.frame.maxY
            let ceiling = nav.exists ? nav.frame.maxY : w.frame.maxY * 0.16
            guard el.exists else { if above { drag(0.45, 0.6) } else { drag(0.65, 0.45) }; continue }
            let f = el.frame
            if f.minY >= ceiling, f.maxY <= floor, el.isHittable { return true }
            if f.minY < ceiling { drag(0.45, 0.6) } else { drag(0.65, 0.45) }
        }
        return false
    }

    /// Other… → the sandbox found with the search → Choose → back with it ticked (no start).
    func testB2_chooseFolder() {
        let new = element("new-session")
        guard wait(new, 5) else { return note("no + button") }
        new.tap(); sleep(2)
        let folder = element("folder")
        guard wait(folder, 15) else { return note("no Folder row") }
        folder.tap(); sleep(1)
        let other = element("other-folder")
        guard wait(other, 15) else { return note("no Other…") }
        other.tap(); sleep(2)
        let noSearch = ProcessInfo.processInfo.environment["NOSEARCH"] != nil
        let filter = element("folder-filter")
        if !noSearch, wait(filter, 5) { filter.tap(); filter.typeText(sandbox); sleep(1); shot("filtered") }
        let r = noSearch ? app.descendants(matching: .any).matching(identifier: "browse-row").element(boundBy: 1)
            : app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'browse-row' AND label CONTAINS %@", sandbox)).firstMatch
        guard wait(r, 10) else { return note("no \(sandbox)") }
        r.tap(); sleep(2)
        element("choose-folder").tap(); sleep(2); shot("chose")
        if !wait(element("start"), 5) { note("Choose did not come back to the new session") } else { say("CHOSE OK") }
        if let cancel = button("Cancel") { cancel.tap() }
        while app.navigationBars.buttons.count > 0, !element("new-session").exists, let c = button("Cancel") { c.tap(); sleep(1) }
    }

    // MARK: C. The user's own sessions, only read

    func testC_readSessions() {
        let n = Int(ProcessInfo.processInfo.environment["TOUR_SESSIONS"] ?? "") ?? 4
        for (i, name) in names(n).enumerated() {
            let r = row(containing: name)
            guard wait(r, 5) else { note("row gone: \(name)"); continue }
            say("open \(name)")
            r.tap()
            guard wait(element("bottom-bar"), 10) else { note("\(name): did not open"); continue }
            sleep(3); shot("s\(i)-open")

            let header = element("session-header")
            if header.exists {
                header.tap()
                let settings = element("session-settings")
                if wait(settings, 4) {
                    settings.tap(); sleep(2); shot("s\(i)-details")
                    app.swipeUp(); sleep(1); shot("s\(i)-details-down")
                    closeSheet()
                } else { note("\(name): no Session Settings in header menu"); tapOutside() }
            } else { note("\(name): no header") }

            let steps = app.descendants(matching: .any).matching(identifier: "steps").allElementsBoundByIndex.last { $0.exists && $0.isHittable }
            if let steps {
                steps.tap(); sleep(1); shot("s\(i)-steps-open")
                app.swipeDown(); sleep(1); shot("s\(i)-steps-open-up")
            }
            let sub = app.descendants(matching: .any).matching(identifier: "subagent").allElementsBoundByIndex.last { $0.exists && $0.isHittable }
            if let sub { sub.tap(); sleep(3); shot("s\(i)-subagent"); back() }
            for id in ["changes", "plan", "background"] {
                let e = element(id)
                if e.exists && e.isHittable {
                    e.tap(); sleep(2); shot("s\(i)-\(id)")
                    if id == "changes" {
                        let file = app.cells.firstMatch
                        if file.exists { file.tap(); sleep(2); shot("s\(i)-changes-file"); back() }
                        closeSheet()
                    } else { e.tap(); sleep(1) }
                }
            }
            type("/"); sleep(2); shot("s\(i)-slash")
            type("@"); sleep(2); shot("s\(i)-at")
            type("A longer line that wraps onto a second and then a third line, to see the field grow with what is typed")
            sleep(1); shot("s\(i)-typed")
            clearComposer(); sleep(1); shot("s\(i)-cleared")
            dismissKeyboard(); shot("s\(i)-keyboard-down")
            back(); shot("s\(i)-back")
        }
    }

    // MARK: D. A sandbox Claude session: everything that writes

    private var defaultHolder: String {
        ProcessInfo.processInfo.environment["SANDBOX_HOLDER"] ?? "herdr"
    }

    private func defaultTab() -> String {
        if let h = activeHolder ?? ProcessInfo.processInfo.environment["SANDBOX_HOLDER"] { return "tab-\(h)" }
        for h in ["herdr", "herdr-gui", "tmux"] where app.buttons["tab-\(h)"].exists { return "tab-\(h)" }
        return "tab-herdr"
    }

    /// `holder`: where it runs, as the switch under the agents has it; Herdr TUI (or Herdr GUI
    /// when TUI is absent) by default, where `tidy` looks. In a Herdr it gets a space of its own, called after its folder.
    /// `first`: its first message, typed in the session once it is open.
    private func startSandbox(agent: String, title: String, first: String, holder: String? = nil) -> Bool {
        var wanted = holder ?? defaultHolder
        let new = element("new-session")
        guard wait(new, 5) else { note("no + button"); return false }
        new.tap(); sleep(2)
        if let b = button(agent) { b.tap(); sleep(1) }
        // The switch is there with more than one place; with one, that one is it.
        var place = element("holder-\(wanted)")
        if !place.exists && holder == nil && wanted == "herdr" && element("holder-herdr-gui").exists {
            wanted = "herdr-gui"
            place = element("holder-herdr-gui")
        }
        if place.exists {
            activeHolder = wanted
            place.tap(); sleep(1)
        } else if app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'holder-'")).count > 0 {
            note("no \(wanted) on the switch"); closeSheet(); return false
        }
        // A space of its own, before the folder: a space picked later would bring its folder.
        let space = element("space")
        if wait(space, 3) {
            space.tap(); sleep(1); shot("\(agent)-spaces")
            let made = app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'place-row' AND label IN %@", ["New workspace", "Новое пространство"])).firstMatch
            guard reveal(made) else { note("no New workspace among the spaces"); back(); closeSheet(); return false }
            made.tap(); sleep(1)
        }
        let folder = element("folder")
        guard wait(folder, 15) else { note("no Folder row"); closeSheet(); return false }
        folder.tap(); sleep(1)
        let other = element("other-folder")
        guard wait(other, 15) else { note("no Other…"); back(); closeSheet(); return false }
        other.tap(); sleep(2)
        let filter = element("folder-filter")
        if wait(filter, 5) {
            filter.tap(); filter.typeText(sandbox); sleep(1); shot("\(agent)-folder-search")
        } else { note("no filter in the folder browser"); shot("\(agent)-browse-no-filter") }
        let r = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'browse-row' AND label CONTAINS %@", sandbox)).firstMatch
        guard wait(r, 10) else { note("no \(sandbox) in home"); shot("no-sandbox"); back(); back(); closeSheet(); return false }
        r.tap(); sleep(2); shot("\(agent)-sandbox-folder")
        // SANDBOX_SUB: a folder inside, new to the agent (its trust question comes again).
        if let sub = ProcessInfo.processInfo.environment["SANDBOX_SUB"] {
            let filter = element("folder-filter")
            if filter.exists { filter.tap(); filter.typeText(sub); sleep(1) }
            let s = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'browse-row' AND label == %@", sub)).firstMatch
            if wait(s, 10) { s.tap(); sleep(2) } else { note("no \(sub) in the sandbox") }
        }
        let choose = element("choose-folder")
        guard wait(choose, 5) else { note("no Choose"); return false }
        choose.tap(); sleep(1); shot("\(agent)-new-filled")
        guard wait(folder, 5), "\(folder.label) \(folder.value as? String ?? "")".contains(sandbox) else {
            note("the chosen folder isn't the sandbox: not starting"); closeSheet(); return false
        }
        if element("prompt").exists { note("New Session still asks for the first message") }
        shot("\(agent)-new-ready")
        let start = element("start")
        guard wait(start, 5) else { note("no Start"); return false }
        start.tap()
        say("started \(agent)")
        guard wait(element("bottom-bar"), 60) else { note("\(agent): the session did not open"); shot("\(agent)-not-open"); return false }
        sleep(2); shot("\(agent)-opened")
        // In a folder new to it (SANDBOX_SUB) the agent asks whether to trust it before it
        // takes a message.
        for _ in 0..<(ProcessInfo.processInfo.environment["SANDBOX_SUB"] == nil ? 3 : 8) {
            let yes = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-' AND label BEGINSWITH 'Yes'")).firstMatch
            if element("question").exists, yes.exists { yes.tap(); say("answered a question"); sleep(3); break }
            sleep(1)
        }
        send(first)
        shot("\(agent)-first-sent")
        return true
    }

    /// Waits for `s` in the chat, answering the folder-trust question on the way.
    private func waitFor(_ s: String, _ seconds: Int, _ name: String) -> Bool {
        // The agent's reply is exactly `s`; the message asking for it only contains it.
        let reply = app.descendants(matching: .any).matching(NSPredicate(format: "label == %@ OR label == %@", s, s + ".")).firstMatch
        for i in 0..<seconds {
            if reply.exists { shot("\(name)-came"); return true }
            let q = element("question")
            if q.exists {
                sleep(1); shot("\(name)-question")
                // The folder-trust question: "Yes, I trust this folder", never "No, exit".
                let yes = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-' AND label BEGINSWITH 'Yes'")).firstMatch
                if yes.exists {
                    if !yes.isHittable { note("\(name): the question's answer is not on screen") }
                    yes.tap(); say("answered a question"); sleep(2); shot("\(name)-answered")
                }
            }
            if i % 10 == 9 { shot("\(name)-waiting-\(i + 1)s") }
            sleep(1)
        }
        note("\(name): '\(s)' did not come in \(seconds) s")
        shot("\(name)-timeout")
        return false
    }

    func testD_sandboxClaude() {
        guard startSandbox(agent: "Claude", title: "sandbox", first: "Reply with exactly: tour hello") else { return }
        _ = waitFor("tour hello", 120, "claude-first")

        // Working, with a message queued behind the turn, then Stop.
        send("Run the shell command `sleep 25` with Bash, then reply with exactly: slept well")
        sleep(4); shot("claude-working")
        send("After that, reply with exactly: queued ok")
        sleep(1); shot("claude-queued")
        dismissKeyboard()
        let stop = element("stop")
        if wait(stop, 10) { sleep(3); if stop.exists && stop.isHittable { stop.tap(); sleep(3); shot("claude-stopped") } } else { note("no Stop while working") }
        sleep(5); shot("claude-after-stop")
        _ = waitFor("queued ok", 90, "claude-queue")

        // A question with choices.
        send("Use the AskUserQuestion tool to ask me which color I like: red, green or blue. Then reply with exactly the color I chose, in lower case.")
        dismissKeyboard()
        let form = element("form-question")
        if wait(form, 90) {
            sleep(2); shot("claude-form")
            let green = element("form-option-2")
            if green.exists { green.tap(); sleep(1); shot("claude-form-picked") } else { note("form without options") }
            let next = element("form-next")
            if next.exists && next.isEnabled { next.tap(); sleep(3); shot("claude-form-sent") }
        } else if wait(element("question"), 1) {
            let c = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-'")).element(boundBy: 1)
            if c.exists { c.tap(); sleep(3); shot("claude-chose") } else { note("question without choice buttons") }
        } else { note("no question for AskUserQuestion"); shot("claude-no-question") }
        _ = waitFor("green", 90, "claude-answer")

        // Files changed.
        send("Create notes.txt here with three short lines about the sea, then reply with exactly: file done")
        _ = waitFor("file done", 120, "claude-file")
        let changes = element("changes")
        if wait(changes, 10) {
            changes.tap(); sleep(2); shot("claude-changes")
            let file = app.cells.firstMatch
            if file.exists { file.tap(); sleep(2); shot("claude-diff"); back() }
            closeSheet()
        } else { note("no changes card after a file was written") }

        // Settings of the session.
        let header = element("session-header")
        if header.exists {
            header.tap(); element("session-settings").tap(); sleep(2); shot("claude-details")
            let mode = element("mode")
            if mode.exists { mode.tap(); sleep(1); shot("claude-mode"); tapOutside() }
            closeSheet()
        }

        // Dictation: start and cancel.
        let mic = element("mic")
        clearComposer(); dismissKeyboard()
        if wait(mic, 5) {
            mic.tap(); sleep(3); shot("claude-dictating")
            let cancel = element("dictation-cancel")
            if cancel.exists { cancel.tap(); sleep(1); shot("claude-dictation-cancelled") } else { note("no cancel while dictating") }
        } else { note("no mic button") }

        // The attach menu.
        let attach = element("attach")
        if attach.exists { attach.tap(); sleep(1); shot("claude-attach-menu"); tapOutside() }

        back()
        tidy(name: ProcessInfo.processInfo.environment["SANDBOX_SUB"] ?? "mau-sandbox")
    }

    /// Renames the sandbox session in the list, then closes it.
    /// The list's search: a row further down is not on the screen to be found otherwise.
    private func find(_ name: String, tab: String? = nil) {
        // The live sessions: the app may have been left on Recent, where nothing closes.
        let spaces = app.buttons[tab ?? defaultTab()]
        if spaces.exists && !spaces.isHittable {
            let strip = element("sessions-tab")
            for _ in 0..<3 where !spaces.isHittable {
                if spaces.frame.midX < strip.frame.minX { strip.swipeRight() } else { strip.swipeLeft() }
            }
        }
        if spaces.exists && spaces.isHittable { spaces.tap(); sleep(1) }
        let search = app.searchFields.firstMatch
        guard search.exists else { return }
        search.tap(); sleep(1)
        if let v = search.value as? String, !v.isEmpty, v != search.placeholderValue {
            search.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: v.count))
        }
        search.typeText(name); sleep(2)
    }

    private func endSearch() {
        if let cancel = button("Cancel", "Close") { cancel.tap() }
        sleep(1)
    }

    private func tidy(name: String, tab: String? = nil) {
        find(name, tab: tab)
        // Under Spaces the folder is the group's title, not in the row: the search has left
        // just the sandbox's row then.
        let r = row(containing: name).exists || rows.count != 1 ? row(containing: name) : rows.firstMatch
        guard wait(r, 10) else { note("sandbox row not in the list"); shot("no-sandbox-row"); return }
        shot("sandbox-in-list")
        r.swipeLeft(); sleep(1)
        if let rename = button("Rename") {
            rename.tap(); sleep(1)
            let field = app.alerts.textFields.firstMatch
            if field.exists {
                field.clearAndType("Phone tour")
                shot("rename")
                let save = app.alerts.buttons["Save"]
                if save.exists { save.tap() } else { button("Save")?.tap() }
                sleep(2); shot("renamed")
            }
            // Never leave the dialog over the list: nothing else can be touched under it.
            if app.alerts.firstMatch.exists { note("the rename dialog stayed"); app.alerts.buttons["Cancel"].tap(); sleep(1) }
        } else { note("no Rename in the swipe") }
        let renamed = row(containing: "Phone tour").exists ? row(containing: "Phone tour")
            : row(containing: name).exists || rows.count != 1 ? row(containing: name) : rows.firstMatch
        renamed.swipeLeft(); sleep(1)
        if let close = button("Close") {
            close.tap(); sleep(1); shot("close-confirm")
            if let sure = button("Close session") { sure.tap(); sleep(3); shot("closed") }
        } else { note("no Close in the swipe") }
        endSearch()
    }

    /// Only what the tour opened: the sandbox's folders ("…, run4 · Claude"), never a session
    /// of the user's that happens to have "run" in its name.
    static func isSandbox(_ label: String) -> Bool {
        label.contains("mau-sandbox") || label.contains("Phone tour")
            || label.range(of: #", run\d+ · "#, options: .regularExpression) != nil
    }

    // MARK: P. Files the agent made, opened on the phone

    /// Claude writes a Markdown file and a page in the sandbox and links them; the phone opens
    /// both from the cards under its message, and from the session's files.
    /// SANDBOX_SUB=files1 keeps them out of the sandbox itself.
    func testP_agentFiles() {
        let first = "Write two files in this folder: report.md with the heading '# Sea report' and two short lines under it, and page.html, a small page whose h1 says Sea page. Then reply with Markdown links to both files, using their absolute paths."
        guard startSandbox(agent: "Claude", title: "sandbox", first: first) else { return }
        let cards = app.buttons.matching(identifier: "file-card")
        var found = false
        for i in 0..<240 {
            if cards.count >= 2 { found = true; break }
            if element("question").exists, let yes = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-' AND label BEGINSWITH 'Yes'")).allElementsBoundByIndex.first(where: { $0.exists }) {
                shot("files-asked"); yes.tap(); say("answered a question"); sleep(2)
            }
            if i % 15 == 14 { shot("files-waiting-\(i + 1)s") }
            sleep(1)
        }
        XCTAssertTrue(found, "no cards for the files the agent wrote")
        if found {
            sleep(1); shot("files-cards")
            let md = app.buttons.matching(NSPredicate(format: "identifier == 'file-card' AND label CONTAINS 'report.md'")).firstMatch
            if md.exists && md.isHittable {
                md.tap()
                XCTAssertTrue(wait(app.staticTexts["Sea report"], 30), "report.md did not open")
                shot("files-markdown")
                button("Done", "Готово")?.tap(); sleep(1)
            } else { note("no card for report.md") }
            let page = app.buttons.matching(NSPredicate(format: "identifier == 'file-card' AND label CONTAINS 'page.html'")).firstMatch
            if page.exists && page.isHittable {
                page.tap()
                XCTAssertTrue(wait(app.webViews.staticTexts["Sea page"], 30), "page.html did not open")
                shot("files-page")
                button("Done", "Готово")?.tap(); sleep(1)
            } else { note("no card for page.html") }
        }
        // The session's files are in its title menu.
        element("session-header").tap()
        let list = element("session-files")
        if wait(list, 5) {
            list.tap(); sleep(2); shot("files-list")
            let rows = app.descendants(matching: .any).matching(identifier: "session-file")
            XCTAssertGreaterThanOrEqual(rows.count, 2, "the session's files")
            if rows.firstMatch.exists {
                rows.firstMatch.tap()
                XCTAssertTrue(wait(element("file-content"), 30), "a file from the list did not open")
                sleep(1); shot("files-list-open")
                back()
            }
            closeSheet()
        } else { note("no Files button") }
        back()
        tidy(name: ProcessInfo.processInfo.environment["SANDBOX_SUB"] ?? "mau-sandbox")
    }

    // MARK: R. A command the agent asks you to run, sent with its button

    /// Settings → Relays: the list with ours, a bad address refused, a relay of the Mac's own
    /// (`RELAY_LOCAL`, an `iroh-relay` on the Mac's network) checked from the phone, added and
    /// removed, ours taken out of the list and put back. The hosts' relays are only shown:
    /// moving one would move the user's host (the Rust e2e test moves a host of its own).
    func testR2_relays() {
        let menu = element("menu")
        XCTAssertTrue(wait(menu, 15), "no menu")
        menu.tap()
        let item = element("menu-relays")
        XCTAssertTrue(wait(item, 5), "no Relays in the menu")
        item.tap()
        let ours = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'relay-row' AND label CONTAINS 'Mau'")).firstMatch
        XCTAssertTrue(wait(ours, 5), "our relay is not listed")
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH 'relay-picker-'")).firstMatch.exists, "no host with its relay")
        shot("relays")

        element("add-relay").tap()
        let url = element("relay-url")
        XCTAssertTrue(wait(url, 5), "no address field")
        url.tap()
        url.typeText("not a relay")
        element("relay-add").tap()
        XCTAssertTrue(wait(element("relay-problem"), 5), "a bad address is taken")
        shot("relay-bad-address")
        if let local = ProcessInfo.processInfo.environment["RELAY_LOCAL"], let host = URL(string: local)?.host() {
            url.tap()
            url.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 20) + local)
            element("relay-add").tap()
            XCTAssertTrue(url.waitForNonExistence(timeout: 20), "the Mac's relay was not added")
            let added = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'relay-row' AND label CONTAINS %@", host)).firstMatch
            XCTAssertTrue(wait(added, 5), "the added relay is not listed")
            shot("relay-added")
            added.swipeLeft()
            if let delete = button("Delete", "Удалить") { delete.tap() } else { note("no Delete on the added relay") }
            XCTAssertTrue(added.waitForNonExistence(timeout: 5), "the added relay stays")
        } else {
            note("RELAY_LOCAL not set: no relay added")
            closeSheet()
        }

        XCTAssertTrue(wait(ours, 5))
        ours.swipeLeft()
        if let delete = button("Delete", "Удалить") { delete.tap() } else { note("no Delete on our relay") }
        let restore = element("restore-mau-relay")
        XCTAssertTrue(wait(restore, 5), "no way to put our relay back")
        shot("relays-without-ours")
        restore.tap()
        XCTAssertTrue(wait(ours, 5), "our relay did not come back")
        closeSheet()
    }

    /// What App Review asks the app to say: the privacy policy in the menu, the relay's price on
    /// the pairing screen (reached by "Add computer", then Cancel), where the phone stands with our
    /// relay, and OpenRouter's question before a first take goes there. The voice engine is left
    /// as it was.
    func testR3_storeNotes() {
        let menu = element("menu")
        XCTAssertTrue(wait(menu, 15), "no menu")
        /// The menu, tapped again if the first tap was lost.
        func openMenu() {
            for _ in 0..<3 {
                menu.tap()
                if wait(element("menu-relays"), 3) { return }
            }
            XCTFail("the menu does not open")
        }
        openMenu()
        let privacy = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'menu-privacy' OR label IN %@", ["Privacy policy", "Политика конфиденциальности"])).firstMatch
        XCTAssertTrue(wait(privacy, 5), "no privacy policy in Settings")
        shot("menu-privacy")
        element("settings-done").tap()

        openMenu()
        let hosts = element("menu-hosts")
        if wait(hosts, 5) {
            let add = app.buttons.matching(NSPredicate(format: "identifier == 'add-host' OR label IN %@", ["Add computer", "Добавить компьютер"])).firstMatch
            for _ in 0..<3 where !add.exists {
                usleep(400_000)
                hosts.tap()
                _ = add.waitForExistence(timeout: 2)
            }
            XCTAssertTrue(add.exists, "no Add computer")
            add.tap()
            // The trial's line shows only before the trial starts; a phone in it sees none.
            if !wait(element("relay-price-note"), 5) { note("no trial line: this phone's trial has started") }
            shot("pairing-relay-note")
            element("pairing-cancel").tap()
            XCTAssertTrue(wait(rows.firstMatch, 10), "not back to the list")
        } else {
            note("no Hosts in Settings")
            element("settings-done").tap()
        }

        openMenu()
        element("menu-relays").tap()
        let standing = element("relay-standing")
        for _ in 0..<3 where !standing.exists { app.swipeUp() }
        if wait(standing, 10) { say("relay standing: \(standing.label)") } else { note("no relay standing (our relay hidden?)") }
        shot("relays-standing")
        closeSheet()

        openMenu()
        element("menu-voice").tap()
        let picker = element("voice-engine")
        XCTAssertTrue(wait(picker, 5), "no engine picker")
        let local = picker.buttons.element(boundBy: 0), cloud = picker.buttons.element(boundBy: 2)
        if local.isSelected {
            cloud.tap()
            let cancel = element("voice-cloud-cancel")
            if wait(cancel, 5) {
                shot("voice-cloud-question")
                cancel.tap()
                XCTAssertTrue(local.isSelected, "Cancel did not keep the engine on the phone")
                XCTAssertFalse(element("voice-key").exists, "the key field shows after Cancel")
            } else {
                // Agreed before (a key was entered once): no question; back as it was.
                XCTAssertTrue(wait(element("voice-cloud-note"), 5), "no word on where takes go")
                shot("voice-cloud-note")
                local.tap()
            }
        } else {
            XCTAssertTrue(wait(element("voice-cloud-note"), 5), "no word on where takes go")
            shot("voice-cloud-note")
        }
        element("voice-done").tap()
    }

    /// The guide from Settings: its three pages, then Done. Read only (Copy is not tapped:
    /// it would replace what the phone's clipboard holds).
    func testR4_guide() {
        let menu = element("menu")
        XCTAssertTrue(wait(menu, 15), "no menu")
        let guide = element("menu-guide")
        for _ in 0..<3 where !guide.exists {
            menu.tap()
            _ = wait(guide, 3)
        }
        XCTAssertTrue(guide.exists, "no guide in the menu")
        guide.tap()
        let next = element("guide-next")
        XCTAssertTrue(wait(next, 5), "the guide did not open")
        shot("guide-1")
        next.tap()
        XCTAssertTrue(wait(element("guide-command"), 5), "no install command")
        shot("guide-2")
        element("guide-next").tap()
        let done = element("guide-done")
        XCTAssertTrue(wait(done, 5), "no Done on the last page")
        shot("guide-3")
        done.tap()
        let settingsDone = element("settings-done")
        XCTAssertTrue(wait(settingsDone, 5), "not back in Settings")
        settingsDone.tap()
        XCTAssertTrue(wait(rows.firstMatch, 10), "not back to the list")
    }

    /// Claude names a command to run (`! command`); its button sends it, Claude runs it in its
    /// shell mode and the output comes back to the chat. The output ("mau-run-42") is written
    /// nowhere before the shell works it out. Then a long press copies Claude's message.
    func testR_runCommand() {
        let first = "Reply with exactly this line and nothing else: Run `! echo mau-run-$((6*7))` to check."
        guard startSandbox(agent: "Claude", title: "sandbox", first: first) else { return }
        let run = element("run-command")
        var found = false
        for i in 0..<180 {
            if run.exists { found = true; break }
            if element("question").exists, let yes = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-' AND label BEGINSWITH 'Yes'")).allElementsBoundByIndex.first(where: { $0.exists }) {
                shot("run-asked"); yes.tap(); say("answered a question"); sleep(2)
            }
            if i % 15 == 14 { shot("run-waiting-\(i + 1)s") }
            sleep(1)
        }
        XCTAssertTrue(found, "no run button under the command")
        if found {
            dismissKeyboard()
            shot("run-button")
            // Claude may have run it with its own tool before replying: then the check below proves nothing.
            let out = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'mau-run-42'")).firstMatch
            XCTAssertFalse(out.exists, "the output is there before the tap")
            run.tap(); sleep(1); shot("run-tapped")
            XCTAssertTrue(wait(out, 60), "the command's output did not come back")
            sleep(1); shot("run-output")

            let message = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Run '")).firstMatch
            if message.exists {
                message.press(forDuration: 1.2)
                XCTAssertTrue(wait(app.buttons["Copy"], 5) || wait(app.buttons["Скопировать"], 1), "no Copy on a long press")
                shot("run-copy-menu")
                tapOutside(); sleep(1)
            } else { note("Claude's message not found for the long press") }
        }
        back()
        tidy(name: ProcessInfo.processInfo.environment["SANDBOX_SUB"] ?? "mau-sandbox")
    }

    // MARK: K. The dozing cat, in Recent

    /// A sandbox Claude finishes while the list is on Recent: its card's cat goes from reading
    /// to dozing and keeps moving (it stood still there on iOS 26).
    func testK_dozingCatInRecent() {
        let sub = ProcessInfo.processInfo.environment["SANDBOX_SUB"] ?? "mau-sandbox"
        let recent = element("tab-recent")
        // First the cards already there (only looked at): a finished, unread one dozes. A note,
        // not a failure: a computer that stopped answering, or Reduce Motion, holds its cat still.
        if wait(recent, 10) { recent.tap(); sleep(2) } else { note("no Recent tab") }
        for l in dozingCards().filter({ !moves($0) }).map(\.label) { note("cat still in Recent: \(l)") }

        // Then one that finishes while Recent is on screen.
        guard startSandbox(agent: "Claude", title: "sandbox", first: "Reply with exactly: cat hello") else {
            // Start may have been tapped before it gave up.
            return tidy(name: sub)
        }
        _ = waitFor("cat hello", 120, "cat-first")
        send("Run the shell command `sleep 20` with Bash, then reply with exactly: cat done")
        dismissKeyboard()
        guard wait(element("working"), 30) else { note("cat: never working"); back(); tidy(name: sub); return }
        back()
        if wait(recent, 10) { recent.tap(); sleep(1) }
        shot("cat-working")
        // Its card: the first that is the sandbox's (its place may turn from the folder into
        // the Herdr space on the way).
        var card: XCUIElement?
        let deadline = Date().addingTimeInterval(120)
        var seen = ""
        while Date() < deadline, card == nil {
            let labels = rows.allElementsBoundByIndex.prefix(4).map(\.label)
            let all = labels.joined(separator: " | ")
            if all != seen { say("cat rows: \(all)"); seen = all }
            card = rows.allElementsBoundByIndex.prefix(4).first {
                Self.isSandbox($0.label) && ($0.label.contains("Finished") || $0.label.contains("Закончено"))
            }
            if card == nil { sleep(2) }
        }
        guard let card else {
            XCTFail("the sandbox card never showed finished in Recent"); shot("cat-no-card")
            return tidy(name: sub)
        }
        sleep(2); shot("cat-dozing")
        XCTAssertTrue(moves(card), "the dozing cat stands still in Recent after its agent finished")
        tidy(name: sub)
    }

    /// The finished, unread cards on screen.
    private func dozingCards() -> [XCUIElement] {
        rows.allElementsBoundByIndex.prefix(8).filter {
            $0.exists && $0.isHittable && ($0.label.contains("Finished") || $0.label.contains("Закончено"))
        }
    }

    /// The cat's corner of a card changes within five seconds (`MauUITests.trailing`).
    private func moves(_ e: XCUIElement) -> Bool {
        let first = MauUITests.trailing(e.screenshot().image, 72)
        for _ in 0..<20 {
            usleep(250_000)
            if MauUITests.trailing(e.screenshot().image, 72) != first { return true }
        }
        return false
    }

    // MARK: Z. Closes what the tour left open

    /// Answers a question form of several questions in a session already waiting on one
    /// (FORM_SESSION, a folder name; ~/mau-sandbox/omp-ask by default): the second option of
    /// the first question, then the second and third of the next (a multiple choice).
    func testO_answerForm() {
        let name = ProcessInfo.processInfo.environment["FORM_SESSION"] ?? "omp-ask"
        find(name)
        let r = rows.firstMatch
        guard wait(r, 10) else { note("no \(name) session"); shot("form-no-session"); return }
        r.tap()
        let form = element("form-question")
        guard wait(form, 20) else { note("no form"); shot("form-none"); return }
        shot("form-1")
        let picks: [[Int]] = [[2], [2, 3]]
        for (page, want) in picks.enumerated() {
            for p in want { element("form-option-\(p)").tap(); usleep(400_000) }
            shot("form-\(page + 1)-picked")
            // A single choice moves on by itself; the last page needs Answer.
            guard page == picks.count - 1 else { continue }
            let next = element("form-next")
            guard next.exists, next.isEnabled else { note("no Answer on page \(page + 1)"); return }
            next.tap(); sleep(2)
        }
        sleep(6)
        shot("form-answered")
        if element("form-error").exists { note("form error: \(element("form-error").label)") }
    }

    func testZ_cleanup() {
        for word in ["run", "sandbox", "Phone tour"] {
            find(word)
            for _ in 0..<6 {
                let r = rows.firstMatch
                guard r.waitForExistence(timeout: 3), Self.isSandbox(r.label) else { break }
                say("closing \(r.label)")
                r.swipeLeft(); sleep(1)
                guard let close = button("Close") else { note("no Close"); break }
                close.tap(); sleep(1)
                button("Close session")?.tap(); sleep(3)
            }
            endSearch()
        }
        for _ in 0..<6 {
            guard let r = rows.allElementsBoundByIndex.first(where: { $0.exists && Self.isSandbox($0.label) }) else { break }
            say("closing \(r.label)")
            r.swipeLeft(); sleep(1)
            guard let close = button("Close") else { note("no Close"); break }
            close.tap(); sleep(1)
            button("Close session")?.tap(); sleep(3)
        }
        shot("cleaned")
    }

    // MARK: F. Claude's question form, answered from the phone

    func testF_form() {
        guard startSandbox(agent: "Claude", title: "sandbox", first: "Use the AskUserQuestion tool to ask me which color I like: red, green or blue. Then reply with exactly the color I chose, in lower case.") else { return }
        for _ in 0..<60 {
            let q = element("question")
            if q.exists, let yes = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-' AND label BEGINSWITH 'Yes'")).allElementsBoundByIndex.first(where: { $0.exists }) {
                shot("form-trust"); yes.tap(); sleep(3)
            }
            if element("form-question").exists { break }
            sleep(2)
        }
        let form = element("form-question")
        guard form.exists else { note("no form for AskUserQuestion"); shot("form-none"); return }
        sleep(1); shot("form")
        let green = element("form-option-2")
        if green.exists { green.tap(); sleep(1); shot("form-picked") } else { note("form without options") }
        let next = element("form-next")
        if next.exists && next.isEnabled { next.tap(); sleep(2); shot("form-sent") } else { say("no Answer button after picking (sent by the pick?)") }
        _ = waitFor("green", 90, "form-answer")
        back()
    }

    // MARK: G. Codex in depth

    func testG_codexDeep() {
        guard startSandbox(agent: "Codex", title: "sandbox", first: "Reply with exactly: codex ready") else { return }
        _ = waitFor("codex ready", 120, "g-first")

        // A plan Codex keeps, three steps that take a while.
        send("Use your update_plan tool to make a plan of three steps: write a.txt, write b.txt, write c.txt. Do each step with a shell command, running `sleep 6` before each, updating the plan as you go. Then reply with exactly: plan done")
        dismissKeyboard()
        var sawPlan = false
        for i in 0..<45 {
            if element("plan").exists, !sawPlan { sawPlan = true; shot("g-plan") ; element("plan").tap(); sleep(1); shot("g-plan-open"); element("plan").tap() }
            if i % 8 == 4 { shot("g-plan-working-\(i)") }
            if app.descendants(matching: .any).matching(NSPredicate(format: "label ==[c] 'plan done'")).firstMatch.exists { break }
            sleep(2)
        }
        if !sawPlan { note("codex: no plan card while it worked through a plan") }
        _ = waitFor("plan done", 90, "g-plan-done")
        let changes = element("changes")
        if wait(changes, 10) {
            changes.tap(); sleep(2); shot("g-changes")
            app.swipeUp(); sleep(1); shot("g-changes-down")
            closeSheet()
        } else { note("codex: no changes card after three files") }

        // Stop in the middle of a long command.
        send("Run `sleep 40` in the shell, then reply with exactly: long done")
        dismissKeyboard()
        sleep(6); shot("g-long-working")
        let stop = element("stop")
        if wait(stop, 10), stop.isHittable { stop.tap(); sleep(4); shot("g-stopped") } else { note("codex: no Stop during a long command") }
        sleep(4)
        if element("stop").exists { note("codex: still working 8 s after Stop"); shot("g-still-working") }

        // A message while it works.
        send("Run `sleep 12` in the shell, then reply with exactly: first done")
        sleep(4)
        send("Then reply with exactly: second done")
        sleep(1); shot("g-queued")
        dismissKeyboard()
        _ = waitFor("first done", 90, "g-first-done")
        _ = waitFor("second done", 90, "g-second-done")

        // Long output, scrolled.
        send("Print the numbers 1 to 150, one per line, in a code block. Then on a new line write exactly: numbers done")
        dismissKeyboard()
        _ = waitFor("numbers done", 120, "g-numbers")
        let w = app.windows.firstMatch
        for _ in 0..<4 { w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).press(forDuration: 0.05, thenDragTo: w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75)), withVelocity: .fast, thenHoldForDuration: 0) }
        sleep(1); shot("g-scrolled-up")
        let down = element("to-bottom")
        if down.exists { down.tap(); sleep(2); shot("g-jumped") } else { note("codex: no jump button after scrolling up") }

        // Suggestions.
        type("/"); sleep(2); shot("g-slash")
        type("@"); sleep(2); shot("g-at")
        clearComposer(); dismissKeyboard()

        // Its settings.
        let header = element("session-header")
        if header.exists { header.tap(); element("session-settings").tap(); sleep(2); shot("g-details"); app.swipeUp(); sleep(1); shot("g-details-down"); closeSheet() }
        back()
        shot("g-list")
    }

    // MARK: H. Codex: an edit through apply_patch, and a question

    func testH_codexEditAndAsk() {
        guard startSandbox(agent: "Codex", title: "sandbox", first: "Create notes.md with two lines about rivers using your apply_patch tool (not the shell). Then reply with exactly: patch done") else { return }
        _ = waitFor("patch done", 150, "h-patch")
        let changes = element("changes")
        if wait(changes, 10) {
            changes.tap(); sleep(2); shot("h-changes")
            closeSheet()
        } else { note("codex: no changes card after apply_patch"); shot("h-no-changes") }
        let steps = app.descendants(matching: .any).matching(identifier: "steps").allElementsBoundByIndex.last { $0.exists && $0.isHittable }
        if let steps { steps.tap(); sleep(1); shot("h-steps-open") }

        send("Use your request_user_input_async tool to ask me: tea or coffee? Options: Tea, Coffee. Wait for my answer, then reply with exactly my answer in lower case.")
        dismissKeyboard()
        var asked = false
        for _ in 0..<60 {
            if element("form-question").exists || element("question").exists { asked = true; break }
            sleep(2)
        }
        shot("h-asked")
        if !asked { note("codex: its question never showed as a question in the app") ; return }
        if element("form-question").exists {
            let opt = element("form-option-2")
            if opt.exists { opt.tap(); sleep(1); shot("h-picked") }
            let next = element("form-next")
            if next.exists && next.isEnabled { next.tap(); sleep(2); shot("h-sent") }
        } else {
            let c = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-'")).element(boundBy: 1)
            if c.exists { c.tap(); sleep(2); shot("h-chose") }
        }
        _ = waitFor("coffee", 90, "h-answer")
        back()
    }

    // MARK: I. Oh My Pi in depth

    func testI_omp() {
        guard startSandbox(agent: "Oh My Pi", title: "sandbox", first: "Reply with exactly: pi ready") else { return }
        if !waitFor("pi ready", 150, "i-first") { return }

        // A command that takes a while, stopped.
        send("Run `sleep 40` in the shell, then reply with exactly: long done")
        dismissKeyboard()
        sleep(8); shot("i-working")
        let stop = element("stop")
        if wait(stop, 10), stop.isHittable { stop.tap(); sleep(5); shot("i-stopped") } else { note("omp: no Stop during a long command") }
        sleep(5)
        if element("stop").exists { note("omp: still working 10 s after Stop"); shot("i-still-working") }

        // A message while it works.
        send("Run `sleep 10` in the shell, then reply with exactly: first done")
        sleep(4)
        send("After that, reply with exactly: second done")
        sleep(1); shot("i-queued")
        dismissKeyboard()
        _ = waitFor("first done", 90, "i-first-done")
        _ = waitFor("second done", 90, "i-second-done")

        // A file written, and the changes card.
        send("Create poem.txt here with three short lines about mountains, using your file-writing tool. Then reply with exactly: file done")
        dismissKeyboard()
        _ = waitFor("file done", 120, "i-file")
        sleep(3)
        let changes = element("changes")
        if wait(changes, 15) { changes.tap(); sleep(2); shot("i-changes"); closeSheet() } else { note("omp: no changes card after a file was written"); shot("i-no-changes") }
        if let steps = app.descendants(matching: .any).matching(identifier: "steps").allElementsBoundByIndex.last(where: { $0.exists && $0.isHittable }) {
            steps.tap(); sleep(1); shot("i-steps-open")
        }

        // A question.
        send("Ask me with your question tool: tea or coffee? Options: Tea, Coffee. Wait for my answer, then reply with exactly my answer in lower case.")
        dismissKeyboard()
        var asked = false
        for _ in 0..<45 {
            if element("form-question").exists || element("question").exists { asked = true; break }
            sleep(2)
        }
        shot("i-asked")
        if asked {
            if element("form-question").exists {
                if element("form-option-2").exists { element("form-option-2").tap(); sleep(1) }
                let next = element("form-next")
                if next.exists && next.isEnabled { next.tap(); sleep(2) }
            } else {
                let c = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-'")).element(boundBy: 1)
                if c.exists { c.tap(); sleep(2) }
            }
            shot("i-answered")
            _ = waitFor("coffee", 90, "i-answer")
        } else { note("omp: its question did not show as a question in the app") }

        // Long output, scrolled; suggestions; settings.
        send("Print the numbers 1 to 120, one per line, in a code block. Then on a new line write exactly: numbers done")
        dismissKeyboard()
        _ = waitFor("numbers done", 120, "i-numbers")
        let w = app.windows.firstMatch
        for _ in 0..<3 { w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).press(forDuration: 0.05, thenDragTo: w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75)), withVelocity: .fast, thenHoldForDuration: 0) }
        sleep(1)
        if element("to-bottom").exists { element("to-bottom").tap(); sleep(2); shot("i-jumped") } else { note("omp: no jump button after scrolling up") }
        type("/"); sleep(2); shot("i-slash")
        type("@"); sleep(2); shot("i-at")
        clearComposer(); dismissKeyboard()
        if element("session-header").exists {
            element("session-header").tap(); element("session-settings").tap(); sleep(2); shot("i-details")
            // Its catalog, searchable; nothing picked: most of its providers have no key here.
            let model = element("model")
            if wait(model, 60) { model.tap(); sleep(2); shot("i-models"); back() } else { note("omp: no Model row in its settings") }
            closeSheet()
        }
        back(); shot("i-list")
    }

    // MARK: L. The Live Activity, as the phone shows it

    private func springShot(_ name: String) {
        let a = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        step += 1
        a.name = String(format: "MauPhoneTour-%03d-%@", step, name)
        a.lifetime = .keepAlways
        add(a)
        say("shot \(a.name ?? name)")
    }

    func testL_liveActivity() {
        guard startSandbox(agent: "Codex", title: "sandbox", first: "Run `sleep 150` in the shell and wait for it, then reply with exactly: live done") else { return }
        for _ in 0..<30 {
            if let yes = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-' AND label BEGINSWITH 'Yes'")).allElementsBoundByIndex.first(where: { $0.exists }) {
                yes.tap(); sleep(2)
            }
            if element("stop").exists { break }
            sleep(1)
        }
        sleep(25)
        shot("l-app-working")
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        springboard.activate()
        sleep(4)
        springShot("l-island-compact")
        // The island, held: the expanded view.
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.025)).press(forDuration: 1.2)
        sleep(2)
        springShot("l-island-expanded")
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7)).tap()
        sleep(2)
        // The lock screen's list: Notification Center from the top-left.
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.005))
            .press(forDuration: 0.1, thenDragTo: springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.6)))
        sleep(3)
        springShot("l-lock-list")
        sleep(30)
        springShot("l-lock-list-30s-later")
        springboard.swipeUp()
        sleep(2)
        app.activate()
        sleep(3)
        shot("l-app-back")
    }

    // MARK: M. Phases to measure what the app costs (read only)

    func testM_phases() {
        // A session of the user's that works now, else the first one.
        let working = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS 'Working'")).firstMatch
        let row = working.exists ? working : rows.firstMatch
        say("PHASE chat-open \(row.label.prefix(50))")
        row.tap()
        sleep(45)
        say("PHASE chat-scroll")
        let w = app.windows.firstMatch
        for i in 0..<8 {
            let (a, b) = i % 2 == 0 ? (0.3, 0.75) : (0.75, 0.3)
            w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: a)).press(forDuration: 0.05, thenDragTo: w.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: b)), withVelocity: .fast, thenHoldForDuration: 0)
            sleep(1)
        }
        if element("to-bottom").exists { element("to-bottom").tap() }
        sleep(3)
        say("PHASE list")
        back()
        sleep(30)
        // A chat whose agent rests: what the screen costs by itself.
        let resting = app.descendants(matching: .any)
            .matching(NSPredicate(format: "identifier == 'session-row' AND NOT (label CONTAINS 'Working') AND NOT (label CONTAINS 'Waiting')")).element(boundBy: 1)
        if resting.exists {
            say("PHASE chat-resting \(resting.label.prefix(40))")
            resting.tap()
            sleep(40)
            back()
        }
        say("PHASE background")
        XCUIApplication(bundleIdentifier: "com.apple.springboard").activate()
        sleep(30)
        say("PHASE end")
        app.activate()
        sleep(2)
    }

    // MARK: N. What daily use needs and nothing had checked yet

    /// The first reply in a label matching `pattern` (a regex, case-insensitive), not the
    /// message that asked for it.
    private func waitMatch(_ pattern: String, _ seconds: Int, _ name: String) -> Bool {
        let reply = app.descendants(matching: .any).matching(NSPredicate(format: "label MATCHES[c] %@", pattern)).firstMatch
        for i in 0..<seconds {
            if reply.exists { shot("\(name)-came"); return true }
            if element("question").exists, let yes = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-' AND label BEGINSWITH 'Yes'")).allElementsBoundByIndex.first(where: { $0.exists }) {
                yes.tap(); sleep(2)
            }
            if i % 15 == 14 { shot("\(name)-waiting-\(i + 1)s") }
            sleep(1)
        }
        note("\(name): nothing matching \(pattern) in \(seconds) s"); shot("\(name)-timeout")
        return false
    }

    /// A picture goes with a message and the agent sees it (Debug build: MAU_TEST_PHOTO=1
    /// attaches a teal one as the session opens).
    func testN1_photo() {
        app.terminate()
        app.launchEnvironment["MAU_TEST_PHOTO"] = "1"
        app.launch()
        _ = rows.firstMatch.waitForExistence(timeout: 30)
        guard startSandbox(agent: "Claude", title: "sandbox", first: "Reply with exactly: ready for a picture") else { return }
        _ = waitFor("ready for a picture", 150, "n1-first")
        guard wait(element("attached"), 5) else { note("no picture attached: a Debug build with MAU_TEST_PHOTO=1?"); shot("n1-no-picture"); return }
        shot("n1-attached")
        send("What is the main colour of the attached picture? Reply with one lowercase word only.")
        dismissKeyboard()
        sleep(2); shot("n1-sent")
        _ = waitMatch("^(teal|cyan|turquoise|aqua|blue|blue-green)\\.?$", 120, "n1-colour")
        back()
    }

    /// Dictation on the computer: a take goes to the sandbox session's own computer, which reads
    /// it with its Whisper (getting its speech model ready first, the first time), and the text
    /// goes to Claude. Needs a Debug build (CONFIG=Debug): the take is the phone's voice saying
    /// the message (MAU_FAKE_DICTATION), not the room. The voice engine is left as it was.
    func testN8_dictateOnComputer() {
        app.terminate()
        app.launchEnvironment["MAU_FAKE_DICTATION"] = "Reply with exactly: heard on the computer|0"
        app.launch()
        _ = rows.firstMatch.waitForExistence(timeout: 30)
        /// Picks the engine at `index` in Voice; says which one was picked before.
        func engine(_ index: Int) -> Int? {
            let menu = element("menu")
            guard wait(menu, 15) else { note("no menu"); return nil }
            menu.tap()
            let voice = element("menu-voice")
            guard wait(voice, 5) else { note("no Voice in Settings"); closeSheet(); return nil }
            voice.tap()
            let picker = element("voice-engine")
            guard wait(picker, 5) else { note("no engine picker"); closeSheet(); return nil }
            let was = (0..<3).first { picker.buttons.element(boundBy: $0).isSelected }
            picker.buttons.element(boundBy: index).tap()
            sleep(1); shot("n8-voice-\(index)")
            XCTAssertTrue(picker.buttons.element(boundBy: index).isSelected, "engine \(index) not chosen")
            // Done closes Settings too.
            element("voice-done").tap()
            sleep(1)
            return was
        }
        // Not on the computer, the fake text would come back without it: nothing to test then.
        guard let was = engine(1) else { return XCTFail("the engine could not be set") }
        // Put back from the list, before the sandbox is tidied away (its search hides the menu).
        var restored = false
        func restore() {
            guard !restored else { return }
            restored = true
            if was != 1, engine(was) == nil { XCTFail("the voice engine was not put back") }
        }
        defer { restore() }
        guard startSandbox(agent: "Claude", title: "sandbox", first: "Reply with exactly: ready to listen") else { return }
        _ = waitFor("ready to listen", 150, "n8-first")
        clearComposer(); dismissKeyboard()
        let mic = element("mic")
        guard wait(mic, 5) else { note("no mic button"); back(); return }
        mic.tap()
        guard wait(element("recording"), 5) else { note("not recording"); shot("n8-not-recording"); back(); return }
        sleep(2)
        element("dictation-done").tap()
        if wait(element("computer-preparing"), 3) { shot("n8-computer-preparing") }
        let reading = element("transcribe-cancel")
        if reading.exists { shot("n8-transcribing") }
        // The first take may wait for the computer to download its 874 MB model.
        for _ in 0..<600 where reading.exists { sleep(1) }
        if button("Retry", "Повторить") != nil {
            note("the computer did not read the take"); shot("n8-failed")
            XCTFail("dictation on the computer failed")
        } else {
            // Kept in the field when dictations wait for edits: sent here.
            if element("send").exists { element("send").tap() }
            shot("n8-heard")
            XCTAssertTrue(waitMatch("^heard on the computer\\.?$", 120, "n8-reply"), "the computer's text did not reach Claude")
        }
        back()
        restore()
        tidy(name: ProcessInfo.processInfo.environment["SANDBOX_SUB"] ?? "mau-sandbox")
    }

    /// "Continue": a past conversation comes back with what was said in it.
    func testN3_continue() {
        let new = element("new-session")
        guard wait(new, 5) else { return note("no + button") }
        new.tap(); sleep(2)
        button("Claude")?.tap(); sleep(1)
        // A card reads "<title>, <folder> · <agent>, <age>": a sandbox run's folder, never a title
        // that only mentions one (that would pick up a real conversation in a real folder).
        let past = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'past-session' AND label MATCHES '.*, run[0-9]+ · Claude.*'")).firstMatch
        let found = reveal(past)
        shot("n3-continue-list")
        guard found else { note("no past sandbox conversation in Continue"); closeSheet(); return }
        say("continuing \(past.label.prefix(60))")
        past.tap()
        guard wait(element("bottom-bar"), 60) else { note("Continue did not open the session"); shot("n3-not-open"); return }
        sleep(8); shot("n3-opened")
        // The conversation it picked up: its first message.
        let earlier = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] 'tea or coffee' OR label CONTAINS[c] 'which color' OR label CONTAINS[c] 'ready for a picture'")).firstMatch
        if !wait(earlier, 20) { note("the continued session shows none of its earlier messages") }
        shot("n3-history")
        send("Reply with exactly: continued ok")
        dismissKeyboard()
        _ = waitFor("continued ok", 120, "n3-reply")
        back()
    }

    /// Stop while Claude runs a long command: the turn ends, the command's reply never comes.
    func testN4_stopClaude() {
        guard startSandbox(agent: "Claude", title: "sandbox", first: "Run this Bash command exactly, in the foreground: for i in $(seq 1 60); do echo $i; sleep 1; done. Then reply with exactly: count done") else { return }
        let stop = element("stop")
        for _ in 0..<120 {
            if stop.exists && stop.isHittable { break }
            if element("question").exists, let yes = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-' AND label BEGINSWITH 'Yes'")).allElementsBoundByIndex.first(where: { $0.exists }) { yes.tap() }
            sleep(1)
        }
        guard stop.exists else { note("Claude never showed Stop"); shot("n4-no-stop"); return }
        sleep(8); shot("n4-working")
        stop.tap(); say("stop tapped")
        sleep(3); shot("n4-stopped")
        var still = 0
        for _ in 0..<15 { if element("stop").exists { still += 1 }; sleep(1) }
        if still > 5 { note("Claude still working \(still) s of 15 after Stop") }
        if text(containing: "count done").exists && app.descendants(matching: .any).matching(NSPredicate(format: "label == 'count done'")).firstMatch.exists {
            note("the reply after the command came: Stop did not stop it")
        }
        shot("n4-after")
        back()
    }

    /// The Live Activity and the push when Claude asks: the island's expanded view, the banner.
    func testN5_askedWhileAway() {
        guard startSandbox(agent: "Claude", title: "sandbox", first: "Run this Bash command exactly: sleep 12; echo ok. Then use the AskUserQuestion tool to ask me: tea or coffee?") else { return }
        for _ in 0..<40 {
            if let yes = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'choice-' AND label BEGINSWITH 'Yes'")).allElementsBoundByIndex.first(where: { $0.exists }) { yes.tap(); sleep(2) }
            if element("stop").exists { break }
            sleep(1)
        }
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        springboard.activate()
        say("away")
        // The question comes while you are away: a banner, the island.
        sleep(40)
        springShot("n5-home-after-question")
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.025)).press(forDuration: 1.2)
        sleep(2); springShot("n5-island-expanded")
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7)).tap(); sleep(1)
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.005))
            .press(forDuration: 0.1, thenDragTo: springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.6)))
        sleep(3); springShot("n5-notification-centre")
        let note = springboard.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] 'tea' OR label CONTAINS[c] 'coffee' OR label CONTAINS[c] 'answer'")).firstMatch
        if note.exists {
            note.press(forDuration: 1.2); sleep(2); springShot("n5-notification-actions")
            springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.05)).tap()
        } else { self.note("no notification about the question") }
        springboard.swipeUp(); sleep(1)
        app.activate(); sleep(3); shot("n5-back")
    }

    /// A push when a turn ends while you are away, and a reply written in the notification.
    func testN6_replyFromNotification() {
        guard startSandbox(agent: "Claude", title: "sandbox", first: "Reply with exactly: first hello") else { return }
        _ = waitFor("first hello", 150, "n6-first")
        send("Run this Bash command exactly: sleep 15; echo ok. Then reply with exactly: turn done")
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        springboard.activate()
        say("away")
        let banner = springboard.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'turn done'")).firstMatch
        var seen = false
        for i in 0..<60 {
            if banner.exists { seen = true; break }
            if i % 15 == 14 { springShot("n6-waiting-\(i + 1)s") }
            sleep(1)
        }
        springShot("n6-banner")
        guard seen else { note("no banner when the turn ended"); app.activate(); return }
        // Pulled down, the banner offers its reply field.
        banner.press(forDuration: 1.2); sleep(2); springShot("n6-actions")
        let reply = springboard.buttons.matching(NSPredicate(format: "label ==[c] 'Reply' OR label ==[c] 'Ответить'")).firstMatch
        if reply.exists { reply.tap(); sleep(1) }
        let field = springboard.textViews.firstMatch.exists ? springboard.textViews.firstMatch : springboard.textFields.firstMatch
        if field.waitForExistence(timeout: 5) {
            // The field takes several lines: a return there is a new line, not Send.
            field.typeText("Reply with exactly: from the banner")
            sleep(1); springShot("n6-typed")
            let send = springboard.buttons.matching(NSPredicate(format: "label ==[c] 'Send' OR label ==[c] 'Отправить'")).firstMatch
            if send.waitForExistence(timeout: 3) { send.tap() } else { note("no Send in the reply field") }
            sleep(2); springShot("n6-replied")
        } else { note("no reply field in the notification"); springShot("n6-no-field") }
        app.activate(); sleep(3)
        _ = waitFor("from the banner", 120, "n6-reply")
        back()
    }

    /// The Mac's host restarts while a chat is open (RESTART-HOST: the runner does it), then
    /// the app stays in the background for a while: it comes back, not stuck "Updating".
    func testN7_reconnect() {
        let first = rows.firstMatch
        guard wait(first, 10) else { return }
        first.tap()
        _ = wait(element("bottom-bar"), 10)
        sleep(3); shot("n7-open")
        say("RESTART-HOST")
        var lost = false
        for _ in 0..<25 { if element("connection").exists || element("connection-lost").exists { lost = true }; sleep(1) }
        shot("n7-during-restart")
        say("saw the link go: \(lost)")
        var back_ = false
        for _ in 0..<40 { if !element("connection").exists && !element("connection-lost").exists { back_ = true; break }; sleep(1) }
        shot("n7-after-restart")
        if !back_ { note("still not connected 40 s after the host restarted") }
        XCUIApplication(bundleIdentifier: "com.apple.springboard").activate()
        sleep(90)
        app.activate()
        sleep(2); shot("n7-back-2s")
        var fine = false
        for _ in 0..<20 { if !element("connection").exists && !element("connection-lost").exists { fine = true; break }; sleep(1) }
        shot("n7-back-later")
        if !fine { note("still showing the link state 20 s after coming back") }
        back()
    }

    /// The Live Activity when the app is away from the start: the turn begins, the app goes,
    /// the activity starts by push; when the turn ends it must say so, not keep counting.
    func testL2_liveWhileAway() {
        guard startSandbox(agent: "Codex", title: "sandbox", first: "Reply with exactly: away ready") else { return }
        _ = waitFor("away ready", 120, "l2-first")
        send("Run `sleep 40` in the shell and wait for it, then reply with exactly: away done")
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        springboard.activate()
        say("LIVE-AWAY")
        sleep(25)
        springShot("l2-island-working")
        sleep(45)
        say("LIVE-TURN-SHOULD-BE-DONE")
        springShot("l2-island-after-turn")
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.025)).press(forDuration: 1.2)
        sleep(2); springShot("l2-island-expanded-after-turn")
        springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7)).tap()
        sleep(30)
        springShot("l2-island-30s-later")
        app.activate(); sleep(3); shot("l2-app")
    }

    /// In the open settings sheet: picks another model than the one ticked, and the agent's
    /// next reply comes from it.
    private func switchModel(_ agent: String) {
        let model = element("model")
        guard wait(model, 15) else { note("\(agent): no Model row in its settings"); closeSheet(); return }
        model.tap(); sleep(2)
        let other = app.descendants(matching: .any).matching(identifier: "model-row").allElementsBoundByIndex.first { $0.exists && !$0.isSelected }
        guard let other else { note("\(agent): no other model to pick"); back(); closeSheet(); return }
        let name = other.label
        other.tap(); sleep(2); shot("\(agent)-model-picked")
        closeSheet()
        send("Reply with exactly: \(agent) switched")
        dismissKeyboard()
        _ = waitFor("\(agent) switched", 90, "\(agent)-switched")
        let line = element("meta-line")
        let shown = expectation(for: NSPredicate(format: "label CONTAINS[c] %@", name), evaluatedWith: line)
        if XCTWaiter().wait(for: [shown], timeout: 20) != .completed { note("\(agent): the header does not name \(name) after the switch: \(line.label)") }
        shot("\(agent)-after-switch")
    }

    // MARK: E. A sandbox Codex session

    func testE_sandboxCodex() {
        guard startSandbox(agent: "Codex", title: "sandbox", first: "Reply with exactly: codex hello") else { return }
        _ = waitFor("codex hello", 120, "codex-first")
        send("Run `sleep 15` in the shell, then reply with exactly: codex slept")
        sleep(5); shot("codex-working")
        let stop = element("stop")
        if wait(stop, 10) { stop.tap(); sleep(3); shot("codex-stopped") } else { note("codex: no Stop while working") }
        send("Reply with exactly: codex again")
        _ = waitFor("codex again", 90, "codex-again")
        let header = element("session-header")
        if header.exists { header.tap(); element("session-settings").tap(); sleep(2); shot("codex-details"); switchModel("codex") }
        // The effort, through Codex's `/model --reasoning=`.
        if header.exists {
            header.tap(); element("session-settings").tap(); sleep(2)
            let effort = element("effort")
            if wait(effort, 10) {
                effort.tap(); sleep(1)
                let low = ["Low", "Низкое"].map { app.buttons[$0] }.first { $0.exists }
                if let low { low.tap(); sleep(1); shot("codex-effort") } else { note("codex: no effort levels") }
            } else { note("codex: no Effort in its settings") }
            closeSheet()
            send("Reply with exactly: codex effort")
            dismissKeyboard()
            _ = waitFor("codex effort", 90, "codex-effort-reply")
        }
        back()
        tidy(name: ProcessInfo.processInfo.environment["SANDBOX_SUB"] ?? "mau-sandbox")
    }

    // MARK: E2. A sandbox Codex Desktop thread

    func testE2_sandboxCodexApp() {
        guard startSandbox(agent: "Codex", title: "sandbox", first: "Reply with exactly: codex app hello", holder: "codex-app") else { return }
        _ = waitFor("codex app hello", 120, "codex-app-first")
        send("Run `sleep 15` in the shell, then reply with exactly: codex app slept")
        sleep(5); shot("codex-app-working")
        let stop = element("stop")
        if wait(stop, 10) { stop.tap(); sleep(3); shot("codex-app-stopped") } else { note("Codex app: no Stop while working") }
        send("Reply with exactly: codex app again")
        _ = waitFor("codex app again", 90, "codex-app-again")
        back()
        // Codex Desktop's threads are under their own holder, not Herdr's.
        tidy(name: ProcessInfo.processInfo.environment["SANDBOX_SUB"] ?? "mau-sandbox", tab: "tab-codex-app")
    }
}
