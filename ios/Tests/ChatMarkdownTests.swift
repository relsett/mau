import XCTest
@testable import Mau

@MainActor
final class ChatMarkdownTests: XCTestCase {
    private func kinds(_ text: String) -> [String] {
        Markdown.parse(text).map { block in
            switch block.kind {
            case .heading(let s): "h:" + String(s.characters)
            case .text(let s): "t:" + String(s.characters)
            case .code: "code"
            case .table: "table"
            }
        }
    }

    func testOnlyHashAndSpaceMakeAHeading() {
        XCTAssertEqual(kinds("# Cause"), ["h:Cause"])
        XCTAssertEqual(kinds("###### Six"), ["h:Six"])
        XCTAssertEqual(kinds("#123 is fixed"), ["t:#123 is fixed"])
        XCTAssertEqual(kinds("#!/bin/sh"), ["t:#!/bin/sh"])
        XCTAssertEqual(kinds("####### seven"), ["t:####### seven"])
    }

    func testCommandsToRunAreTheBangOnes() {
        XCTAssertEqual(RunCommand.parse("! bin/deploy prod"), "! bin/deploy prod")
        XCTAssertEqual(RunCommand.parse("  ! lt-skills login\n"), "! lt-skills login")
        // A long command goes on over lines where the line before says so.
        XCTAssertEqual(RunCommand.parse("! cd infra && \\\n  tofu apply"), "! cd infra && \\\n  tofu apply")
        XCTAssertEqual(RunCommand.parse("! make &&\n  make test"), "! make &&\n  make test")
        XCTAssertEqual(RunCommand.parse("! ps aux |\n  grep mau"), "! ps aux |\n  grep mau")
        // Anything else under it (a second command, its output) does not go with it.
        XCTAssertNil(RunCommand.parse("! one\n! two"))
        XCTAssertNil(RunCommand.parse("! npm install\nnpm test --update-snapshots"))
        XCTAssertNil(RunCommand.parse("! cd x \\\n! two"))
        // Templates need your words first.
        XCTAssertNil(RunCommand.parse("! <command>"))
        XCTAssertNil(RunCommand.parse("! yc config profile activate <профиль>"))
        XCTAssertNil(RunCommand.parse("! …"))
        XCTAssertNil(RunCommand.parse("! tail -f logs/..."))
        XCTAssertNil(RunCommand.parse("! cp ... /tmp"))
        XCTAssertNil(RunCommand.parse("! export API_KEY=YOUR_KEY"))
        // A git range is not a template.
        XCTAssertEqual(RunCommand.parse("! git log v2.3...v2.4"), "! git log v2.3...v2.4")
        // Not shell mode: no space after "!", or nothing after it.
        XCTAssertNil(RunCommand.parse("!important"))
        XCTAssertNil(RunCommand.parse("!= nil"))
        XCTAssertNil(RunCommand.parse("! "))
        XCTAssertNil(RunCommand.parse("bin/deploy prod"))
        // Redirections are not templates.
        XCTAssertEqual(RunCommand.parse("! sort < in.txt > out.txt"), "! sort < in.txt > out.txt")
    }

    func testMessagesFindTheirCommands() {
        let blocks = Markdown.parse("Run `! bin/deploy prod`, then `! bin/deploy prod` again or `! <command>`; `ls` is just a name.\n\n```\n! lt-skills login\n```\n\n```\nlet x = 1\n```")
        XCTAssertEqual(blocks.map(\.run), [["! bin/deploy prod"], ["! lt-skills login"], []])
    }

    func testACutMessageOffersNoCommandFromItsOpenBlock() {
        // Cut inside the block (a long message clipped, or one still coming): not offered.
        XCTAssertEqual(Markdown.parse("Run this:\n\n```\n! rm -rf build \\").map(\.run), [[], []])
        XCTAssertEqual(Markdown.parse("Run this:\n\n```\n! rm -rf build\n```").map(\.run), [[], ["! rm -rf build"]])
    }

    func testCopiedMessagesReadAsShown() {
        let text = "## Done\nThe **test** waits for `isLoggedIn`; see [notes](https://example.com).\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```\nlet x = 1\n```"
        XCTAssertEqual(Markdown.plain(text), "Done\n\nThe test waits for isLoggedIn; see notes.\n\nA\tB\n1\t2\n\nlet x = 1")
    }

    func testOnlyWebAndMailLinksOpen() {
        XCTAssertTrue(SafeLinks.opens(URL(string: "https://example.com/a")!))
        XCTAssertTrue(SafeLinks.opens(URL(string: "HTTP://example.com")!))
        XCTAssertTrue(SafeLinks.opens(URL(string: "mailto:me@example.com")!))
        XCTAssertFalse(SafeLinks.opens(URL(string: "tel:123")!))
        XCTAssertFalse(SafeLinks.opens(URL(string: "file:///etc/passwd")!))
        XCTAssertFalse(SafeLinks.opens(URL(string: "shortcuts://run-shortcut?name=x")!))
        XCTAssertEqual(SafeLinks.destination(URL(string: "https://evil.example.com/login")!), "evil.example.com")
        XCTAssertEqual(SafeLinks.destination(URL(string: "mailto:me@example.com?subject=hi")!), "me@example.com")
    }
}
