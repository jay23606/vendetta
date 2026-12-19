import VendettaKit
import XCTest

@testable import Vendetta

/// A running turn's live diffs in Run's chat, on the mock (`MockLiveDiffs`): cards where the tool
/// lines were with the setting on, the plain tool lines with it off, and the setting sent to the server.
extension AppModelTests {
    func liveDiffsModel() async -> AppModel {
        MockLiveDiffs.testing = true
        UserDefaults.standard.removeObject(forKey: ChatView.liveDiffsKey)
        addTeardownBlock { @MainActor in
            MockLiveDiffs.testing = false
            UserDefaults.standard.removeObject(forKey: ChatView.liveDiffsKey)
            MockLiveDiffs.hellos = []
            MockLiveDiffs.requests = []
        }
        let model = model()
        model.start()
        _ = await wait { model.isOnline && model.synced }
        return model
    }

    private func turn(_ model: AppModel, diffs: Bool) -> [Message] {
        model.rows(
            "t-running", RowsOptions(rows: 1000, showThinking: true, showToolCalls: true, showLiveDiffs: diffs, foldResponses: false, running: true)
        ).shown.filter { $0.edits?.isEmpty == false }
    }

    func testEditsShowAsCardsInTheWorkingTurn() async throws {
        let model = await liveDiffsModel()
        let cards = turn(model, diffs: true)
        let edits = try XCTUnwrap(cards.first).edits ?? []
        XCTAssertEqual(edits.map(\.key), ["ka1", "kb2"])
        XCTAssertEqual(edits.map(\.status), [.applied, .pending])
        XCTAssertEqual(edits[0].files?.first?.path, "src/scheduler/attempt.rs")
        XCTAssertEqual(edits[0].files?.first.map { ($0.added, $0.removed) }?.0, 3)
        XCTAssertEqual(cards.first?.editsLink, "vendetta://page/diff/work-9")
        // The tool lines the cards stand for are gone from the text; others stay.
        let text = try XCTUnwrap(cards.first).text
        XCTAssertFalse(text.contains("⏺ Edit"))
        XCTAssertFalse(text.contains("⏺ Write"))
        XCTAssertTrue(text.contains("⏺ Read(src/scheduler/retry.rs)"))
        XCTAssertFalse(text.contains(MockLiveDiffs.mark))
    }

    func testWithLiveDiffsOffNoCardsShowAndTheToolLinesDo() async throws {
        let model = await liveDiffsModel()
        XCTAssertTrue(turn(model, diffs: false).isEmpty)
        let shown = model.rows(
            "t-running", RowsOptions(rows: 1000, showThinking: true, showToolCalls: true, showLiveDiffs: false, foldResponses: false, running: true)
        ).shown.map(\.text).joined(separator: "\n")
        XCTAssertTrue(shown.contains("⏺ Edit(src/scheduler/attempt.rs)"))
        XCTAssertFalse(shown.contains(MockLiveDiffs.mark))
    }

    func testTheLinesOfAnEditDrawAsTheDiffPageDoes() {
        let drawn = LiveEditCard.lines(["@ fn retry", " keep", "-old", "+new", ""])
        guard case .hunk("fn retry") = drawn[0] else { return XCTFail("a hunk heading") }
        let ops = drawn.dropFirst().compactMap { line -> (HunkLine.Op, String)? in
            if case .line(let line) = line { return (line.op, line.text) }
            return nil
        }
        XCTAssertEqual(ops.map(\.0), [.context, .removed, .added, .context])
        XCTAssertEqual(ops.map(\.1), ["keep", "old", "new", ""])
    }

    func testTheSettingIsOnByDefaultPersistsAndIsSentToTheServer() async throws {
        let model = await liveDiffsModel()
        XCTAssertTrue(AppModel.liveDiffsOn)
        // A hello with the setting on says nothing; the server sends live diffs by default.
        XCTAssertEqual(MockLiveDiffs.hellos.last ?? nil, nil)
        model.setLiveDiffs(false)
        let sent = await wait { MockLiveDiffs.requests == [false] }
        XCTAssertTrue(sent)
        // The setting is the app's `@AppStorage`: the next hello says it.
        UserDefaults.standard.set(false, forKey: ChatView.liveDiffsKey)
        XCTAssertFalse(AppModel.liveDiffsOn)
        XCTAssertFalse(Prerender.options.showLiveDiffs)
        MockLiveDiffs.hellos = []
        let again = self.model()
        again.start()
        let hello = await wait { MockLiveDiffs.hellos.contains(false) }
        XCTAssertTrue(hello)
        model.setLiveDiffs(true)
        let on = await wait { MockLiveDiffs.requests.last == true }
        XCTAssertTrue(on)
    }
}
