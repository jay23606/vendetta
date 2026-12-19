import VendettaKit
import XCTest

@testable import Vendetta

/// A row's second line and time: what the chat waits on or does, then its latest words.
final class RowLinesTests: XCTestCase {
    private func said(_ text: String, ts: Int64 = 1000) -> Message {
        Message(id: "1", topic: "t", from: .agent, ts: ts, text: text)
    }

    func testTheLatestWordsRunLinesTogetherWithoutMarkdown() {
        let lines = RowLines(latest: said("**Done.**\n```\nignored\n```\nTests pass."), state: .idle, tool: nil)
        XCTAssertEqual(lines.subtitle, "Done. · Tests pass.")
        XCTAssertEqual(lines.sinceMs, 1000)
    }

    func testARunningAgentShowsItsOpenToolBeforeItsLastWords() {
        let tool = CurrentTool(call: ToolCall(name: "Bash", detail: "cargo test"), others: 0)
        XCTAssertEqual(RowLines(latest: said("Looking."), state: .running, tool: tool).subtitle, "Bash · cargo test")
        let done = CurrentTool(call: ToolCall(name: "Bash", detail: "cargo test", done: true), others: 0)
        XCTAssertEqual(RowLines(latest: said("Looking."), state: .running, tool: done).subtitle, "Looking.")
    }

    func testAChatWithNoWordsSaysItsState() {
        XCTAssertEqual(RowLines(latest: nil, state: .running, tool: nil).subtitle, AgentState.running.label)
        XCTAssertEqual(RowLines(latest: said(""), state: .idle, tool: nil).subtitle, AgentState.idle.label)
        XCTAssertNil(RowLines(latest: nil, state: .idle, tool: nil).sinceMs)
    }

    func testTheTimeReadsAsMinutesHoursAndDays() {
        let now = Date(timeIntervalSince1970: 1_000_000)
        func ago(_ seconds: Double) -> String {
            RowLines.ago(Int64((now.timeIntervalSince1970 - seconds) * 1000), now: now)
        }
        XCTAssertEqual(ago(30), "now")
        XCTAssertEqual(ago(44 * 60), "44m")
        XCTAssertEqual(ago(2 * 3600), "2h")
        XCTAssertEqual(ago(3 * 86400), "3d")
    }
}
