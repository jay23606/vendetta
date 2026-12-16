import VendettaKit
import SwiftUI
import UIKit
import XCTest

@testable import Vendetta

/// The chat's list as UIKit lays it out (`ChatScroll`, `ChatLayout`), in a window of
/// its own: entries whose heights the test sets, measured as the list measures them.
@MainActor
final class ChatScrollTests: XCTestCase {
    @MainActor final class Chat {
        let scroll: ChatScroll
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        let view: ChatCollectionView
        /// Each entry's height as it draws, by ID, in order.
        private(set) var heights: [(id: String, height: CGFloat)] = []
        /// Entries that draw text instead, wrapped at the list's width.
        var texts: [String: String] = [:]
        /// Each entry's revision, 0 unless set.
        var revisions: [String: UInt64] = [:]
        var environment = EnvironmentValues()
        var insets = EdgeInsets(top: 100, leading: 0, bottom: 90, trailing: 0)
        /// Each time the chat came to rest at its end.
        var restedAtEnd = 0

        /// A chat of its own heights, unless given a cache another chat shares.
        init(rows: Int, cache: RowHeightCache = RowHeightCache(), height: (Int) -> CGFloat = { 80 + CGFloat($0 % 5) * 40 }) {
            scroll = ChatScroll(cache: cache)
            view = scroll.make()
            let host = UIViewController()
            window.rootViewController = host
            window.isHidden = false
            view.frame = window.bounds
            host.view.addSubview(view)
            scroll.restedAtEnd = { [weak self] in self?.restedAtEnd += 1 }
            heights = (0..<rows).map { ("m\($0)", height($0)) }
            scroll.holdsRows = rows > 0
            scroll.follow()
            update()
        }

        /// The list takes the entries as they now draw, and lays them out.
        func update() {
            let items = heights.map { entry in
                ChatItem(
                    id: entry.id, revision: revisions[entry.id] ?? 0, look: .line(texts[entry.id].map { "t \($0)" } ?? "h \(entry.height)"))
            }
            scroll.update(items: items, insets: insets, environment: environment) { item in
                guard case .line(let line) = item.look else { return AnyView(EmptyView()) }
                if line.hasPrefix("t ") { return AnyView(Text(line.dropFirst(2)).padding(12).frame(maxWidth: .infinity, alignment: .leading)) }
                guard let height = Double(line.dropFirst(2)) else { return AnyView(EmptyView()) }
                return AnyView(Color.red.frame(height: height))
            }
            settle()
        }

        /// Measures every entry not laid out ahead, turn by turn, as the frames would.
        func measureAhead() {
            var turns = 0
            while scroll.premeasure() { turns += 1 }
            XCTAssertLessThan(turns, 10_000)
            settle()
        }

        /// Layout passes, and what self-sizing they bring, until nothing moves.
        func settle() {
            for _ in 0..<4 {
                view.layoutIfNeeded()
                RunLoop.main.run(until: Date().addingTimeInterval(0.01))
            }
        }

        func append(_ count: Int, height: CGFloat = 100) {
            let start = heights.count
            heights += (0..<count).map { ("n\(start + $0)", height) }
            update()
        }

        func prepend(_ count: Int, height: CGFloat = 140) {
            heights = (0..<count).map { ("o\($0)-\(heights.count)", height) } + heights
            update()
        }

        func resize(_ id: String, to height: CGFloat) {
            guard let index = heights.firstIndex(where: { $0.id == id }) else { return XCTFail("no \(id)") }
            heights[index].height = height
            update()
        }

        func remove(_ ids: Set<String>) {
            heights.removeAll { ids.contains($0.id) }
            update()
        }

        var offset: CGFloat { view.contentOffset.y }
        var end: CGFloat { scroll.end }
        var top: CGFloat { view.contentOffset.y + view.adjustedContentInset.top }
        var bottom: CGFloat { view.contentOffset.y + view.bounds.height - view.adjustedContentInset.bottom }

        /// The reader drags the chat to `offset` and lets go there.
        func drag(to offset: CGFloat) {
            scroll.scrollViewWillBeginDragging(view)
            view.contentOffset.y = offset
            scroll.scrollViewDidEndDragging(view, willDecelerate: false)
            settle()
        }

