import Foundation
import XCTest
@testable import VendettaKit

/// Replays fixtures/kit/live_edits.json: a running turn's live edits, the diff
/// cards a chat draws in place of their tool lines, and a delta's change.
final class LiveEditsFixturesTests: XCTestCase {
    func fixture() throws -> JSON {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../../../fixtures/kit/live_edits.json").standardized
        return try JSON.parse(String(contentsOf: url, encoding: .utf8))
    }

    func testCardsStandWhereTheirToolLinesWere() throws {
        for c in try fixture()["cases"].array ?? [] {
            let state = RowsFixturesTests.state(c["messages"])
            let options = RowsOptions(
                rows: 60, showThinking: true, showToolCalls: c["showToolCalls"].bool!, showLiveDiffs: c["showLiveDiffs"].bool!,
                foldResponses: false, running: true)
            let shown: [JSON] = state.rows(nil, options).shown.filter { $0.step == true }.map { m in
                let edits = m.edits ?? []
                return [
                    "id": .string(m.id), "text": .string(m.text),
                    "edits": .array(edits.map { .string($0.key) }),
                    "paths": .array(edits.flatMap { ($0.files ?? []).map { .string($0.path) } }),
                ]
            }
            XCTAssertEqual(JSON.array(shown), c["expected"]["shown"], "\(c["name"])")
        }
    }

    func testADeltaAddsResponsesAndSettlesStatuses() throws {
        let delta = try fixture()["delta"]
        var state = RowsFixturesTests.state(.array([delta["before"]]))
        _ = state.apply(delta["frame"])
        let held = state.find(nil, id: delta["before"]["id"].string!)!
        let edits: [JSON] = (held.edits ?? []).map {
            .array([.string($0.key), .string($0.status.rawValue), .number(Double($0.files?.count ?? 0))])
        }
        XCTAssertEqual(JSON.array(edits), delta["expected"]["edits"])
        XCTAssertEqual(held.responses ?? [], delta["expected"]["responses"].array?.compactMap(\.string))
    }
}
