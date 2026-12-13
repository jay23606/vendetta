import XCTest

@testable import VendettaKit

final class TeamTagTests: XCTestCase {
    let groups = ["g1": ProjectGroup(id: "g1", name: "vendetta"), "g2": ProjectGroup(id: "g2", name: "shop")]
    let topics: [String: Topic] = [
        "m": Topic(id: "m", title: "Master", state: .idle, group: "g1", master: true),
        "lead": Topic(id: "lead", title: "Review team agents", state: .running, group: "g1", manager: true),
        "near": Topic(id: "near", title: "Near", state: .idle, group: "g1", managers: ["lead"]),
        "far": Topic(id: "far", title: "Far", state: .idle, group: "g2", managers: ["lead"]),
        "lost": Topic(id: "lost", title: "Lost", state: .idle, group: "g2", managers: ["gone"]),
        "solo": Topic(id: "solo", title: "Solo", state: .idle, group: "g2"),
    ]

    /// A manager carries no tag (its avatar's badge marks it), nor do the Master
    /// and an agent outside every team.
    func testManagersCarryNoTag() {
        XCTAssertNil(TeamTag.of(topics["lead"]!, in: topics))
        XCTAssertNil(TeamTag.of(topics["lead"]!, in: topics, under: "lead"))
        XCTAssertNil(TeamTag.of(topics["m"]!, in: topics))
        XCTAssertNil(TeamTag.of(topics["solo"]!, in: topics))
    }

    /// A member names its manager except beneath it, and never a manager the
    /// app does not know.
    func testMembersNameTheirManagerUnlessBeneathIt() {
        XCTAssertEqual(TeamTag.of(topics["near"]!, in: topics), .member(["Review team agents"]))
        XCTAssertNil(TeamTag.of(topics["near"]!, in: topics, under: "lead"))
        XCTAssertNil(TeamTag.of(topics["lost"]!, in: topics))
        XCTAssertEqual(TeamTag.of(id: "far", in: topics), .member(["Review team agents"]))
        XCTAssertNil(TeamTag.of(id: nil, in: topics))
        XCTAssertEqual(TeamTag.member(["Lead"]).text, "↳ Lead")
        XCTAssertEqual(TeamTag.member(["Lead"]).spoken, "Managed by Lead")
    }

    /// A manager in another's team carries its member tag away from its
    /// manager, and none beneath it.
    func testASubManagerCarriesItsMemberTag() {
        var topics = topics
        topics["near"]?.manager = true
        XCTAssertEqual(TeamTag.of(topics["near"]!, in: topics), .member(["Review team agents"]))
        XCTAssertNil(TeamTag.of(topics["near"]!, in: topics, under: "lead"))
    }

    /// The tag shows the manager's current name: a rename shows at once.
    func testTheTagFollowsTheManagersName() {
        var renamed = topics
        renamed["lead"]?.title = "Shop lead"
        XCTAssertEqual(TeamTag.of(renamed["far"]!, in: renamed), .member(["Shop lead"]))
    }

    /// Long names shorten to 24 characters, the last an ellipsis; VoiceOver
    /// reads them whole.
    func testLongManagerNamesShorten() {
        let long = "Review team agents and await requests"
        XCTAssertEqual(TeamTag.shortened(long), "Review team agents and…")
        XCTAssertLessThanOrEqual(TeamTag.shortened(long).count, TeamTag.limit)
        XCTAssertEqual(TeamTag.shortened("Exactly twenty-four char"), "Exactly twenty-four char")
        XCTAssertEqual(TeamTag.member([long]).spoken, "Managed by \(long)")
        XCTAssertTrue(TeamTag.member([long]).text.hasSuffix("…"))
    }

    /// The chat list draws members beneath their manager untagged, and a
    /// manager untagged; one shown at the top of a project because its manager
    /// is in another carries the manager's name.
    func testTheListTagsOnlyMembersAwayFromTheirManager() {
        func tags(_ tree: Tree) -> [String: TeamTag] {
            var tags: [String: TeamTag] = [:]
            for row in tree.sections.flatMap(\.rows) {
                tags[row.topic.id] = TeamTag.of(row.topic, in: topics)
                for line in row.lines(folded: FoldedTeams(), searching: false).dropFirst() {
                    tags[line.topic.id] = TeamTag.of(line.topic, in: topics, under: line.parent)
                }
            }
            return tags
        }
        // As the server lists them: `far` beneath its manager in vendetta, and atop shop.
        let list = KitChatList.written(
            master: "m", [("g2", "shop", ["far", "lost", "solo"]), ("g1", "vendetta", ["lead", " near", " far"])],
            away: ["far": "lead"], elsewhere: ["far"])
        func tree(_ project: String?) -> Tree {
            Tree(list: list, topics: topics, groups: groups, filter: "", exited: true, starting: [], project: project)
        }
        XCTAssertEqual(tags(tree(nil)), [:])
        // The shop alone: its member's manager runs in vendetta, so it heads its row.
        let shop = tree("shop")
        XCTAssertEqual(shop.sections.flatMap(\.rows).map(\.topic.id), ["far", "lost", "solo"])
        XCTAssertEqual(shop.sections[0].rows[0].managedBy, "lead")
        XCTAssertEqual(tags(shop), ["far": .member(["Review team agents"])])
    }

    /// A member of two managers shows beneath each, marked there with the
    /// other; away from both, it names both, oldest first.
    func testAMemberOfTwoManagersNamesTheOtherBeneathEach() {
        var topics = topics
        topics["docs"] = Topic(id: "docs", title: "Docs lead", state: .idle, group: "g1", manager: true)
        topics["near"]?.managers = ["lead", "docs"]
        XCTAssertEqual(TeamTag.of(topics["near"]!, in: topics, under: "lead"), .member(["Docs lead"], also: true))
        XCTAssertEqual(TeamTag.of(topics["near"]!, in: topics, under: "docs"), .member(["Review team agents"], also: true))
        XCTAssertEqual(TeamTag.of(topics["near"]!, in: topics), .member(["Review team agents", "Docs lead"]))
        XCTAssertEqual(TeamTag.member(["Lead", "Docs lead"], also: true).text, "↳ also Lead, Docs lead")
        XCTAssertEqual(TeamTag.member(["A", "B", "C"]).text, "↳ A, B +1")
        XCTAssertEqual(TeamTag.member(["A", "B", "C"]).spoken, "Managed by A, B and C")
        XCTAssertEqual(TeamTag.member(["A"], also: true).spoken, "Also managed by A")
        let list = KitChatList.written([("g1", "vendetta", ["lead", " near", " far", "docs", " near"])], elsewhere: ["far"])
        let tree = Tree(list: list, topics: topics, groups: groups, filter: "", exited: true, starting: [], project: "vendetta")
        let lines = tree.sections.flatMap(\.rows).flatMap { $0.lines(folded: FoldedTeams(), searching: false) }
        let near = lines.filter { $0.topic.id == "near" }
        XCTAssertEqual(Set(near.map(\.parent)), ["lead", "docs"])
        XCTAssertEqual(Set(lines.map(\.id)).count, lines.count, "each line has its own id")
    }

    /// A chat cannot manage one above it through any of its managers.
    func testACycleIsFoundThroughAnyManager() {
        var state = ChatState()
        state.topics = topics
        state.topics["docs"] = Topic(id: "docs", title: "Docs lead", state: .idle, manager: true, managers: ["near"])
        state.topics["near"]?.managers = ["solo", "lead"]
        XCTAssertTrue(state.under("docs", "lead"))
        XCTAssertFalse(state.under("lead", "docs"))
    }
}