        func drag(up distance: CGFloat) { drag(to: max(offset - distance, -view.adjustedContentInset.top)) }

        /// Where an entry shows on screen, from the top of the list's frame.
        func screenY(_ id: String) -> CGFloat? { scroll.layout.frame(of: id).map { $0.minY - offset } }

        /// The first entry that shows, at least partly.
        var firstShown: String? {
            scroll.layout.first(below: top).map { scroll.layout.ids[$0] }
        }

        /// Whether cells cover what shows, from the top of what shows (or the content's) to its bottom.
        var covered: Bool {
            let cells = view.visibleCells.map(\.frame).sorted { $0.minY < $1.minY }
            guard !cells.isEmpty else { return heights.isEmpty }
            var y = max(top, cells[0].minY)
            let bottom = min(bottom, view.contentSize.height - ChatLayout.padding)
            for frame in cells where frame.maxY > y && frame.minY < bottom {
                if frame.minY > y + ChatLayout.spacing + 0.5 { return false }
                y = frame.maxY
            }
            return y >= bottom - 0.5
        }

        /// The newest entry shows, its bottom above the bars below.
        var showsNewest: Bool {
            guard let last = heights.last, let frame = scroll.layout.frame(of: last.id) else { return true }
            return frame.maxY <= bottom + 0.5 && frame.maxY > top
        }
    }

    private func scale(_ view: UIView) -> CGFloat { view.traitCollection.displayScale > 0 ? view.traitCollection.displayScale : 3 }

    // MARK: Opening and following

    /// A chat opens at its very end, its newest rows at their real heights, those far above never laid out.
    func testAChatOpensAtItsEnd() {
        let chat = Chat(rows: 300)
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        XCTAssertTrue(chat.scroll.following)
        XCTAssertTrue(chat.showsNewest)
        XCTAssertTrue(chat.covered)
        XCTAssertEqual(chat.scroll.layout.frame(of: "m299")?.height, 80 + 4 * 40)
        XCTAssertNil(chat.view.visibleCells.first { ($0 as? ChatCell)?.id == "m0" }, "rows far above are not laid out")
    }

    /// A following chat rests on a whole pixel at its end, whatever heights the rows have.
    func testAFollowingChatSettlesAtAnEndBetweenPixels() {
        let chat = Chat(rows: 40) { 50.3 + CGFloat($0) * 0.37 }
        let pixel = 1 / scale(chat.view)
        XCTAssertEqual(chat.offset, chat.end, accuracy: pixel)
        chat.append(1, height: 33.33)
        XCTAssertEqual(chat.offset, chat.end, accuracy: pixel)
        XCTAssertTrue(chat.showsNewest)
    }

    /// A chat shorter than the screen sits at its bottom, above the bars, and does not move.
    func testAShortChatSitsAtTheBottom() {
        let chat = Chat(rows: 2) { _ in 100 }
        guard let last = chat.scroll.layout.frame(of: "m1") else { return XCTFail() }
        XCTAssertEqual(last.maxY + ChatLayout.padding, chat.bottom, accuracy: 0.5)
        XCTAssertTrue(chat.scroll.layout.fits)
    }

    /// A chat with no messages shows its placeholder: nothing moves.
    func testAnEmptyChatStaysPut() {
        let chat = Chat(rows: 0)
        let offset = chat.offset
        chat.update()
        XCTAssertEqual(chat.offset, offset, accuracy: 0.5)
        XCTAssertTrue(chat.covered)
    }

    /// At the end, the chat follows each new message.
    func testAtTheEndTheChatFollows() {
        let chat = Chat(rows: 60)
        for _ in 0..<5 {
            chat.append(1, height: 220)
            XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
            XCTAssertTrue(chat.showsNewest)
        }
    }

    /// A reply growing as it streams keeps its end in view while the reader follows.
    func testAFollowingChatKeepsAGrowingReplyInView() {
        let chat = Chat(rows: 60)
        for height in stride(from: 100, through: 1200, by: 110) {
            chat.resize("m59", to: CGFloat(height))
            XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
            XCTAssertTrue(chat.covered)
        }
    }

