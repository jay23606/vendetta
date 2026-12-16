import XCTest

@testable import VendettaKit

final class OverviewTests: XCTestCase {
    func agent(_ state: String) -> JSON {
        [
            "id": "a", "title": "A", "provider": "codex", "project": "p", "state": .string(state), "detail": "",
            "updated_ms": 1, "conversation_key": "k", "kept": false, "muted": false, "ephemeral": false,
        ]
    }

    func testReadsAnAgentCardsAgent() throws {
        let asking = try agent("approval").decode(WireOverviewAgent.self)
        XCTAssertEqual(asking.state, .approval)
        XCTAssertNil(asking.peek)
        guard case .object(var working) = agent("running") else { return XCTFail("an object") }
        working["peek"] = [["owner": true, "response": false, "text": "Fix it", "ts_ms": 1]]
        XCTAssertEqual(
            try JSON.object(working).decode(WireOverviewAgent.self).peek, [WireOverviewMessage(owner: true, response: false, text: "Fix it", ts_ms: 1)])
    }

    func testReadsTimesBrieflyInTheGivenZone() throws {
        let utc = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let now = Date(timeIntervalSince1970: 1_793_088_000)  // 2026-10-27T08:00:00Z
        let ms = { (seconds: TimeInterval) in Int64((now.timeIntervalSince1970 + seconds) * 1000) }
        XCTAssertEqual(Overview.ago(0, now: now), "")
        XCTAssertEqual(Overview.ago(ms(-300), now: now), "5m")
        XCTAssertEqual(Overview.ago(ms(-3 * 3600), now: now), "3h")
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../../../fixtures/kit/overview.json").standardized
        let cases = try JSON.parse(String(contentsOf: url, encoding: .utf8))
        func zone(_ offset: JSON) -> TimeZone { TimeZone(secondsFromGMT: (offset.int ?? 0) / 1000)! }
        func date(_ ms: JSON) -> Date { Date(timeIntervalSince1970: (ms.number ?? 0) / 1000) }
        for c in cases["when"].array ?? [] {
            XCTAssertEqual(Overview.when(Int64(c["ms"].int ?? 0), now: date(c["now"]), zone: zone(c["offset"])), c["text"].string)
        }
        for c in cases["due"].array ?? [] {
            let t = c["task"]
            let task = WireOverviewTask(
                id: "t", title: "T", project: nil, due_ms: t["due_ms"].int.map(Int64.init), all_day: t["all_day"] == .bool(true),
                deadline: t["deadline"] == .bool(true), overdue: t["overdue"] == .bool(true))
            XCTAssertEqual(Overview.due(task, zone: zone(c["offset"]), now: date(c["now"])), c["text"].string)
        }
    }
}
