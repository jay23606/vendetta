import XCTest

@testable import VendettaKit

/// The owner's pins and the server's list (docs/app-protocol.md, Chat list):
/// the app shows the rows as the server orders them, its bands included, and
/// a manual reorder moves a row only among its band's siblings.
final class PinsTests: XCTestCase {
    private func made(_ id: String, _ state: String, created: Int) -> JSON {
        guard case .object(var object) = topic(id, id, state, group: "g1") else { return .null }
        object["created_ms"] = .number(Double(created))
        return .object(object)
    }

    /// A row as the list carries it.
    private func row(_ topic: String, _ band: String, depth: Int = 0) -> JSON {
        ["topic": .string(topic), "depth": .number(Double(depth)), "band": .string(band)]
    }

    /// vendetta's four agents in an order no sort by time would give: the
    /// oldest `lead` first, the exited `ended` between live ones' teams.
    private func state() -> ChatState {
        var state = ChatState()
        _ = state.apply([
            "type": "snapshot", "epoch": "e1", "seq": 5, "device": "d1",
            "features": ["personal_hub": false],
            "groups": [["id": "g1", "name": "vendetta"], ["id": "g2", "name": "shop"]],
            "topics": [
                made("ended", "exited", created: 40), made("fresh", "idle", created: 30),
                made("busy", "running", created: 20), made("lead", "idle", created: 10),
            ],
            "messages": [], "root_read": "0", "queues": [],
            "pinned": ["agents": ["busy"], "projects": ["shop"]],
            "list": ["sections": [
                ["id": "g2", "title": "shop", "rows": []],
                ["id": "g1", "title": "vendetta", "rows": [
                    row("busy", "pinned"), row("lead", "live"), row("fresh", "live", depth: 1), row("ended", "exited"),
                ]],
            ]],
        ])
        return state
    }

    private func ids(_ state: ChatState) -> [String] {
        state.tree().written
    }

    func testTheListShowsAsTheServerSendsIt() {
        var state = state()
        XCTAssertEqual(state.pins, Pins(agents: ["busy"], projects: ["shop"]))
        XCTAssertEqual(ids(state), ["# shop", "# vendetta", "busy", "lead", " fresh", "ended"])
        let rows = state.tree().sections[1].rows
        XCTAssertEqual(rows.map(\.band), [.pinned, .live, .exited])
        XCTAssertEqual(rows.map(\.pinned), [true, false, false])
        // A message or a state change moves nothing; the server's next list does.
        _ = state.apply(messageEvent(6, ["id": "900", "topic": "ended", "from": "agent", "ts": 99_000, "text": "news"]))
        _ = state.apply(["type": "topic", "seq": 7, "topic": made("fresh", "exited", created: 30)])
        XCTAssertEqual(ids(state), ["# shop", "# vendetta", "busy", "lead", " fresh", "ended"])
        _ = state.apply([
            "type": "list", "seq": 8,
            "sections": [["id": "g1", "title": "vendetta", "rows": [row("lead", "live"), row("busy", "live"), row("ended", "exited")]]],
        ])
        XCTAssertEqual(ids(state), ["# vendetta", "lead", "busy", "ended"])
        XCTAssertNotEqual(Listing(state), Listing(self.state()))
    }

    /// A manual reorder moves a row only among its band's siblings.
    func testReorderRunsKeepEachGroupApart() {
        let rows = state().tree().sections[1].rows
        XCTAssertEqual(TreeSection.reorderRuns(rows).map { $0.map(\.id) }, [["busy"], ["lead"], ["ended"]])
        let list = KitChatList.written([("g1", "vendetta", ["a", "b", "c"])], bands: ["c": .exited])
        var state = ChatState()
        state.topics = Dictionary(uniqueKeysWithValues: ["a", "b", "c"].map { ($0, Topic(id: $0, title: $0, state: .idle, group: "g1")) })
        state.list = list
        XCTAssertEqual(TreeSection.reorderRuns(state.tree().sections[0].rows).map { $0.map(\.id) }, [["a", "b"], ["c"]])
        // Rows an app makes, without a group, run together.
        let made = [TreeRow(topic: Topic(id: "a", title: "a", state: .idle)), TreeRow(topic: Topic(id: "b", title: "b", state: .idle))]
        XCTAssertEqual(TreeSection.reorderRuns(made).map { $0.map(\.id) }, [["a", "b"]])
    }

    /// A reorder as this device shows it until the reply: the siblings in
    /// their new order where they stood, each with its team, wherever listed.
    func testAReorderMovesTheSiblingsWithTheirTeams() {
        let list = KitChatList.written([
            ("g1", "vendetta", ["p", "a", " a1", "  a2", "b", "c", " b"]),
            ("g2", "shop", ["s"]),
        ])
        let moved = list.reordered(["b", "a"])
        func written(_ list: KitChatList) -> [String] {
            list.sections.flatMap { $0.rows.map { String(repeating: " ", count: Int($0.depth)) + $0.topic } }
        }
        XCTAssertEqual(written(moved), ["p", "b", "a", " a1", "  a2", "c", " b", "s"])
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
        XCTAssertFalse(ChatAction.menu(for: chat, interrupt: false, unreachable: true).joined().contains(.pin))
        let master = Topic(id: "m", title: "Master", state: .idle, master: true)
        XCTAssertFalse(ChatAction.menu(for: master, interrupt: false).joined().contains(.pin))
    }
}