    /// A few points short of the end, letting go still follows.
    func testAFewPointsShortOfTheEndStillFollows() {
        let chat = Chat(rows: 60)
        chat.drag(to: chat.end - 10)
        XCTAssertTrue(chat.scroll.following)
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        chat.append(1)
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
    }

    /// Rows above settling to heights other than their estimates as the chat opens
    /// never move a following chat off its end.
    func testAnOpeningChatShowsItsNewestMessageAsRowsGrowAbove() {
        let chat = Chat(rows: 120)
        for n in stride(from: 100, to: 120, by: 3) { chat.resize("m\(n)", to: 400) }
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        XCTAssertTrue(chat.showsNewest)
        XCTAssertTrue(chat.covered)
    }

    /// The keyboard and the composer change the bars' height: a following chat keeps its
    /// end above them; a scrolled-up one keeps what shows at the top of the screen.
    func testTheKeyboardAndTheComposerKeepTheEndOrWhatShows() {
        let chat = Chat(rows: 100)
        for bottom: CGFloat in [400, 120, 90] {
            chat.insets.bottom = bottom
            chat.update()
            XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5, "bars \(bottom)")
            XCTAssertTrue(chat.showsNewest, "bars \(bottom)")
        }
        chat.drag(up: 3000)
        XCTAssertFalse(chat.scroll.following)
        let shown = chat.firstShown!
        let place = chat.screenY(shown)!
        for bottom: CGFloat in [400, 90] {
            chat.insets.bottom = bottom
            chat.update()
            XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5, "bars \(bottom)")
        }
    }

    /// A frame change, as a rotation or a split window, keeps a following chat at its end.
    func testANewFrameKeepsTheEnd() {
        let chat = Chat(rows: 80)
        chat.view.frame = CGRect(x: 0, y: 0, width: 390, height: 500)
        chat.settle()
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        chat.view.frame = chat.window.bounds
        chat.settle()
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        XCTAssertTrue(chat.covered)
    }

    // MARK: Scrolled up

    /// Scrolled up, a new message below leaves what shows in place, and the chat doesn't follow.
    func testScrolledUpANewMessageLeavesWhatShowsInPlace() {
        let chat = Chat(rows: 100)
        chat.drag(up: 4000)
        let shown = chat.firstShown!, place = chat.screenY(shown)!
        chat.append(3, height: 500)
        XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5)
        XCTAssertFalse(chat.scroll.following)
    }

    /// Scrolled up, the newest message growing below leaves what shows in place.
    func testScrolledUpAGrowingMessageLeavesWhatShowsInPlace() {
        let chat = Chat(rows: 100)
        chat.drag(up: 4000)
        let shown = chat.firstShown!, place = chat.screenY(shown)!
        for height in stride(from: 200, through: 2000, by: 300) {
            chat.resize("m99", to: CGFloat(height))
            XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5)
        }
    }

    /// Scrolled up, a row above what shows changing height leaves what shows in place.
    func testScrolledUpAnEditAboveLeavesWhatShowsInPlace() {
        let chat = Chat(rows: 100)
        chat.drag(up: 4000)
        let shown = chat.firstShown!, place = chat.screenY(shown)!
        let index = chat.scroll.layout.index[shown]!
        chat.resize("m\(index - 2)", to: 700)
        XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5)
        chat.resize("m\(index - 1)", to: 30)
        XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5)
    }

    /// Scrolled up, a card and rows changing above and below at once leave what shows in place.
    func testScrolledUpACardAndRowsAboveLeaveWhatShowsInPlace() {
        let chat = Chat(rows: 100)
        chat.drag(up: 4000)
        let shown = chat.firstShown!, place = chat.screenY(shown)!
        let index = chat.scroll.layout.index[shown]!
        chat.resize("m\(index - 3)", to: 500)
        chat.remove(["m\(index - 5)"])
        chat.append(2)
        chat.resize("m\(index + 1)", to: 420)
        XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5)
        XCTAssertTrue(chat.covered)
    }

    /// Older messages loaded above a reader at the top leave what shows where it is, never blank.
    func testOlderMessagesLoadedAtTheTopLeaveWhatShowsInPlace() {
        let chat = Chat(rows: 30)
        chat.drag(to: -chat.view.adjustedContentInset.top)
        XCTAssertTrue(chat.scroll.nearTop)
        let shown = chat.firstShown!, place = chat.screenY(shown)!
        for _ in 0..<3 {
            chat.prepend(50)
            XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5)
            XCTAssertTrue(chat.covered)
        }
        XCTAssertFalse(chat.scroll.following)
    }

    /// Scrolling up through rows whose estimated heights are wrong, they settle as they
    /// show and what the reader reads stays where it is on screen.
    func testScrollingUpKeepsWhatShowsAsRowsAboveSettle() {
        let chat = Chat(rows: 300) { $0 % 7 == 0 ? 900 : 60 }
        for _ in 0..<12 {
            chat.drag(up: 600)
            let shown = chat.firstShown!, place = chat.screenY(shown)!
            chat.settle()
            XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5)
            XCTAssertTrue(chat.covered)
        }
    }

    /// Scrolled up in a busy chat, many changes in a row (streamed responses, new rows)
    /// never move the reader, take them to the end, or build a new list.
    func testScrolledUpABusyChatNeverMovesTheReader() {
        let chat = Chat(rows: 200)
        let list = chat.view
        chat.drag(up: 6000)
        let shown = chat.firstShown!, place = chat.screenY(shown)!
        for step in 0..<40 {
            if step % 5 == 0 { chat.append(1) } else { chat.resize(chat.heights.last!.id, to: 100 + CGFloat(step) * 20) }
            XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5, "step \(step)")
        }
        XCTAssertFalse(chat.scroll.following)
        XCTAssertTrue(chat.covered)
        XCTAssertTrue(chat.scroll.view === list, "the same list")
    }

    /// Rows that fold away under a scrolled-up reader leave the chat showing rows, never blank.
    func testFoldedRowsUnderAScrolledUpReaderNeverLeaveItBlank() {
        let chat = Chat(rows: 200)
        chat.drag(up: 3000)
        let ids = Set(chat.heights.suffix(60).map(\.id))
        chat.remove(ids)
        XCTAssertTrue(chat.covered)
        XCTAssertLessThanOrEqual(chat.offset, chat.end + 0.5)
    }

    /// A following chat whose newest responses fold into one row shows its newest message.
    func testAChatWhoseResponsesFoldShowsItsNewestMessage() {
        let chat = Chat(rows: 200)
        chat.remove(Set(chat.heights.suffix(30).dropLast().map(\.id)))
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        XCTAssertTrue(chat.showsNewest)
        XCTAssertTrue(chat.covered)
    }

    // MARK: Moving on purpose

    /// The jump button from far up shows the newest message at once.
    func testJumpingToTheEndFromFarUpShowsTheNewestMessage() {
        let chat = Chat(rows: 300)
        chat.drag(up: 20000)
        let rested = chat.restedAtEnd
        chat.scroll.jumpToEnd()
        chat.settle()
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        XCTAssertTrue(chat.scroll.following)
        XCTAssertTrue(chat.showsNewest)
        XCTAssertTrue(chat.covered)
        XCTAssertEqual(chat.restedAtEnd, rested + 1, "at the end, the window shrinks back")
    }

    /// From near the end, the jump scrolls there and lands at the end.
    func testJumpingToTheEndFromNearItLandsThere() {
        let chat = Chat(rows: 100)
        chat.drag(up: 300)
        let rested = chat.restedAtEnd
        chat.scroll.jumpToEnd()
        let deadline = Date().addingTimeInterval(2)
        while Date() < deadline, chat.restedAtEnd == rested { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
        chat.settle()
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        XCTAssertTrue(chat.scroll.following)
        XCTAssertEqual(chat.restedAtEnd, rested + 1, "landed, the window shrinks back")
    }

    /// A search match or a reference scrolls its row to the middle, and stays there as
    /// rows change; one not in the list yet is scrolled to once it is.
    func testScrollingToARowShowsItInTheMiddle() {
        let chat = Chat(rows: 200)
        chat.scroll.scroll(to: "m50", center: true, animated: false)
        chat.settle()
        guard let frame = chat.scroll.layout.frame(of: "m50") else { return XCTFail() }
        XCTAssertEqual(frame.midY, (chat.top + chat.bottom) / 2, accuracy: 1)
        XCTAssertFalse(chat.scroll.following)
        chat.scroll.scroll(to: "o0-200", center: true, animated: false)
        chat.prepend(10)
        guard let older = chat.scroll.layout.frame(of: "o0-200") else { return XCTFail() }
        XCTAssertTrue(older.maxY > chat.top && older.minY < chat.bottom, "the pending row shows once it is in the list")
    }

    /// A row the reader opens grows below what shows, not pushing it up, though the chat
    /// followed; once it settles, the chat follows only if the end still shows.
    func testARowTheReaderOpensGrowsInPlace() {
        let chat = Chat(rows: 60)
        let row = chat.heights[57].id
        let place = chat.screenY(row)!
        chat.scroll.holdPlace()
        chat.resize(row, to: 1500)
        XCTAssertEqual(chat.screenY(row)!, place, accuracy: 0.5)
        RunLoop.main.run(until: Date().addingTimeInterval(1.2))
        chat.settle()
        XCTAssertEqual(chat.screenY(row)!, place, accuracy: 0.5)
        XCTAssertFalse(chat.scroll.following, "the end went below the screen")
    }

    // MARK: Window, background, covers

    /// Back at the end the chat is told so, to hold a page again; rows leaving above
    /// a following chat leave it at its end.
    func testBackAtTheEndTheWindowShrinksWithoutAJump() {
        let chat = Chat(rows: 60)
        chat.drag(up: 2000)
        chat.prepend(300)
        XCTAssertEqual(chat.restedAtEnd, 0)
        chat.drag(to: chat.end)
        XCTAssertEqual(chat.restedAtEnd, 1)
        XCTAssertTrue(chat.scroll.following)
        chat.remove(Set(chat.heights.prefix(300).map(\.id)))
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        XCTAssertTrue(chat.showsNewest)
        XCTAssertTrue(chat.covered)
    }

    /// Back from the background, a resync replaces the chat's rows with more of them:
    /// following, it shows the newest; scrolled up, what showed stays.
    func testAResyncKeepsTheEndOrWhatShows() {
        let chat = Chat(rows: 100)
        chat.window.isHidden = true
        chat.append(30, height: 180)
        chat.window.isHidden = false
        chat.settle()
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
        XCTAssertTrue(chat.showsNewest)
        chat.drag(up: 5000)
        let shown = chat.firstShown!, place = chat.screenY(shown)!
        chat.window.isHidden = true
        chat.append(30, height: 180)
        chat.prepend(20)
        chat.window.isHidden = false
        chat.settle()
        XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5)
    }

    /// A photo opened from a row covers the chat full screen: UIKit takes the list out of
    /// its window. Nothing moves or is built anew, and once it closes the chat is where it was.
    func testAFullScreenCoverLeavesTheChatAsItWas() {
        for scrolledUp in [true, false] {
            let chat = Chat(rows: 300)
            let list = chat.view
            if scrolledUp { chat.drag(up: 5000) }
            chat.measureAhead()
            let offset = chat.offset
            let parent = chat.view.superview
            chat.view.removeFromSuperview()
            chat.settle()
            parent?.addSubview(chat.view)
            chat.settle()
            XCTAssertEqual(chat.offset, offset, accuracy: 0.5, "scrolled up \(scrolledUp)")
            XCTAssertEqual(chat.scroll.following, !scrolledUp)
            XCTAssertTrue(chat.scroll.view === list)
            XCTAssertTrue(chat.covered)
        }
    }

    /// An open streaming chat: rows arrive and grow on every tick while it opens and
    /// settles; every layout shows rows at its end, and the list is the one it opened with.
    func testAStreamingChatOpensOnItsNewestRowsWithoutAGap() {
        let chat = Chat(rows: 60)
        let list = chat.view
        for tick in 0..<30 {
            if tick % 6 == 0 { chat.append(1, height: 60) } else { chat.resize(chat.heights.last!.id, to: 60 + CGFloat(tick) * 15) }
            XCTAssertTrue(chat.covered, "tick \(tick)")
            XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5, "tick \(tick)")
        }
        XCTAssertTrue(chat.scroll.view === list)
    }

    // MARK: Heights measured once

    private var measured: Int { PerfProbe.counts.measured }
    private var premeasured: Int { PerfProbe.counts.premeasured }

    /// A chat opened again, in another list, takes the heights the first measured:
    /// none of its rows is measured again, scrolled through or not.
    func testAChatOpenedAgainTakesItsHeightsFromTheCache() {
        let cache = RowHeightCache()
        let first = Chat(rows: 120, cache: cache) { $0 % 7 == 0 ? 900 : 60 }
        first.measureAhead()
        XCTAssertEqual(cache.count, 120)
        let cells = measured, ahead = premeasured
        let again = Chat(rows: 120, cache: cache) { $0 % 7 == 0 ? 900 : 60 }
        again.measureAhead()
        for _ in 0..<10 { again.drag(up: 900) }
        XCTAssertEqual(measured - cells, 0, "no cell measured")
        XCTAssertEqual(premeasured - ahead, 0, "nothing measured off screen")
        XCTAssertTrue(again.covered)
        XCTAssertEqual(again.scroll.layout.frame(of: "m7")?.height, 900)
    }

    /// A row is measured again when its revision, the list's width, or the text size changes;
    /// not as the color scheme changes.
    func testAHeightIsMeasuredAgainOnlyForWhatChangesIt() {
        let chat = Chat(rows: 40)
        chat.measureAhead()
        var cells = measured

        chat.environment.colorScheme = .dark
        chat.update()
        chat.measureAhead()
        XCTAssertEqual(measured, cells, "the color scheme keeps heights")
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)

        let work = measured + premeasured
        chat.revisions["m39"] = 7
        chat.update()
        chat.measureAhead()
        XCTAssertEqual(measured + premeasured, work + 1, "a new revision is measured again")
        XCTAssertTrue(chat.scroll.layout.measured("m39"))
        cells = measured

        chat.environment.dynamicTypeSize = .xxxLarge
        chat.update()
        XCTAssertGreaterThan(measured, cells, "a new text size measures what shows again")
        chat.measureAhead()
        XCTAssertTrue((0..<40).allSatisfy { chat.scroll.layout.measured("m\($0)") })

        chat.environment.dynamicTypeSize = .large
        chat.update()
        chat.measureAhead()
        cells = measured
        let ahead = premeasured
        chat.view.frame = CGRect(x: 0, y: 0, width: 320, height: 844)
        chat.settle()
        chat.measureAhead()
        XCTAssertGreaterThan(measured + premeasured, cells + ahead, "a new width measures again")
        cells = measured
        let narrow = premeasured
        chat.view.frame = chat.window.bounds
        chat.settle()
        chat.measureAhead()
        XCTAssertEqual(measured + premeasured, cells + narrow, "the width before takes its heights from the cache")
        XCTAssertEqual(chat.offset, chat.end, accuracy: 0.5)
    }

    /// A row's revision changes with what it draws and around it, and not with what only lights it up.
    func testARowsRevisionFollowsWhatChangesItsHeight() {
        let message = Message(id: "1", topic: "t", from: .agent, ts: 1, text: "hello")
        let look = ChatView.RowLook(row: .message(message))
        let base = ChatView.revision(.message(message), look)
        var lit = look
        lit.match = "1"
        lit.highlighted = "1"
        XCTAssertEqual(ChatView.revision(.message(message), lit), base, "a search match or highlight keeps it")
        var edited = message
        edited.text = "hello there"
        XCTAssertNotEqual(ChatView.revision(.message(edited), look), base, "new text without a revision")
        var revised = message
        revised.rev = 3
        XCTAssertNotEqual(ChatView.revision(.message(revised), look), base)
        var delivered = message
        delivered.delivery = .failed
        XCTAssertNotEqual(ChatView.revision(.message(delivered), look), base)
        for change: (inout ChatView.RowLook) -> Void in [
            { $0.day = Date(timeIntervalSince1970: 0) }, { $0.first = true }, { $0.last = true },
            { $0.collapsed = ["1"] }, { $0.open = true }, { $0.readOnly = true }, { $0.marked = true },
            { $0.speaking = "1" }, { $0.latest = "1"; $0.running = true },
        ] {
            var changed = look
            change(&changed)
            XCTAssertNotEqual(ChatView.revision(.message(message), changed), base)
        }
    }

    /// Scrolled up, rows above are measured ahead off screen: what shows stays where it is
    /// meanwhile, and the rows show as the reader scrolls to them without being measured.
    func testRowsAboveAreMeasuredAheadAndShowWithoutMeasuring() {
        let chat = Chat(rows: 300) { $0 % 7 == 0 ? 900 : 60 + CGFloat($0 % 4) * 25 }
        chat.drag(up: 4000)
        let shown = chat.firstShown!, place = chat.screenY(shown)!
        let index = chat.scroll.layout.index[shown]!
        chat.measureAhead()
        XCTAssertTrue((0..<index).allSatisfy { chat.scroll.layout.measured("m\($0)") }, "every row above measured")
        XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5, "what shows stays put")
        XCTAssertFalse(chat.scroll.following)
        let cells = measured
        for _ in 0..<20 {
            chat.drag(up: 700)
            XCTAssertTrue(chat.covered)
        }
        XCTAssertEqual(measured, cells, "rows measured ahead show without measuring their cells")
        for _ in 0..<10 { chat.drag(to: min(chat.offset + 1500, chat.end)) }
        XCTAssertEqual(measured, cells, "nor scrolled back to")
    }

    /// The off-screen measure is the cell's: text that wraps measures the same either way.
    func testMeasuringAheadMatchesTheCell() {
        let chat = Chat(rows: 80)
        let words = (0..<120).map { "word\($0 % 17)" }
        for n in 0..<6 { chat.texts["m\(n)"] = words.prefix(20 * (n + 1)).joined(separator: " ") }
        chat.update()
        chat.measureAhead()
        let ahead = (0..<6).map { chat.scroll.layout.measuredHeight(of: "m\($0)") ?? 0 }
        XCTAssertTrue(ahead.allSatisfy { $0 > 30 })
        chat.drag(to: -chat.view.adjustedContentInset.top)
        chat.scroll.measure(fresh: true)
        chat.settle()
        let cells = (0..<6).map { chat.scroll.layout.measuredHeight(of: "m\($0)") ?? 0 }
        for n in 0..<6 { XCTAssertEqual(cells[n], ahead[n], accuracy: 0.5 / scale(chat.view), "m\(n)") }
    }

    /// A cell taken for another row settles at the height that row measured: it is not
    /// measured again, while a row's own change of size still is.
    func testARecycledCellOnAMeasuredRowIsNotMeasuredAgain() {
        let chat = Chat(rows: 200) { 40 + CGFloat($0 % 9) * 37 }
        chat.measureAhead()
        let cells = measured
        for _ in 0..<25 {
            chat.drag(up: 500)
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
        }
        chat.settle()
        XCTAssertEqual(measured, cells, "no cell measured again as cells are reused")
        let shown = chat.firstShown!, place = chat.screenY(shown)!
        let below = chat.scroll.layout.ids[chat.scroll.layout.index[shown]! + 1]
        chat.resize(below, to: 333)
        XCTAssertEqual(chat.scroll.layout.frame(of: below)?.height, 333)
        XCTAssertEqual(chat.screenY(shown)!, place, accuracy: 0.5)
    }

    /// A new newest message takes the chat to its end only while it follows, or when this
    /// device sent it; owner messages from elsewhere, as a busy Master chat gets, do not.
    func testOnlyThisDevicesSendTakesAScrolledUpChatToItsEnd() {
        let sent = Message(id: "local-c1", topic: "t", from: .owner, ts: 1, text: "hi")
        let relayed = Message(id: "41", topic: "t", from: .owner, ts: 2, text: "from a teammate")
        let reply = Message(id: "42", topic: "t", from: .agent, ts: 3, text: "on it")
        XCTAssertTrue(ChatView.follows(sent, following: false))
        XCTAssertFalse(ChatView.follows(relayed, following: false))
        XCTAssertFalse(ChatView.follows(reply, following: false))
        XCTAssertTrue(ChatView.follows(relayed, following: true))
        XCTAssertTrue(ChatView.follows(reply, following: true))
    }
}
