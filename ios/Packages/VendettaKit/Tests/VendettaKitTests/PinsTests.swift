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
        _ = state.apply(["type": "pinned", "seq": 6, "agents": ["ended", "busy"], "projects": []])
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
        XCTAssertFalse(ChatAction.menu(for: chat, interrupt: false, unreachable: true).joined().contains(.pin))
        let master = Topic(id: "m", title: "Master", state: .idle, master: true)
        XCTAssertFalse(ChatAction.menu(for: master, interrupt: false).joined().contains(.pin))
    }

    static func name(_ band: KitBand) -> String {
        switch band {
        case .pinned: "pinned"
        case .declared: "declared"
        case .live: "live"
        case .exited: "exited"
        }
    }

    /// Replays fixtures/kit/list_order.json, as the kit's own test does: the
    /// groups, what never moves a row, and the siblings a reorder keeps to.
    func testTheListOrderAsTheKitHasIt() throws {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../../../fixtures/kit/list_order.json").standardized
        let fixture = try JSON.parse(String(contentsOf: url, encoding: .utf8))
        func strings(_ value: JSON) -> [String] { value.array?.compactMap(\.string) ?? [] }
        for item in fixture["cases"].array ?? [] {
            let name = item["name"].string ?? ""
            let groups = Dictionary(
                ((item["groups"].array ?? fixture["groups"].array) ?? []).map {
                    ($0[0].string!, ProjectGroup(id: $0[0].string!, name: $0[1].string!))
                }, uniquingKeysWith: { $1 })
            func build(_ list: [JSON]) -> Tree {
                let topics = Dictionary(
                    list.map { t in
                        (
                            t["id"].string!,
                            Topic(
                                id: t["id"].string!, title: t["id"].string!, state: AgentState(rawValue: t["state"].string!)!,
                                group: t["group"].string, master: false, managers: strings(t["managers"]), createdMs: Int64(t["created"].number!),
                                declared: t["declared"].bool == true
                                    ? WireDeclared(folder: "/f", id: t["id"].string!, paused: false, idle_stopped: false, failed: nil) : nil)
                        )
                    }, uniquingKeysWith: { $1 })
                let activity = Dictionary(list.map { ($0["id"].string!, Int64($0["activity"].number ?? $0["created"].number!)) }, uniquingKeysWith: { $1 })
                let unread = Set(list.filter { $0["unread"].bool == true }.map { $0["id"].string! })
                let tree = Tree(
                    topics: topics, groups: groups, activity: { activity[$0.id]! }, unread: { unread.contains($0.id) },
                    filter: "", exited: true, starting: Set(strings(item["starting"])), project: nil,
                    order: strings(item["order"]), pinned: strings(item["pinned"]))
                return Pins(projects: strings(item["projects"])).arrange(tree)
            }
            func shown(_ tree: Tree) -> JSON {
                .array(
                    tree.sections.map { section in
                        let rows = section.flat.map { row in
                            String(repeating: "  ", count: row.depth) + row.topic.id
                                + (row.band == .live ? "" : " [\(row.band.map(Self.name) ?? "none")]")
                        }
                        return ["title": .string(section.title), "rows": .array(rows.map(JSON.string))]
                    })
            }
            let list = item["topics"].array ?? []
            let built = build(list)
            XCTAssertEqual(shown(built), item["sections"], name)
            for change in item["same"].array ?? [] {
                let moved = list.map { t -> JSON in
                    guard case .object(var object) = t, case .object(let patch) = change[t["id"].string!] else { return t }
                    for (key, value) in patch { object[key] = value }
                    return .object(object)
                }
                XCTAssertEqual(shown(build(moved)), item["sections"], "\(name): \(change) moved a row")
            }
            for sibling in item["siblings"].array ?? [] {
                let section = try XCTUnwrap(built.sections.first { $0.title == sibling["section"].string })
                let (rows, topics, _) = section.kit
                let ids = treeSiblings(rows: rows, at: UInt32(sibling["at"].number!)).map { topics[Int($0)].id }
                XCTAssertEqual(ids, strings(sibling["rows"]), "\(name): siblings of \(sibling["at"])")
            }
        }
    }
}
