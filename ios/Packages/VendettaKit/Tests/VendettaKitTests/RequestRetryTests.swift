import XCTest

@testable import VendettaKit

/// A request refused as busy ran nothing: reads are asked again, changes never.
final class RequestRetryTests: XCTestCase {
    func testABusyRefusalSettlesItsRequestAsBusy() {
        var state = ChatState()
        let busy = state.apply([
            "type": "error", "code": "busy", "request": "jobs", "id": "r1",
            "message": "Too many requests at once; try again shortly",
        ])
        guard case .result(let result) = busy.first else { return XCTFail("not settled: \(busy)") }
        XCTAssertEqual(result.request, "r1")
        XCTAssertFalse(result.ok)
        XCTAssertTrue(result.busy)
        XCTAssertFalse(result.uncertain)
        let refused = state.apply(["type": "error", "code": "request", "request": "jobs", "id": "r2", "message": "No"])
        guard case .result(let other) = refused.first else { return XCTFail("not settled: \(refused)") }
        XCTAssertFalse(other.busy)
    }

    func testReadsAreAskedAgainAndChangesNeverAre() {
        for (kind, action) in [
            ("agents", "options"), ("agents", "history"), ("agents", "projects"), ("schedule", "list"),
        ] {
            XCTAssertTrue(RequestRetry.isRead(kind: kind, action: action), "\(kind) \(action)")
        }
        for (kind, action) in [
            ("agents", "create"), ("agents", "delete"),
            ("schedule", "run"), ("task", "mutate"), ("page", "save"), ("narrate", ""),
        ] {
            XCTAssertFalse(RequestRetry.isRead(kind: kind, action: action), "\(kind) \(action)")
        }
    }

    func testThePausesAddUpToAboutTenSeconds() {
        XCTAssertEqual(RequestRetry.busyPauses.reduce(0, +), 10)
        XCTAssertEqual(RequestRetry.busyPauses, RequestRetry.busyPauses.sorted())
    }
}
