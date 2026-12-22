import VendettaKit
import XCTest

@testable import Vendetta

/// A chat's newest words and their time; under a page, what it does before them.
final class RowLinesTests: XCTestCase {
    private func said(_ text: String, ts: Int64 = 1000) -> Message {
        Message(id: "1", topic: "t", from: .agent, ts: ts, text: text)
    }

    func testTheKitsPreviewIsTheLineAndRunsTogetherWithoutMarkdown() {
        let lines = RowLines(latest: said("x"), state: .idle, tool: nil, preview: "**Done.**\n```\nignored\n```\nTests pass.")
        XCTAssertEqual(lines.subtitle, "Done. · Tests pass.")
        XCTAssertEqual(lines.said, "**Done.**\n```\nignored\n```\nTests pass.", "a row's last words are the kit's own")
        XCTAssertEqual(lines.sinceMs, 1000)
    }

    func testARunningAgentShowsItsOpenToolBeforeItsLastWords() {
        let tool = CurrentTool(call: ToolCall(name: "Bash", detail: "cargo test"), others: 0)
        XCTAssertEqual(RowLines(latest: said("Looking."), state: .running, tool: tool, preview: "Looking.").subtitle, "Bash · cargo test")
        let done = CurrentTool(call: ToolCall(name: "Bash", detail: "cargo test", done: true), others: 0)
        XCTAssertEqual(RowLines(latest: said("Looking."), state: .running, tool: done, preview: "Looking.").subtitle, "Looking.")
    }

    func testAQuestionsLineIsTheKitsWords() {
        XCTAssertEqual(RowLines(latest: said("Storage\nWhich backend?"), state: .question, tool: nil, preview: "Which backend?").subtitle, "Which backend?")
    }

    func testAChatWithNoWordsSaysItsState() {
        XCTAssertEqual(RowLines(latest: nil, state: .running, tool: nil).subtitle, AgentState.running.label)
        XCTAssertEqual(RowLines(latest: said(""), state: .idle, tool: nil, preview: "").subtitle, AgentState.idle.label)
        XCTAssertNil(RowLines(latest: nil, state: .idle, tool: nil).sinceMs)
    }
}
