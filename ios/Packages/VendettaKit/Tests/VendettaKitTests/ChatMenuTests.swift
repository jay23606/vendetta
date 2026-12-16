import XCTest

@testable import VendettaKit

// What a menu holds is the kit's (fixtures/kit/chat_menu.json); these check the Swift side reads it.
final class ChatMenuTests: XCTestCase {
    func testTheKitsMenuReadsAsActionsWithTheirTitlesAndStates() {
        let running = Topic(id: "t", title: "Fix", state: .running)
        XCTAssertEqual(
            ChatAction.menu(for: running, interrupt: true, open: true),
            [[.open, .voiceNote], [.interrupt],
             [.pin, .mute, .keep, .ephemeral, .usage, .terminal, .rename, .picture, .managers, .restart, .stop, .delete]])
        let items = ChatAction.items(for: running, interrupt: true, pending: [.interrupt]).joined()
        XCTAssertEqual(items.first { $0.action == .interrupt }?.enabled, false)
        XCTAssertEqual(items.first { $0.action == .open }, nil)
        XCTAssertEqual(items.filter(\.destructive).map(\.action), [.stop, .delete])
        XCTAssertEqual(items.first { $0.action == .terminal }?.title, "View Terminal")
        XCTAssertEqual(
            ChatAction.menu(for: running, interrupt: true, unread: true, unreachable: true), [[.read, .mute]])
    }

    func testTheKitsSwipesAndBarMenuRead() {
        let idle = Topic(id: "t", title: "Fix", state: .idle)
        let sides = ChatAction.items(.swipes, for: idle, unread: true, pinned: true)
        XCTAssertEqual(sides.map { $0.map(\.action) }, [[.read], [.delete, .stop, .unpin, .voiceNote]])
        XCTAssertEqual(sides[1].map(\.title), ["Delete", "Stop", "Unpin", "Voice Note"])
        let bar = ChatAction.items(.bar, for: nil, folds: true)
        XCTAssertEqual(bar.map { $0.map(\.action) }, [[.quickActions, .photos, .refresh, .search, .inBetween, .agents]])
        XCTAssertEqual(bar[0].first { $0.action == .inBetween }?.checked, false)
    }
}
