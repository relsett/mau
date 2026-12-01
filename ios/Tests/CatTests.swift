import UIKit
import XCTest
@testable import Mau

/// The moving cat in a list card.
@MainActor
final class CatTests: XCTestCase {
    /// Two frames of one colour each.
    private func frames() -> [CGImage] {
        [UIColor.red, .blue].map { color in
            UIGraphicsImageRenderer(size: CGSize(width: 4, height: 4)).image { ctx in
                color.setFill()
                ctx.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
            }.cgImage!
        }
    }

    /// A list redrawing a card in place calls the cell's `prepareForReuse`, which takes the
    /// animations off every view in it: the cat keeps turning all the same (it stood still in
    /// Recent once its agent finished).
    func testTheCatKeepsTurningThroughACellReuse() {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 200, height: 200))
        let cell = UICollectionViewListCell(frame: CGRect(x: 0, y: 0, width: 200, height: 60))
        let cat = FramesLayerView(frame: CGRect(x: 0, y: 0, width: 48, height: 48))
        cell.contentView.addSubview(cat)
        window.addSubview(cell)
        window.isHidden = false
        cat.show(frames(), moving: true, phase: 0)
        XCTAssertTrue(cat.turning, "the cat does not turn on screen")
        cell.prepareForReuse()
        XCTAssertTrue(cat.turning, "a cell reuse stopped the cat")
        cat.show(frames(), moving: false, phase: 0)
        XCTAssertFalse(cat.turning, "a still cat turns")
    }
}
