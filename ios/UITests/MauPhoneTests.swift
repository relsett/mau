import XCTest

/// Runs on a real phone against its own paired Mac and real chats: it only scrolls and taps
/// the jump button, never types or sends. Run with TEST_RUNNER_MAU_PHONE=1 (and
/// TEST_RUNNER_PHONE_SESSIONS=<how many rows to visit>). The app writes its scroll trace to
/// Documents/trace.txt; the test prints what it did with times to line the two up.
@MainActor
final class MauPhoneTests: XCTestCase {
    private var app: XCUIApplication!
    private var problems: [String] = []
    private var only: String?

    override func setUp() async throws {
        continueAfterFailure = true
        let env = ProcessInfo.processInfo.environment
        app = XCUIApplication()
        // DEMO_ITEMS=<file>: the same moves in the simulator, on a real chat played by the demo.
        if let items = env["DEMO_ITEMS"] {
            app.launchEnvironment["MAU_DEMO"] = "1"
            app.launchEnvironment["MAU_DEMO_ITEMS"] = items
            if env["DEMO_BURST"] != nil { app.launchEnvironment["MAU_DEMO_ITEMS_BURST"] = "1" }
            only = "Relay reconnect"
        } else if env["MAU_PHONE"] != "1" && env["TEST_RUNNER_MAU_PHONE"] != "1" {
            throw XCTSkip("Set TEST_RUNNER_MAU_PHONE=1 to run on a paired phone")
        }
        app.launchEnvironment["MAU_TRACE"] = "1"
        // X_<name>=<value>: an experiment switch for the app (MAU_X_<name>).
        for (k, v) in env where k.hasPrefix("X_") { app.launchEnvironment["MAU_" + k] = v }
        if let o = env["PHONE_ONLY"] { only = o }
        app.launch()
    }

    private func say(_ s: String) {
        let t = Date().formatted(.dateTime.hour().minute().second().secondFraction(.fractional(3)))
        print("PHONE \(t) \(s)")
    }

    private func shot(_ name: String) {
        let a = XCTAttachment(screenshot: app.screenshot())
        a.name = name
        a.lifetime = .keepAlways
        add(a)
    }

    private func problem(_ s: String, _ name: String) {
        say("PROBLEM \(s)")
        problems.append(s)
        shot("problem-\(name)")
    }

    private func element(_ id: String) -> XCUIElement {
        app.descendants(matching: .any).matching(identifier: id).firstMatch
    }

    /// What of the chat shows: texts between the top bar and the controls, and texts below
    /// the controls' top (under their glass: the end is further down).
    private struct Look: CustomStringConvertible {
        var shown = 0
        var below = 0
        var lowest: CGFloat = 0
        var barTop: CGFloat = 0
        var description: String { "shown \(shown), below the controls \(below), lowest text ends at \(Int(lowest)), controls at \(Int(barTop))" }
    }

    private func look() -> Look {
        var l = Look()
        guard let root = try? app.snapshot() else { return l }
        var bar: CGRect?
        var nav: CGFloat = 0
        var scroll: XCUIElementSnapshot?
        func find(_ s: XCUIElementSnapshot) {
            if s.identifier == "bottom-bar" { bar = s.frame }
            if s.elementType == .navigationBar { nav = max(nav, s.frame.maxY) }
            if s.elementType == .scrollView, s.frame.height > (scroll?.frame.height ?? 0) { scroll = s }
            s.children.forEach(find)
        }
        find(root)
        guard let bar, let scroll else { return l }
        l.barTop = bar.minY
        func texts(_ s: XCUIElementSnapshot) {
            if s.elementType == .staticText || s.elementType == .textView, s.frame.height > 4 {
                let f = s.frame
                if f.maxY > nav + 4 && f.minY < bar.minY - 4 { l.shown += 1; l.lowest = max(l.lowest, f.maxY) }
                if f.minY > bar.minY + 8 && f.minY < bar.maxY { l.below += 1 }
            }
            s.children.forEach(texts)
        }
        texts(scroll)
        return l
    }

