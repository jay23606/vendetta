import Foundation
import XCTest
@testable import VendettaKit

/// Replays fixtures/kit/tool_parts.json: each shown response's text, tool lines and edit cards in
/// the order the agent made them, with the settings that drop tool lines or turn edits into them.
final class ToolPartsFixturesTests: XCTestCase {
    func fixture() throws -> JSON {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../../../fixtures/kit/tool_parts.json").standardized
        return try JSON.parse(String(contentsOf: url, encoding: .utf8))
    }

    func testPartsStandInTheOrderTheAgentMadeThem() throws {
        for c in try fixture()["cases"].array ?? [] {
            let state = RowsFixturesTests.state(c["messages"])
            let options = RowsOptions(
                rows: 60, showThinking: true, showToolCalls: c["showToolCalls"].bool!, showLiveDiffs: c["showLiveDiffs"].bool!,
                foldResponses: false, running: true)
            let shown: [JSON] = state.rows(nil, options).shown.filter { $0.step == true }.map { m in
                .array((m.parts ?? []).map { part in
                    var fields: [String: JSON] = ["kind": .string(part.kind.rawValue), "text": .string(part.text)]
                    if let key = part.key { fields["key"] = .string(key) }
                    if let edit = part.edit { fields["edit"] = .string(edit.key) }
                    return .object(fields)
                })
            }
            let expected: [JSON] = (c["expected"]["parts"].array ?? []).map { response in
                .array((response.array ?? []).map { part in
                    var fields: [String: JSON] = ["kind": part["kind"], "text": part["text"]]
                    if part["key"] != .null { fields["key"] = part["key"] }
                    if part["edit"] != .null { fields["edit"] = part["edit"]["key"] }
                    return .object(fields)
                })
            }
            // A response with no parts (plain text) shows none.
            XCTAssertEqual(shown.filter { $0 != .array([]) }, expected.filter { $0 != .array([]) }, "\(c["name"])")
        }
    }
}
