import XCTest

@testable import VendettaKit

/// A sandbox project with no agents is on home the moment it is listed.
final class HomeProjectsTests: XCTestCase {
    let chats = Kit.constants.chats

    func sandboxProject(_ name: String, _ state: WireSandboxProjectState = .running) -> WireSandboxProject {
        WireSandboxProject(
            name: name, state: state, repo: "/home/nora/projects/\(name)", origin: .new, image_current: true, memory: "4g",
            agents: 0, unfetched: nil, shares: nil, error: nil, host: nil)
    }

    func job(_ id: String, _ state: WireJobState, _ target: String = "soup", kind: WireJobKind = .projectCreate, person: String? = nil) -> WireJob {
        WireJob(id: id, kind: kind, person: person, target: target, step: nil, steps: ["config", "ready"], labels: nil, step_label: nil, state: state, error: nil, started_ms: 1, ended_ms: nil,
            title: nil, connect: nil)
    }

    /// Home lists the server's sections, empty ones too, and adds none: each
    /// sandbox project's sandbox shows by its section's title.
    func testHomeListsTheServersSectionsEachWithItsSandbox() {
        var state = ChatState()
        state.groups = ["g-shop": ProjectGroup(id: "g-shop", name: "shop")]
        state.topics = ["s1": Topic(id: "s1", title: "Cart", state: .idle, group: "g-shop", createdMs: 1)]
        state.list = .written([
            ("chats", chats, []), ("g-shop", "shop", ["s1"]), ("project:garden", "garden", []), ("project:soup", "soup", []),
            ("project:stew", "stew", []),
        ])
        let jobs = Jobs([job("j1", .running, "soup"), job("j2", .failed, "stew")])
        let home = Listing(state).home(
            sandboxes: [sandboxProject("shop"), sandboxProject("garden", .stopped), sandboxProject("soup", .absent), sandboxProject("stew", .absent),
                        sandboxProject("unlisted")],
            jobs: jobs)
        XCTAssertEqual(home.sections.map(\.title), [chats, "shop", "garden", "soup", "stew"], "a sandbox the list leaves out stays out")
        XCTAssertEqual(home.sections.map(\.status), [nil, .running, .stopped, .building, .failed])
        XCTAssertEqual(ProjectSummary.list(tree: home, history: []).map(\.name), [chats, "shop", "garden", "soup", "stew"])
    }

    /// Once the create job says done, home says running even while the list,
    /// read before the sandbox linked, still says absent.
    func testAProjectWhoseCreateIsDoneReadsRunningNotBuilding() {
        let absent = sandboxProject("soup", .absent)
        XCTAssertEqual(ProjectStatus(project: absent, jobs: Jobs([job("j1", .done, "soup")])), .running)
        XCTAssertEqual(ProjectStatus(project: absent, jobs: Jobs([job("j1", .running, "soup")])), .building)
        XCTAssertEqual(ProjectStatus(project: absent, jobs: Jobs([job("j1", .failed, "soup")])), .failed)
        // No create running, as after a restart cut one off: never finished, not building for good.
        XCTAssertEqual(ProjectStatus(project: absent, jobs: Jobs()), .failed)
        // Right after the worker starts, one not read yet reads starting, never unfinished.
        XCTAssertEqual(ProjectStatus(project: sandboxProject("soup", .starting), jobs: Jobs()), .starting)
        // Listed states win once the list has them.
        XCTAssertEqual(ProjectStatus(project: sandboxProject("soup", .stopped), jobs: Jobs([job("j1", .done, "soup")])), .stopped)
    }

    /// A sandbox project with agents keeps its sandbox's label, its group's live state first.
    func testAProjectWithAgentsKeepsItsSandboxLabel() {
        let groups = ["g-shop": ProjectGroup(id: "g-shop", name: "shop", sandbox: WireAgentSandbox(name: "shop", state: .stopped))]
        let home = Tree(master: nil, sections: [TreeSection(id: "g-shop", title: "shop", rows: []), TreeSection(id: "g-dot", title: "dot", rows: [])])
            .withStatuses([sandboxProject("shop")], jobs: Jobs(), groups: groups)
        XCTAssertEqual(home.sections.map(\.status), [.stopped, nil])
    }

    /// Home with only an empty Chats still says nothing is there yet.
    func testOnlyAnEmptyChatsListsNothing() {
        XCTAssertTrue(Tree(master: nil, sections: [TreeSection(id: "chats", title: chats, rows: [])]).listsNothing)
        let busy = Tree(master: nil, sections: [TreeSection(id: "chats", title: chats, topics: [Topic(id: "t", title: "T", state: .idle)])])
        XCTAssertFalse(busy.listsNothing)
    }

    /// Hiding exited agents keeps every section where the server put it, a
    /// project whose chats all exited as its header alone; a search keeps the
    /// order, finding a chat by title or its project's name, and an empty
    /// project by its name.
    func testHidingAndSearchKeepEverySectionInPlace() {
        var state = ChatState()
        state.groups = [
            "g-v": ProjectGroup(id: "g-v", name: "vendetta"), "g-shop": ProjectGroup(id: "g-shop", name: "shop"),
            "g-pin": ProjectGroup(id: "g-pin", name: "pinned"),
        ]
        state.topics = [
            "v1": Topic(id: "v1", title: "Old work", state: .exited, group: "g-v", createdMs: 90),
            "v2": Topic(id: "v2", title: "Older", state: .exited, group: "g-v", createdMs: 80),
            "s1": Topic(id: "s1", title: "Cart", state: .idle, group: "g-shop", createdMs: 50),
            "p1": Topic(id: "p1", title: "Pinned one", state: .running, group: "g-pin", createdMs: 10),
        ]
        state.list = .written([
            ("chats", chats, []), ("g-pin", "pinned", ["p1"]), ("g-v", "vendetta", ["v2", "v1"]), ("g-shop", "shop", ["s1"]),
            ("project:notes", "notes", []),
        ], bands: ["v1": .exited, "v2": .exited])
        let listing = Listing(state)
        let order = [chats, "pinned", "vendetta", "shop", "notes"]
        XCTAssertEqual(listing.tree(exited: false).sections.map(\.title), order)
        XCTAssertEqual(listing.tree(exited: false).sections.first { $0.title == "vendetta" }?.rows, [])
        XCTAssertEqual(listing.tree(exited: true).sections.first { $0.title == "vendetta" }?.topics.map(\.id), ["v2", "v1"])
        XCTAssertEqual(listing.tree(filter: "o", exited: true).sections.map(\.title), ["pinned", "vendetta", "shop", "notes"])
        XCTAssertEqual(listing.tree(filter: "ve", exited: false).sections.map(\.title), ["vendetta"])
    }

    func testProjectsAreRereadAsAProjectJobStartsAndEnds() {
        XCTAssertEqual(Jobs([job("j1", .running)]).changedProjects(since: Jobs()), [nil])
        XCTAssertEqual(Jobs([job("j1", .done)]).changedProjects(since: Jobs([job("j1", .running)])), [nil])
        XCTAssertEqual(Jobs([job("j1", .done)]).changedProjects(since: Jobs([job("j1", .done)])), [])
        XCTAssertEqual(Jobs([job("j2", .done, person: "ana")]).changedProjects(since: Jobs()), ["ana"])
        XCTAssertEqual(Jobs([job("j3", .done, "ana", kind: .peopleAdd)]).changedProjects(since: Jobs()), [])
    }
}
