import Foundation
import XCTest

@testable import LiveActivity

/// Replays fixtures/kit/live.json: every content the kit accepts decodes with
/// plain `Codable`, as ActivityKit decodes a push's `content-state`, and
/// encodes back to the same JSON. Codable ignores unknown keys, so of the
/// kit's refusals only wrong shapes fail here; the server refuses the rest.
final class LiveActivityTests: XCTestCase {
    private func fixture() throws -> [String: Any] {
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .appendingPathComponent("../../../../../fixtures/kit/live.json").standardized
        return try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as! [String: Any]
    }

    func testKitContentsDecodeAndEncodeUnchanged() throws {
        let valid = try fixture()["valid"] as! [[String: Any]]
        XCTAssertFalse(valid.isEmpty)
        for case_ in valid {
            let json = try JSONSerialization.data(withJSONObject: case_["content"]!)
            let content = try JSONDecoder().decode(LiveContent.self, from: json)
            let back = try JSONSerialization.jsonObject(with: JSONEncoder().encode(content)) as! NSDictionary
            XCTAssertEqual(back, case_["content"] as! NSDictionary, "\(case_["name"]!)")
        }
    }

    func testWrongShapesFailToDecode() {
        for json in [#"{"subtitle":"no title"}"#, #"{"title":"x","progress":{"value":"3"}}"#, #"{"title":"x","timer":{"ends":"soon"}}"#] {
            XCTAssertThrowsError(try JSONDecoder().decode(LiveContent.self, from: Data(json.utf8)), json)
        }
    }

    func testUnknownTonesAndKeysStillDecode() throws {
        let content = try JSONDecoder().decode(
            LiveContent.self, from: Data(#"{"title":"x","tone":"sparkle","status":{"text":"Rest","tone":"new"},"later":1}"#.utf8))
        XCTAssertEqual(content.tone, "sparkle")
        XCTAssertEqual(content.status?.tone, "new")
    }

    func testAttributesAreTheServersShape() throws {
        let attributes = try JSONDecoder().decode(LiveAttributes.self, from: Data(#"{"kind":"agent","key":"agent.conv-1.1800000000000"}"#.utf8))
        XCTAssertEqual(attributes, LiveAttributes(kind: .agent, key: "agent.conv-1.1800000000000"))
    }

    func testSourceDecodesAndEncodesWhenSet() throws {
        let content = try JSONDecoder().decode(
            LiveContent.self, from: Data(#"{"title":"Bracket print","source":"bambu-watch-p1p"}"#.utf8))
        XCTAssertEqual(content.source, "bambu-watch-p1p")
        XCTAssertNil(content.link)
        let bare = try JSONSerialization.jsonObject(with: JSONEncoder().encode(LiveContent(title: "x"))) as! [String: Any]
        XCTAssertNil(bare["source"])
    }

    func testLinksAndProgress() {
        XCTAssertEqual(LiveContent(title: "x", topic: "t-1").link?.absoluteString, "vendetta://topic/t-1")
        XCTAssertNil(LiveContent(title: "x").link)
        XCTAssertEqual(LiveContent.Progress(value: 3, total: 5).fraction, 0.6, accuracy: 1e-9)
    }

    func testUsageIsLowUnderTwentyAndCriticalUnderTen() throws {
        let content = try JSONDecoder().decode(
            LiveContent.self,
            from: Data(#"{"title":"x","usage":[{"name":"Claude","left":20,"window":"5h","resets":1800000000000},{"name":"Codex","left":9,"window":"wk"}]}"#.utf8))
        let usage = try XCTUnwrap(content.usage)
        XCTAssertEqual(usage.map(\.low), [false, true])
        XCTAssertEqual(usage.map(\.critical), [false, true])
        XCTAssertEqual(usage[0].resets, 1_800_000_000_000)
        XCTAssertFalse(LiveContent.Usage(name: "Claude", left: 10, window: "5h").critical)
        XCTAssertTrue(LiveContent.Usage(name: "Claude", left: 19, window: "5h").low)
    }

    func testTheFleetWordsItselfAndDrawsOneSegmentPerAgent() {
        let busy = LiveFleet(.init(needs: 2, working: 3, approvals: 1, ready: 2, machines: 2))
        XCTAssertEqual(busy.headline, "2 need you")
        XCTAssertEqual(busy.subline, "3 working · 2 ready · across 2 machines")
        XCTAssertEqual(busy.segments.map(\.tone), ["alarm", "ask", "live", "accent"])
        XCTAssertEqual(busy.segments.map(\.count), [1, 1, 3, 2])
        XCTAssertEqual(busy.total, 7)
        XCTAssertEqual(LiveFleet(.init(needs: 1, working: 0)).headline, "1 needs you")
        let working = LiveFleet(.init(needs: 0, working: 4, machines: 2))
        XCTAssertEqual(working.headline, "4 working")
        XCTAssertEqual(working.subline, "across 2 machines")
        let ready = LiveFleet(.init(needs: 0, working: 0, ready: 3, machines: 1))
        XCTAssertEqual(ready.headline, "3 ready")
        XCTAssertNil(ready.subline)
        let quiet = LiveFleet(nil)
        XCTAssertEqual(quiet.headline, "All quiet")
        XCTAssertNil(quiet.subline)
        XCTAssertEqual(quiet.total, 0)
        // Approvals never outnumber what needs the owner.
        XCTAssertEqual(LiveFleet(.init(needs: 1, working: 0, approvals: 5)).segments.map(\.count), [1])
    }

    func testAsksDecodeWithTheirAnswersAndLinkTheirChat() throws {
        let content = try JSONDecoder().decode(
            LiveContent.self,
            from: Data(
                #"{"title":"x","asks":[{"kind":"approval","topic":"t 1","message":"m2","agent":"Checkout","options":[{"label":"Allow","data":"a:allow"}]}],"failure":"Not sent"}"#
                    .utf8))
        let ask = try XCTUnwrap(content.asks?.first)
        XCTAssertTrue(ask.approval)
        XCTAssertEqual(ask.options?.first?.data, "a:allow")
        XCTAssertEqual(ask.link?.absoluteString, "vendetta://topic/t%201")
        XCTAssertEqual(content.failure, "Not sent")
    }

    @MainActor func testAnAnswerWaitsForTheAppsHandlerAndReturnsItsFailure() async {
        LiveAnswer.handler = { topic, message, data in "\(topic)/\(message)/\(data)" }
        let failure = await LiveAnswer.perform(topic: "t", message: "m", data: "d")
        XCTAssertEqual(failure, "t/m/d")
        LiveAnswer.handler = nil
    }
}
