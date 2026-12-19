import XCTest

@testable import VendettaKit

// What a menu holds is the kit's (fixtures/kit/chat_menu.json); these check the Swift side reads it.

/// A chat as the engine holds it, from its wire JSON: its menus read it as the
/// kit does (`KitTopic.menu`), never as Swift would.
func engineTopic(_ topic: JSON) -> Topic {
    var state = ChatState()
    _ = state.apply([
        "type": "snapshot", "epoch": "e", "seq": 1, "device": "d", "features": [:], "groups": [], "topics": [topic],
        "messages": [], "root_read": "0", "queues": [],
    ])
    return state.topics[topic["id"].string ?? ""]!
}

/// The same, from a few of its wire fields.
func engineTopic(_ id: String, _ title: String, _ state: String, _ fields: [String: JSON] = [:]) -> Topic {
    guard case .object(var object) = topic(id, title, state) else { fatalError() }
    for (key, value) in fields { object[key] = value }
    return engineTopic(.object(object))
}
final class ChatMenuTests: XCTestCase {
    func testTheKitsMenuReadsAsActionsWithTheirTitlesAndStates() {
        let running = engineTopic("t", "Fix", "running")
        XCTAssertEqual(
            ChatAction.menu(for: running, interrupt: true, open: true),
            [[.open, .voiceNote], [.interrupt],
             [.snooze, .settle, .pin, .mute, .keep, .ephemeral, .usage, .terminal, .rename, .picture, .managers, .restart, .stop, .delete]])
        let items = ChatAction.items(for: running, interrupt: true, pending: [.interrupt]).joined()
        XCTAssertEqual(items.first { $0.action == .interrupt }?.enabled, false)
        XCTAssertEqual(items.first { $0.action == .open }, nil)
        XCTAssertEqual(items.filter(\.destructive).map(\.action), [.stop, .delete])
        XCTAssertEqual(items.first { $0.action == .terminal }?.title, "View Terminal")
        XCTAssertEqual(
            ChatAction.menu(for: running, interrupt: true, unread: true, unreachable: true), [[.read, .snooze, .settle, .mute]])
    }

    func testTheKitsSwipesAndBarMenuRead() {
        let idle = engineTopic("t", "Fix", "idle")
        let sides = ChatAction.items(.swipes, for: idle, unread: true, pinned: true)
        XCTAssertEqual(sides.map { $0.map(\.action) }, [[.read], [.snooze, .settle, .delete, .stop, .unpin, .voiceNote]])
        XCTAssertEqual(sides[1].map(\.title), ["Snooze…", "Settle", "Delete", "Stop", "Unpin", "Voice Note"])
        let bar = ChatAction.items(.bar, for: nil, folds: true)
        XCTAssertEqual(bar.map { $0.map(\.action) }, [[.photos, .refresh, .search, .inBetween, .agents]])
        XCTAssertEqual(bar[0].first { $0.action == .inBetween }?.checked, false)
    }
}
