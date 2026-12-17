import XCTest

@testable import VendettaKit

/// Replays fixtures/kit/turn.json through the kit: when a running turn began,
/// over the chat's messages, and the call its working line shows.
final class ElapsedTests: XCTestCase {
    func fixture() throws -> JSON {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../../../fixtures/kit/turn.json").standardized
        return try JSON.parse(String(contentsOf: url, encoding: .utf8))
    }

    func tools(_ json: JSON) -> [ToolCall] {
        (json.array ?? []).map { ToolCall(name: $0["name"].string ?? "", detail: $0["detail"].string, done: $0["done"].bool ?? false) }
    }

    func call(_ json: JSON) -> ToolCall? { json == .null ? nil : tools([json]).first }

    func testTheWorkingLineSaysHowLongTheTurnHasTaken() {
        XCTAssertEqual(Elapsed.text(0), "0s")
        XCTAssertEqual(Elapsed.text(12.9), "12s")
        XCTAssertEqual(Elapsed.text(80), "1m 20s")
        XCTAssertEqual(Elapsed.text(3780), "1h 3m")
        XCTAssertEqual(Elapsed.text(-5), "0s")
    }

    func testATurnStartsAtTheWorkersStartElseTheOwnersPromptElseWhenSeen() throws {
        for item in try fixture()["turnStart"].array ?? [] {
            var state = ChatState()
            _ = state.apply([
                "type": "snapshot", "epoch": "e", "seq": 1, "device": "d", "features": [:], "groups": [],
                "topics": [[
                    "id": "t", "title": "t", "state": "running", "master": false, "manager": false, "read": "0",
                    "created_ms": 1, "muted": false, "kept": false, "ephemeral": false, "reload_pending": false,
                ]],
                "messages": item["messages"], "root_read": "0", "queues": [],
            ])
            let seen = Date(timeIntervalSince1970: (item["seen"].number ?? 0) / 1000)
            let started = item["started"].number.map { Int64($0) }
            let start = state.turnStart("t", seen: seen, started: started)
            XCTAssertEqual((start.timeIntervalSince1970 * 1000).rounded(), item["start"].number ?? -1, item["case"].string ?? "")
        }
    }

    func testTheWorkingLineShowsTheNewestCallInFlightWhileRunning() throws {
        let fixture = try fixture()
        for item in fixture["topicTool"].array ?? [] {
            let state = AgentState(rawValue: item["state"].string ?? "") ?? .unknown
            let topic = Topic(id: "t", title: "t", state: state, tools: tools(item["tools"]))
            let want = item["tool"] == .null ? nil : CurrentTool(call: call(item["tool"]["call"])!, others: Int(item["tool"]["others"].number ?? 0))
            XCTAssertEqual(topic.currentTool, want, item["case"].string ?? "")
        }
        for item in fixture["subagentTool"].array ?? [] {
            let subagent = Subagent(id: "s", description: "d", tools: tools(item["tools"]))
            XCTAssertEqual(subagent.currentTool, call(item["tool"]), item["case"].string ?? "")
        }
    }
}
