import Foundation
import XCTest
@testable import VendettaKit

/// Replays fixtures/kit/transcript.json: view modes and folded runs, numbered options, plans and queued cards.
final class TranscriptFixturesTests: XCTestCase {
    func fixture() throws -> JSON {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../../../fixtures/kit/transcript.json").standardized
        return try JSON.parse(String(contentsOf: url, encoding: .utf8))
    }

    func state(_ messages: JSON, queues: JSON = [], progress: JSON = []) -> ChatState {
        var state = ChatState()
        _ = state.apply([
            "type": "snapshot", "epoch": "e", "seq": 1, "device": "d", "groups": [], "topics": [], "root_read": "0", "queues": queues,
            "progress": progress,
            "features": ["personal_hub": false, "narration": false, "narration_rewrite": false, "voice_max_seconds": 900],
            "messages": messages,
        ])
        return state
    }

    func mode(_ name: String?) -> ViewMode {
        switch name {
        case "reply": .reply
        case "all": .all
        default: .normal
        }
    }

    func testModesFoldRunsAsListed() throws {
        for c in try fixture()["cases"].array ?? [] {
            let options = RowsOptions(
                rows: 60, showThinking: c["thinking"].bool ?? false, showToolCalls: true, running: c["running"].bool ?? false,
                mode: mode(c["mode"].string))
            let shown: [JSON] = state(c["messages"]).rows(nil, options).shown.map { m in
                .array((m.parts ?? []).map { part in
                    var fields: [String: JSON] = ["kind": .string(part.kind.rawValue), "text": .string(part.text)]
                    if let run = part.run { fields["label"] = .string(run.label) }
                    return .object(fields)
                })
            }
            let expected: [JSON] = (c["expected"].array ?? []).map { m in
                .array((m["parts"].array ?? []).map { part in
                    var fields: [String: JSON] = ["kind": part["kind"], "text": part["text"]]
                    if part["run"] != .null { fields["label"] = part["run"]["label"] }
                    return .object(fields)
                })
            }
            XCTAssertEqual(shown, expected, "\(c["name"])")
        }
    }

    func testAPlanIsOneBar() throws {
        for c in try fixture()["plans"].array ?? [] {
            let state = state([], progress: [["topic": "t", "progress": c["progress"]]])
            let bar = state.planBar("t")
            if c["expected"] == .null {
                XCTAssertNil(bar, "\(c["name"])")
                continue
            }
            XCTAssertEqual(bar?.done, c["expected"]["done"].int, "\(c["name"])")
            XCTAssertEqual(bar?.total, c["expected"]["total"].int, "\(c["name"])")
            XCTAssertEqual(bar?.step, c["expected"]["step"].string, "\(c["name"])")
            XCTAssertEqual(bar?.stepStatus?.rawValue, c["expected"]["stepStatus"].string, "\(c["name"])")
            XCTAssertEqual(bar?.says, c["expected"]["says"].string, "\(c["name"])")
            XCTAssertEqual(bar?.finished, c["expected"]["finished"].bool, "\(c["name"])")
        }
    }

    func testWaitingMessagesAndTheQueueAreCards() throws {
        for c in try fixture()["queued"].array ?? [] {
            let messages: [JSON] = (c["messages"].array ?? []).map { m in
                guard case .object(var fields) = m else { return m }
                fields["topic"] = "t"
                return .object(fields)
            }
            let queues: JSON = c["queue"] == .null ? [] : [c["queue"]]
            let queued = state(.array(messages), queues: queues).queued("t", running: c["running"].bool!, deliversNow: c["deliversNow"].bool!)
            XCTAssertEqual(queued.paused, c["expected"]["paused"].bool, "\(c["name"])")
            XCTAssertEqual(queued.cards.map(\.id), (c["expected"]["cards"].array ?? []).compactMap { $0["id"].string }, "\(c["name"])")
            XCTAssertEqual(
                queued.cards.map { $0.actions.map(\.rawValue) },
                (c["expected"]["cards"].array ?? []).map { ($0["actions"].array ?? []).compactMap(\.string) }, "\(c["name"])")
        }
    }

    func testALiveQuestionsLookNumbersItsOptions() throws {
        for c in try fixture()["questions"].array ?? [] {
            var message: [String: JSON] = [
                "id": "1", "from": "agent", "ts": 1, "kind": "text", "format": "question", "text": "Per key or per IP?", "rev": 1,
                "question": c["question"],
            ]
            if c["buttons"].bool ?? true { message["buttons"] = [[["text": "Per key", "data": "q:1:0"]]] }
            let rows = state([.object(message)]).rows(nil, RowsOptions(rows: 60, showThinking: false, showToolCalls: true))
            let look = rows.looks["1"]
            XCTAssertEqual(look?.options.map(\.label), (c["options"].array ?? []).compactMap { $0["label"].string }, "\(c["name"])")
            XCTAssertEqual(look?.options.map(\.key), (c["options"].array ?? []).map { $0["key"].string }, "\(c["name"])")
            XCTAssertEqual(look?.submitsOnPick, c["submitsOnPick"].bool, "\(c["name"])")
        }
    }
}
