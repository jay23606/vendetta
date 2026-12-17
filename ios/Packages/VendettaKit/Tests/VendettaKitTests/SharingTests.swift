import Foundation
import XCTest

@testable import VendettaKit

/// People, sandbox projects, and shares (docs/app-protocol.md, "People" to "Shared projects").
final class SharingTests: XCTestCase {
    let groceries: JSON = ["name": "groceries", "state": "running"]

    func topic(_ fields: [String: JSON] = [:]) -> JSON {
        var topic: [String: JSON] = [
            "id": "t1", "title": "Grocery list", "state": "idle", "group": "g", "master": false, "manager": false,
            "read": "0", "created_ms": 0, "muted": false, "kept": false, "ephemeral": false, "reload_pending": false,
        ]
        for (key, value) in fields { topic[key] = value }
        return .object(topic)
    }

    func chat(_ fields: [String: JSON] = [:]) -> Topic { engineTopic(topic(fields)) }

    func shared(_ state: String = "linked") -> JSON { ["by": "Georgi", "state": .string(state)] }

    // MARK: Chats and groups

    func testAReceivedChatCarriesItsSharerAndIsSaved() throws {
        var state = ChatState()
        _ = state.apply(["type": "topic", "seq": 1, "topic": topic(["sandbox": groceries, "shared": shared()])])
        let chat = try XCTUnwrap(state.topics["t1"])
        XCTAssertEqual(chat.shared, WireSharedFrom(by: "Georgi", state: .linked))
        XCTAssertEqual(chat.shared?.label, "Shared by Georgi")
        let saved = try JSONDecoder().decode(ChatState.self, from: JSONEncoder().encode(state))
        XCTAssertEqual(saved.topics["t1"]?.shared, chat.shared)
        // A chat saved before sharing is this person's own.
        let old = try JSONDecoder().decode(
            Topic.self, from: Data(#"{"id":"t","title":"a","state":"idle","master":false,"read":0,"createdMs":0}"#.utf8))
        XCTAssertNil(old.shared)
        XCTAssertEqual(old.shares, [])
    }

    /// A listing is made for every topic event: its shared chats' words are asked of
    /// the kit once for each sharer and state and each list of names, not with each
    /// event. The rest of a listing asks what it asks of the same chats unshared.
    func testListingsOverTopicEventsAskTheKitNothingWhileSharingStays() throws {
        var withSharing = ChatState()
        var plain = ChatState()
        var seq = 0
        let shares: JSON = [["id": "s1", "name": "Ana"], ["id": "s2", "name": "Ben"]]
        let sharing: [String: [String: JSON]] = [
            "t1": ["shared": shared()], "t2": ["shares": shares], "t3": ["shared": shared("unreachable")],
        ]
        func event(_ id: String, _ fields: [String: JSON] = [:]) {
            seq += 1
            for own in [true, false] {
                var fields = fields.merging(["sandbox": groceries]) { a, _ in a }
                if own { fields.merge(sharing[id] ?? [:]) { _, b in b } }
                var topic = topic(fields).object ?? [:]
                topic["id"] = .string(id)
                let frame: JSON = ["type": "topic", "seq": .number(Double(seq)), "topic": .object(topic)]
                if own { _ = withSharing.apply(frame) } else { _ = plain.apply(frame) }
            }
        }
        for id in ["t1", "t2", "t3"] { event(id) }
        let warm = Listing(withSharing)
        _ = Listing(plain)
        XCTAssertEqual(warm.sharing["t2"]?.with, "Shared with Ana and Ben")
        XCTAssertNotNil(warm.sharing["t3"]?.note)
        XCTAssertNil(warm.sharing["t1"]?.note)

        func asked(_ state: ChatState) -> (Int, Listing) {
            KitCalls.counting = true
            defer { KitCalls.counting = false }
            let before = KitCalls.count
            let listing = Listing(state)
            return (KitCalls.count - before, listing)
        }
        var extra = 0
        for i in 0..<30 {
            // Titles and states change; the sharing doesn't.
            let working: JSON = i % 2 == 0 ? "running" : "idle"
            event("t1", ["title": .string("List \(i)"), "state": working])
            event("t2", ["state": working])
            let (sharedCalls, listing) = asked(withSharing)
            let (plainCalls, _) = asked(plain)
            extra += sharedCalls - plainCalls
            XCTAssertEqual(listing.sharing, warm.sharing)
        }
        XCTAssertEqual(extra, 0, "a listing asked the kit for sharing that didn't change")
        // New names are asked once.
        seq += 1
        var changed = topic(["sandbox": groceries, "shares": [["id": "s3", "name": "Cleo"]]]).object ?? [:]
        changed["id"] = "t2"
        _ = withSharing.apply(["type": "topic", "seq": .number(Double(seq)), "topic": .object(changed)])
        _ = plain.apply(["type": "topic", "seq": .number(Double(seq)), "topic": .object(changed.merging(["shares": []]) { _, b in b })])
        let (sharedCalls, listing) = asked(withSharing)
        let (plainCalls, _) = asked(plain)
        XCTAssertEqual(listing.sharing["t2"]?.with, "Shared with Cleo")
        XCTAssertGreaterThan(sharedCalls, plainCalls)
    }

    func testAGivenChatListsWhoSeesIt() {
        let one = chat(["sandbox": groceries, "shares": [["id": "s1", "name": "Ana"]]])
        XCTAssertEqual(sharedWith(one.shares), "Shared with Ana")
        let shares = ["Ana", "Ben", "Ana", "Cleo", "Dan", "Eve"].enumerated().map { WireShareTo(id: "s\($0.offset)", name: $0.element) }
        XCTAssertNil(sharedWith([]))
        XCTAssertEqual(sharedWith(Array(shares.prefix(2))), "Shared with Ana and Ben")
        XCTAssertEqual(sharedWith(Array(shares.prefix(4))), "Shared with Ana, Ben, and Cleo")
        XCTAssertEqual(sharedWith(shares), "Shared with Ana, Ben, and 3 others")
    }

    func testAGroupCarriesItsSharerAndSandbox() throws {
        var state = ChatState()
        _ = state.apply([
            "type": "snapshot", "epoch": "e", "seq": 1,
            "groups": [["id": "g1", "name": "garden", "shared_by": "Ana", "sandbox": groceries], ["id": "g2", "name": "home"]],
            "topics": [], "messages": [],
        ])
        XCTAssertEqual(state.groups["g1"]?.sharedBy, "Ana")
        XCTAssertEqual(state.groups["g1"]?.sandbox?.name, "groceries")
        XCTAssertNil(state.groups["g2"]?.sharedBy)
        _ = state.apply(["type": "group", "seq": 2, "group": ["id": "g2", "name": "home", "sandbox": groceries]])
        XCTAssertEqual(state.groups["g2"]?.sandbox?.state, .running)
        let saved = try JSONDecoder().decode(ChatState.self, from: JSONEncoder().encode(state))
        XCTAssertEqual(saved.groups, state.groups)
    }

    func testASharedChatDrivesInFullButLeavesTheSharersActions() {
        let own = chat(["sandbox": groceries]).access
        XCTAssertTrue(own.own && own.drives && own.manages)
        XCTAssertNil(own.composerNote)

        let shared = chat(["sandbox": groceries, "shared": shared()]).access
        XCTAssertTrue(shared.drives)
        XCTAssertFalse(shared.manages)
        XCTAssertNil(shared.composerNote)

        // An unreachable sharer takes no input.
        let down = chat(["sandbox": groceries, "shared": self.shared("unreachable")]).access
        XCTAssertFalse(down.drives)
        XCTAssertEqual(down.composerNote, "Georgi's Vendetta is not reachable. What shows is the last it sent.")
        XCTAssertEqual(
            WireSharedFrom(by: "Georgi", state: .unreachable).accessibilityLabel,
            "Shared by Georgi, Georgi's Vendetta is not reachable")
    }

    func testASharedChatsMenuLeavesOutTheSharersActions() {
        let running = chat(["sandbox": groceries, "state": "running", "shared": shared()])
        XCTAssertEqual(
            ChatAction.menu(for: running, interrupt: true),
            [[.interrupt], [.voiceNote, .mute, .usage, .terminal]])
        XCTAssertEqual(
            ChatAction.menu(for: running, interrupt: false, open: true),
            [[.open, .voiceNote], [.mute, .usage, .terminal]])
        let down = chat(["sandbox": groceries, "state": "running", "shared": shared("unreachable")])
        XCTAssertEqual(ChatAction.menu(for: down, interrupt: true), [[.mute, .usage, .terminal]])
    }

    func testARemovedSharedChatSaysSoAndAnOwnOneDoesNot() {
        var state = ChatState()
        _ = state.apply(["type": "group", "seq": 1, "group": ["id": "g", "name": "groceries", "shared_by": "Georgi"]])
        _ = state.apply(["type": "topic", "seq": 2, "topic": topic(["shared": shared()])])
        _ = state.apply(["type": "topic", "seq": 3, "topic": topic(["id": "t2", "title": "Mine"])])
        XCTAssertEqual(
            state.apply(["type": "topic_deleted", "seq": 4, "topic": "t1"]), [.unshared(topic: "t1", project: "groceries", by: "Georgi")])
        XCTAssertNil(state.topics["t1"])
        XCTAssertEqual(state.apply(["type": "topic_deleted", "seq": 5, "topic": "t2"]), [])
    }
}
