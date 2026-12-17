import XCTest

@testable import VendettaKit

/// A project another person shares follows whether their Vendetta answers, as its group says,
/// whether or not any chat ran there yet.
final class SharedGroupTests: XCTestCase {
    private func group(_ text: String) throws -> ProjectGroup {
        ProjectGroup(wire: try JSONDecoder().decode(WireGroup.self, from: Data(text.utf8)))
    }

    /// Shared before any chat: + starts an agent at the sharer's while they answer, and the mark says so.
    func testAReceivedProjectStartsAgentsWhileItsSharerAnswers() throws {
        let linked = try group(#"{"id":"g1","name":"atlas","shared_by":"Georgi","shared_state":"linked"}"#)
        XCTAssertTrue(linked.startsAgents)
        XCTAssertEqual(linked.shared, WireSharedFrom(by: "Georgi", state: .linked))
        let away = try group(#"{"id":"g1","name":"atlas","shared_by":"Georgi","shared_state":"unreachable"}"#)
        XCTAssertFalse(away.startsAgents)
        XCTAssertEqual(away.shared?.state, .unreachable)
    }

    /// One's own project always starts agents and carries no mark; a shared one whose state is unknown takes none.
    func testOwnProjectsAlwaysStartAndAnUnknownShareNever() throws {
        let own = try group(#"{"id":"g2","name":"vendetta"}"#)
        XCTAssertTrue(own.startsAgents)
        XCTAssertNil(own.shared)
        let unknown = ProjectGroup(id: "g3", name: "trip", sharedBy: "Boris")
        XCTAssertFalse(unknown.startsAgents)
        XCTAssertEqual(unknown.shared?.state, .unreachable)
    }
}
