import VendettaKit
import XCTest

@testable import Vendetta

/// Expandable tool calls in Run's chat, on the mock (`MockToolDetails`): parts in the order the agent
/// made them, a keyed line asking the worker for its call when expanded, and what the answer shows.
extension AppModelTests {
    func toolDetailsModel() async -> AppModel {
        MockToolDetails.testing = true
        MockLiveDiffs.testing = true
        addTeardownBlock { @MainActor in
            MockToolDetails.testing = false
            MockLiveDiffs.testing = false
            MockToolDetails.requests = []
        }
        let model = model()
        model.start()
        _ = await wait { model.isOnline && model.synced }
        return model
    }

    private func steps(_ model: AppModel, tools: Bool = true, diffs: Bool = true) -> [Message] {
        model.rows(
            "t-running",
            RowsOptions(rows: 1000, showThinking: true, showToolCalls: tools, showLiveDiffs: diffs, foldResponses: false, running: true)
        ).shown.filter { $0.parts?.isEmpty == false }
    }

    private func outline(_ message: Message) -> [String] {
        (message.parts ?? []).map { "\($0.kind.rawValue):\($0.key ?? "")" }
    }

    func testPartsStandInTheOrderTheAgentMadeThem() async throws {
        let model = await toolDetailsModel()
        let all = steps(model)
        XCTAssertEqual(all.map(outline), [
            ["text:", "tool:kc1"],
            ["text:"],
            ["text:", "tool:kr1", "tool:kg1", "tool:ku1", "edit:ka1", "edit:kb2"],
        ])
    }

    func testWithToolCallsOffNoToolPartRemains() async throws {
        let model = await toolDetailsModel()
        let kinds = steps(model, tools: false).flatMap { $0.parts ?? [] }.map(\.kind)
        XCTAssertFalse(kinds.contains(.tool))
        XCTAssertTrue(kinds.contains(.edit))
    }

    func testExpandingAsksForTheCallAndShowsItsInputOutputAndStatus() async throws {
        let model = await toolDetailsModel()
        model.toggleToolDetail(topic: "t-running", key: "kc1")
        let id = ToolDetails.id("t-running", "kc1")
        XCTAssertEqual(model.toolDetails.entry(id), .loading)
        let loaded = await wait { if case .loaded? = model.toolDetails.entry(id) { return true } else { return false } }
        XCTAssertTrue(loaded)
        guard case .loaded(let detail)? = model.toolDetails.entry(id) else { return XCTFail("a detail") }
        XCTAssertEqual(detail.status, .ok)
        XCTAssertEqual(detail.input, "cargo test -p scheduler -- --test-threads 1")
        XCTAssertTrue(detail.output?.contains("12 passed") == true)
        XCTAssertEqual(detail.output_truncated, true)
        XCTAssertEqual(MockToolDetails.requests, ["kc1"])
        // Closing and opening a finished call asks nothing again.
        model.toggleToolDetail(topic: "t-running", key: "kc1")
        XCTAssertFalse(model.toolDetails.isOpen(id))
        model.toggleToolDetail(topic: "t-running", key: "kc1")
        XCTAssertEqual(model.toolDetails.entry(id), .loaded(detail))
        XCTAssertEqual(MockToolDetails.requests, ["kc1"])
    }

    func testARunningCallIsReadAgainWhenOpenedAgain() async throws {
        let model = await toolDetailsModel()
        let id = ToolDetails.id("t-running", "kr1")
        model.toggleToolDetail(topic: "t-running", key: "kr1")
        _ = await wait { model.toolDetails.entry(id) != .loading }
        guard case .loaded(let first)? = model.toolDetails.entry(id) else { return XCTFail("a detail") }
        XCTAssertEqual(first.status, .running)
        XCTAssertNil(first.output)
        model.toggleToolDetail(topic: "t-running", key: "kr1")
        model.toggleToolDetail(topic: "t-running", key: "kr1")
        _ = await wait { if case .loaded(let d)? = model.toolDetails.entry(id) { return d.status == .ok } else { return false } }
        guard case .loaded(let second)? = model.toolDetails.entry(id) else { return XCTFail("a detail") }
        XCTAssertEqual(second.status, .ok)
        XCTAssertNotNil(second.output)
    }

    func testAFailedCallAndTruncatedInputAreKept() async throws {
        let model = await toolDetailsModel()
        let id = ToolDetails.id("t-running", "kg1")
        model.toggleToolDetail(topic: "t-running", key: "kg1")
        _ = await wait { model.toolDetails.entry(id) != .loading }
        guard case .loaded(let detail)? = model.toolDetails.entry(id) else { return XCTFail("a detail") }
        XCTAssertEqual(detail.status, .failed)
        XCTAssertEqual(detail.input_truncated, true)
    }

    func testACallThatCanNoLongerBeReadIsUnavailable() async throws {
        let model = await toolDetailsModel()
        let id = ToolDetails.id("t-running", "ku1")
        model.toggleToolDetail(topic: "t-running", key: "ku1")
        _ = await wait { model.toolDetails.entry(id) != .loading }
        XCTAssertEqual(model.toolDetails.entry(id), .unavailable)
        XCTAssertTrue(model.toolDetails.isOpen(id))
    }

    func testAChatsDetailsAreForgottenWhenItCloses() async throws {
        let model = await toolDetailsModel()
        model.toggleToolDetail(topic: "t-running", key: "kc1")
        _ = await wait { model.toolDetails.entry(ToolDetails.id("t-running", "kc1")) != .loading }
        model.toolDetails.clear(topic: "t-running")
        XCTAssertNil(model.toolDetails.entry(ToolDetails.id("t-running", "kc1")))
        XCTAssertFalse(model.toolDetails.isOpen(ToolDetails.id("t-running", "kc1")))
    }
}