    private func atEnd(_ what: String, _ name: String) {
        let down = element("to-bottom")
        var l = look()
        // Give it a moment: a jump may take a frame or two to land.
        for _ in 0..<10 where down.exists || l.below > 0 {
            usleep(300_000)
            l = look()
        }
        say("\(what): button \(down.exists), \(l)")
        if l.shown == 0 { problem("\(what): empty screen (\(l))", name) }
        else if down.exists || l.below > 0 { problem("\(what): not at the end (button \(down.exists), \(l))", name) }
        else { shot(name) }
    }

    /// The session's name in a row's label ("Unread, <name>, 2 min, …, Working").
    private static func title(_ label: String) -> String {
        label.components(separatedBy: ", ").first { $0 != "Unread" } ?? label
    }

    func testRealChats() {
        let rows = app.descendants(matching: .any).matching(identifier: "session-row")
        XCTAssertTrue(rows.firstMatch.waitForExistence(timeout: 30), "no sessions")
        sleep(2)
        let n = Int(ProcessInfo.processInfo.environment["PHONE_SESSIONS"] ?? ProcessInfo.processInfo.environment["TEST_RUNNER_PHONE_SESSIONS"] ?? "") ?? 5
        let labels = rows.allElementsBoundByIndex.map(\.label).filter { only == nil || $0.contains(only!) }.prefix(n)
        say("sessions: \(labels)")
        let window = app.windows.firstMatch
        let top = window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.25))
        let low = window.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.7))
        let down = element("to-bottom")
        for (i, label) in labels.enumerated() {
            let row = app.descendants(matching: .any)
                .matching(NSPredicate(format: "identifier == 'session-row' AND label CONTAINS %@", Self.title(label))).firstMatch
            guard row.waitForExistence(timeout: 5) else { say("row \(i) gone: \(label)"); continue }
            say("open \(i): \(label.prefix(60))")
            row.tap()
            XCTAssertTrue(element("bottom-bar").waitForExistence(timeout: 10), "session \(i) did not open")
            sleep(3)
            atEnd("s\(i) opened", "s\(i)-open")

            // Up a little by hand, then the button as soon as the finger is off.
            top.press(forDuration: 0.05, thenDragTo: low, withVelocity: .fast, thenHoldForDuration: 0)
            top.press(forDuration: 0.05, thenDragTo: low, withVelocity: .fast, thenHoldForDuration: 0)
            say("s\(i) flicked up 2, button \(down.exists)")
            if down.exists { say("s\(i) tap"); down.tap(); atEnd("s\(i) jump after flick", "s\(i)-flick") }
            else { problem("s\(i): no jump button after reading up", "s\(i)-nobutton") }

            // Far up, at rest, then the button.
            for _ in 0..<8 { top.press(forDuration: 0.05, thenDragTo: low, withVelocity: .fast, thenHoldForDuration: 0) }
            sleep(2)
            say("s\(i) far up, button \(down.exists)")
            if down.exists { say("s\(i) tap"); down.tap(); atEnd("s\(i) jump from far up", "s\(i)-far") }
            else { problem("s\(i): no jump button far up", "s\(i)-nobutton-far") }

            // Slow drag up held, let go, wait, back down by hand to the very end.
            top.press(forDuration: 0.3, thenDragTo: low, withVelocity: .slow, thenHoldForDuration: 0.3)
            sleep(1)
            for _ in 0..<3 { low.press(forDuration: 0.05, thenDragTo: top, withVelocity: .fast, thenHoldForDuration: 0) }
            sleep(2)
            atEnd("s\(i) back down by hand", "s\(i)-hand")

            // Twice more: the button over and over.
            for k in 0..<3 {
                for _ in 0..<(2 + k * 2) { top.press(forDuration: 0.05, thenDragTo: low, withVelocity: .fast, thenHoldForDuration: 0) }
                if down.exists { say("s\(i) tap \(k)"); down.tap(); atEnd("s\(i) jump \(k)", "s\(i)-jump\(k)") }
                else { problem("s\(i) round \(k): no jump button", "s\(i)-nobutton\(k)") }
            }

            let back = app.navigationBars.buttons.element(boundBy: 0)
            if back.exists { back.tap() } else { app.swipeRight() }
            sleep(2)
        }
        say("problems: \(problems.count)")
        for p in problems { say("  \(p)") }
        XCTAssertTrue(problems.isEmpty, problems.joined(separator: "\n"))
    }
}
