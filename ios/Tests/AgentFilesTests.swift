import XCTest
@testable import Mau

@MainActor
final class AgentFilesTests: XCTestCase {
    func testLinksToFilesLoseTheirLineNumbers() {
        XCTAssertEqual(AgentFiles.target("/abs/app.py:12"), "/abs/app.py")
        XCTAssertEqual(AgentFiles.target("/abs/app.py:12:4"), "/abs/app.py")
        XCTAssertEqual(AgentFiles.target("services/AGENTS.md#L29-L30"), "services/AGENTS.md")
        XCTAssertEqual(AgentFiles.target("README.md:3"), "README.md")
        XCTAssertEqual(AgentFiles.target("file:///Users/me/my%20notes.md"), "/Users/me/my notes.md")
        XCTAssertEqual(AgentFiles.target("/Users/me/my%20notes.md"), "/Users/me/my notes.md")
        XCTAssertEqual(AgentFiles.target("plan.md"), "plan.md")
    }

    func testWebLinksAndAnchorsAreNotFiles() {
        XCTAssertNil(AgentFiles.target("https://example.com/report.html"))
        XCTAssertNil(AgentFiles.target("mailto:me@example.com"))
        XCTAssertNil(AgentFiles.target("#section"))
        XCTAssertNil(AgentFiles.target("app://connector"))
        XCTAssertNil(AgentFiles.target("x-apple.systempreferences:com.apple.preference"))
        XCTAssertNil(AgentFiles.target("out/"))
    }

    func testMessagesNameDocumentsNotCode() {
        let text = """
            Done: [report.md](/Users/me/app/out/report.md:1) and the page `/Users/me/app/out/index.html`.
            The plan is in `docs/plan.md`; I changed [app.py](/Users/me/app/app.py:12) and `src/main.rs`.
            Chart: /Users/me/app/out/chart.png. See https://example.com/x.pdf and /api/v1/users.json in the logs.
            """
        XCTAssertEqual(AgentFiles.named(in: text), [
            "/Users/me/app/out/report.md", "/Users/me/app/out/index.html", "docs/plan.md", "/Users/me/app/out/chart.png",
        ])
        XCTAssertEqual(AgentFiles.cards(in: text), ["/Users/me/app/out/report.md", "/Users/me/app/out/index.html", "docs/plan.md"])
    }

    func testSessionFilesJoinWrittenAndNamedLatestFirst() {
        func item(_ idx: UInt64, _ role: Role, _ text: String, files: [String] = []) -> ChatItem {
            ChatItem(idx: idx, role: role, text: text, detail: nil, atMs: Int64(idx),
                     tool: role == .tool ? Tool(name: "Write", state: .done, output: nil, agent: nil, files: files) : nil, clipped: false)
        }
        let items = [
            item(0, .tool, "Write report.md", files: ["/p/out/report.md"]),
            item(1, .assistant, "Wrote `out/report.md` and `notes.txt`."),
            item(2, .tool, "Edit main.rs", files: ["/p/src/main.rs"]),
        ]
        let files = SessionFiles.of(items, cwd: "/p")
        XCTAssertEqual(files.map(\.full), ["/p/src/main.rs", "/p/notes.txt", "/p/out/report.md"])
        XCTAssertEqual(files.map(\.wrote), [true, false, true])
        XCTAssertEqual(SessionFilesView.folder("/w/p/out/report.md", cwd: "/w/p"), "p/out")
        XCTAssertEqual(SessionFilesView.folder("/w/p/notes.txt", cwd: "/w/p"), "p")
        XCTAssertEqual(SessionFilesView.folder("/q/a.md", cwd: "/p"), "/q")
    }

    func testMacOSRefusalSaysWhatToDoOnTheMac() {
        // As host/src/files.rs `open_error` words it.
        let exe = "/Users/me/.local/bin/mau-host"
        let raw = "~/Documents/r.pdf: macOS keeps Mau out of this folder (Full Disk Access for \(exe)). On the Mac: System Settings → Privacy & Security → Full Disk Access, add mau-host with + and turn it on, then run `mau install`."
        let refused = MauError.Rejected(message: raw)
        XCTAssertEqual(MauError.keptOut(raw), exe)
        XCTAssertEqual(refused.message, String(localized: "macOS blocks this folder. On the Mac: System Settings → Privacy & Security → Full Disk Access, add \(exe) with + and turn it on, then run “mau install”."))
        // A file name that says the same is not the refusal.
        let named = "Full Disk Access for x).md: not a file the agent named"
        XCTAssertEqual(MauError.Rejected(message: named).message, named)
        XCTAssertEqual(MauError.Rejected(message: "r.pdf: not a file the agent named").message, "r.pdf: not a file the agent named")
    }
}
