@testable import Vendetta
import XCTest

final class RowSizeTests: XCTestCase {
    /// Each size is tighter than the next, and Compact keeps a 44 pt tap target.
    func testSizesOrderAndCompactTapTarget() {
        let sizes = RowSize.allCases
        XCTAssertEqual(sizes, [.compact, .regular, .large])
        for (small, big) in zip(sizes, sizes.dropFirst()) {
            XCTAssertLessThan(small.pad(), big.pad())
            XCTAssertLessThan(small.lineGap, big.lineGap)
            XCTAssertLessThan(small.minHeight, big.minHeight)
            XCTAssertLessThan(small.headerAbove, big.headerAbove)
        }
        XCTAssertGreaterThanOrEqual(RowSize.compact.minHeight, 44)
        // A dragged row shrinks the same at every size.
        XCTAssertEqual(Set(sizes.map { $0.pad(shrunk: true) }).count, 1)
    }
}
