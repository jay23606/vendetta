import XCTest

@testable import VendettaKit

/// The owner's pins and the list's stable order (docs/protocol.md, List order):
/// pinned, then declared, then live, then exited; nothing an agent does while
/// it works moves its row.
final class PinsTests: XCTestCase {
    private func made(_ id: String, _ state: String, created: Int, declared: Bool = false) -> JSON {
        guard case .object(var object) = topic(id, id, state, group: "g1") else { return .null }
        object["created_ms"] = .number(Double(created))
        if declared { object["declared"] = ["folder": "/p", "id": .string(id), "paused": false, "idle_stopped": false] }
        return .object(object)
    }

    /// vendetta's four agents: a declared one, two live, one exited; the newest created is `fresh`.
    private func state(pinned: [String] = []) -> ChatState {
        var state = ChatState()
        _ = state.apply([
            "type": "snapshot", "epoch": "e1", "seq": 5, "device": "d1",
            "features": ["personal_hub": false],
            "groups": [["id": "g1", "name": "vendetta"], ["id": "g2", "name": "shop"]],
            "topics": [
                made("ended", "exited", created: 40), made("fresh", "idle", created: 30),
                made("busy", "running", created: 20), made("lead", "idle", created: 10, declared: true),
            ],
            "messages": [], "root_read": "0", "queues": [],
            "pinned": ["agents": .array(pinned.map(JSON.string)), "projects": ["shop"]],
        ])
        return state
    }

    private func ids(_ state: ChatState) -> [String] {
        state.tree().sections.first { $0.title == "vendetta" }?.rows.map(\.id) ?? []
    }

    func testDeclaredThenLiveThenExitedWithPinnedOnTop() {
        var state = state()
        XCTAssertEqual(state.pins, Pins(agents: [], projects: ["shop"]))
        XCTAssertEqual(ids(state), ["lead", "fresh", "busy", "ended"])
        _ = state.apply(["type": "pinned", "agents": ["ended", "busy"], "projects": []])
        XCTAssertEqual(state.pins.agents, ["ended", "busy"])
        // A pinned agent stays pinned when it exits; pinned ones newest first, unordered.
        let rows = state.tree().sections.first { $0.title == "vendetta" }!.rows
        XCTAssertEqual(rows.map(\.id), ["ended", "busy", "lead", "fresh"])
        XCTAssertEqual(rows.map(\.band), [.pinned, .pinned, .declared, .live])
        XCTAssertEqual(rows.map(\.pinned), [true, true, false, false])
    }

    /// A message, a state change within live, or unread never moves a row.
    func testNoRowMovesOnAMessageOrAStateChangeWithinLive() {
        var state = state()
        let before = ids(state)
        _ = state.apply(messageEvent(6, ["id": "900", "topic": "busy", "from": "agent", "ts": 99_000, "text": "news"]))
        XCTAssertEqual(ids(state), before)
        _ = state.apply(["type": "topic", "seq": 7, "topic": made("busy", "question", created: 20)])
        _ = state.apply(["type": "topic", "seq": 8, "topic": made("fresh", "running", created: 30)])
        XCTAssertEqual(ids(state), before)
        // Exiting crosses into exited: it moves below the live ones.
        _ = state.apply(["type": "topic", "seq": 9, "topic": made("fresh", "exited", created: 30)])
        XCTAssertEqual(ids(state), ["lead", "busy", "ended", "fresh"])
    }

    func testTheListingFollowsThePins() {
        let listing = Listing(state(pinned: ["busy"]))
        XCTAssertEqual(listing.pins, Pins(agents: ["busy"], projects: ["shop"]))
        XCTAssertEqual(listing.tree().sections.first { $0.title == "vendetta" }?.rows.map(\.id), ["busy", "lead", "fresh", "ended"])
        XCTAssertNotEqual(listing, Listing(state()))
    }

    /// A manual reorder moves a row only among its group's siblings.
    func testReorderRunsKeepEachGroupApart() {
        let rows = state(pinned: ["busy"]).tree().sections.first { $0.title == "vendetta" }!.rows
        XCTAssertEqual(TreeSection.reorderRuns(rows).map { $0.map(\.id) }, [["busy"], ["lead"], ["fresh"], ["ended"]])
        var two = state()
        _ = two.apply(["type": "topic", "seq": 6, "topic": made("ended", "idle", created: 40)])
        let live = two.tree().sections.first { $0.title == "vendetta" }!.rows
        XCTAssertEqual(TreeSection.reorderRuns(live).map { $0.map(\.id) }, [["lead"], ["ended", "fresh", "busy"]])
        // Rows an app makes, without a group, run together.
        let made = [TreeRow(topic: Topic(id: "a", title: "a", state: .idle)), TreeRow(topic: Topic(id: "b", title: "b", state: .idle))]
        XCTAssertEqual(TreeSection.reorderRuns(made).map { $0.map(\.id) }, [["a", "b"]])
    }

    /// Pins change as the server changes them: a new pin last, a project
    /// before another or, named again, moved; to the end when `before` names
    /// no other pinned project.
    func testPinsChangeAsTheServerDoes() {
        var pins = Pins()
        pins.set(agent: "a", pinned: true)
        pins.set(agent: "b", pinned: true)
        pins.set(agent: "a", pinned: true)
        XCTAssertEqual(pins.agents, ["b", "a"])
        pins.set(agent: "b", pinned: false)
        XCTAssertEqual(pins.agents, ["a"])
        pins.set(project: "x", pinned: true)
        pins.set(project: "y", pinned: true)
        pins.set(project: "z", pinned: true, before: "x")
        XCTAssertEqual(pins.projects, ["z", "x", "y"])
        pins.set(project: "y", pinned: true)
        XCTAssertEqual(pins.projects, ["z", "x", "y"], "named again without before, it stays")
        pins.set(project: "y", pinned: true, before: "z")
        XCTAssertEqual(pins.projects, ["y", "z", "x"])
        pins.set(project: "y", pinned: true, before: "y")
        XCTAssertEqual(pins.projects, ["z", "x", "y"])
        pins.set(project: "x", pinned: false)
        XCTAssertEqual(pins.projects, ["z", "y"])
    }

    func testPinIsOfferedBeforeMuteButNeverForTheMasterOrInSimple() {
        let chat = Topic(id: "t", title: "t", state: .idle, group: "g1")
        XCTAssertEqual(ChatAction.menu(for: chat, interrupt: false).last?.prefix(3), [.voiceNote, .pin, .mute])
        XCTAssertTrue(ChatAction.menu(for: chat, interrupt: false, pinned: true).joined().contains(.unpin))
        XCTAssertFalse(ChatAction.menu(for: chat, interrupt: false, simple: true).joined().contains(.pin))
        XCTAssertTrue(ChatAction.menu(for: chat, interrupt: false, unreachable: true).joined().contains(.pin))
        let master = Topic(id: "m", title: "Master", state: .idle, master: true)
        XCTAssertFalse(ChatAction.menu(for: master, interrupt: false).joined().contains(.pin))
    }
}
