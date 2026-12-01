import XCTest
@testable import Mau

final class LiveLinkTests: XCTestCase {
    func testASessionGoesThereAndBack() throws {
        for id in ["demo:1", "herdr:w1:p3", "tmux/main 2"] {
            let url = try XCTUnwrap(LiveLink.url(session: id))
            XCTAssertEqual(url.scheme, "mau")
            XCTAssertEqual(LiveLink.session(in: url), id)
        }
    }

    func testOtherLinksOpenNothing() {
        XCTAssertNil(LiveLink.session(in: URL(string: "https://session/demo:1")!))
        XCTAssertNil(LiveLink.session(in: URL(string: "mau://other/demo:1")!))
        XCTAssertNil(LiveLink.session(in: URL(string: "mau://session/")!))
    }
}
