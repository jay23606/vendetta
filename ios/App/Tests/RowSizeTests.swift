@testable import Vendetta
import XCTest

final class RowSizeTests: XCTestCase {
    /// Regular is the list as it always looked.
    func testRegularKeepsTodaysRows() {
        let size = RowSize.regular
        XCTAssertEqual(size.mark(nested: false), 28)
        XCTAssertEqual(size.mark(nested: true), 24)
        XCTAssertEqual(size.pad(), 8)
        XCTAssertEqual(size.gap, 12)
        XCTAssertEqual(size.lineGap, 2)
        XCTAssertEqual(size.minHeight, 52)
        XCTAssertEqual(size.headerAbove, Quiet.Metrics.sectionAbove - 8)
    }

    /// Each size is tighter than the next, and Compact keeps a 44 pt tap target.
    func testSizesOrderAndCompactTapTarget() {
        let sizes = RowSize.allCases
        XCTAssertEqual(sizes, [.compact, .regular, .large])
        for (small, big) in zip(sizes, sizes.dropFirst()) {
            XCTAssertLessThan(small.mark(nested: false), big.mark(nested: false))
            XCTAssertLessThan(small.mark(nested: true), big.mark(nested: true))
            XCTAssertLessThan(small.pad(), big.pad())
            XCTAssertLessThan(small.minHeight, big.minHeight)
            XCTAssertLessThan(small.headerAbove, big.headerAbove)
        }
        XCTAssertGreaterThanOrEqual(RowSize.compact.minHeight, 44)
        // A dragged row shrinks the same at every size.
        XCTAssertEqual(Set(sizes.map { $0.mark(nested: false, shrunk: true) }).count, 1)
    }

}
