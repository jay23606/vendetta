import VendettaKit
import SwiftUI
import XCTest

@testable import Vendetta

/// Notes between the people of a shared chat against the mock's sharing world:
/// @ lists the chat's people first, a draft naming one is a note with the
/// warning, it goes as `notes add` and never as a prompt, and it shows as a note.
extension AppModelTests {
    func sharedModel() async throws -> AppModel {
        MockSharing.testing = true
        MockSharing.shared.world()
        MockSharing.notesSent = []
        addTeardownBlock { @MainActor in
            MockSharing.testing = false
            MockSharing.shared.world()
            MockSharing.notesSent = []
        }
        let model = model()
        model.start()
        _ = await wait { model.isOnline && model.synced && model.state.topics["t-grocery"] != nil }
        return model
    }

    func testAtInASharedChatListsItsPeopleFirst() async throws {
        let model = try await sharedModel()
        XCTAssertTrue(model.isSharedChat("t-grocery"), "this person shares groceries with Ana")
        XCTAssertTrue(model.isSharedChat("ts1"), "Ana shares recipes")
        XCTAssertFalse(model.isSharedChat("t-running"))
        XCTAssertTrue(model.mentionChoices(topic: "t-grocery", term: "").allSatisfy { $0.kind != .person }, "none until asked")
        await model.refreshChatPeople("t-grocery")
        let choices = model.mentionChoices(topic: "t-grocery", term: "")
        XCTAssertEqual(choices.first?.kind, .person)
        XCTAssertEqual(choices.first?.name, "Ana")
        XCTAssertEqual(choices.first?.id, "ana")
        XCTAssertEqual(choices.dropFirst().first?.kind, .agent, "then what @ lists elsewhere")
        XCTAssertEqual(choices.filter { $0.kind == .person }.count, 1)
        await model.refreshChatPeople("ts1")
        XCTAssertEqual(model.mentionChoices(topic: "ts1", term: "").prefix(2).map(\.name), ["Ana", "Mira"])
        XCTAssertEqual(model.mentionChoices(topic: "ts1", term: "mi").first?.name, "Mira")
        // A chat no one else sees asks nothing and lists no one.
        await model.refreshChatPeople("t-running")
        XCTAssertNil(model.chatPeople["t-running"])
        XCTAssertTrue(model.mentionChoices(topic: "t-running", term: "").allSatisfy { $0.kind != .person })
    }

    func testADraftNamingAPersonIsANoteAndSaysOnlyPeopleSeeIt() async throws {
        let model = try await sharedModel()
        await model.refreshChatPeople("t-grocery")
        let note = try XCTUnwrap(model.noteDraft(topic: "t-grocery", text: "@Ana the oat milk is in", attachments: 0, replying: false))
        XCTAssertEqual(note.mentions, ["ana"])
        XCTAssertNil(note.blocked)
        XCTAssertEqual(Mention.noteWarning, "Only people see this; the agent won't.")
        XCTAssertNil(model.noteDraft(topic: "t-grocery", text: "Add oat milk", attachments: 0, replying: false), "a prompt")
        XCTAssertNil(model.noteDraft(topic: "t-grocery", text: "@Anastasia hi", attachments: 0, replying: false))
        XCTAssertNil(model.noteDraft(topic: "t-running", text: "@Ana hi", attachments: 0, replying: false), "not a shared chat")
        // A note carries no attachments or reply: it waits, saying why.
        XCTAssertNotNil(model.noteDraft(topic: "t-grocery", text: "@Ana look", attachments: 1, replying: false)?.blocked)
        XCTAssertNotNil(model.noteDraft(topic: "t-grocery", text: "@Ana look", attachments: 0, replying: true)?.blocked)
    }

    func testSendingANoteGoesAsNotesAddAndArrivesAsANote() async throws {
        let model = try await sharedModel()
        await model.refreshChatPeople("t-grocery")
        let prompt = MockSocket.prompts["t-grocery"]
        let text = "@Ana the oat milk is in"
        let note = try XCTUnwrap(model.noteDraft(topic: "t-grocery", text: text, attachments: 0, replying: false))
        let sent = await model.addNote(topic: "t-grocery", text: text, mentions: note.mentions)
        XCTAssertTrue(sent)
        XCTAssertEqual(MockSharing.notesSent, [["topic": "t-grocery", "text": .string(text), "mentions": ["ana"]]])
        XCTAssertEqual(MockSocket.prompts["t-grocery"], prompt, "nothing reached the agent")
        let arrived = await wait { model.state.messages["t-grocery"]?.contains { $0.note != nil } == true }
        XCTAssertTrue(arrived)
        let message = try XCTUnwrap(model.state.messages["t-grocery"]?.last { $0.note != nil })
        XCTAssertEqual(message.text, text)
        XCTAssertEqual(message.note?.heading, "You to Ana")
        XCTAssertFalse(message.isOwn, "not the owner's bubble")
        XCTAssertNil(message.delivery)
        XCTAssertFalse(message.offersSendAgain)
        XCTAssertFalse(message.mentionsMe)
        // Someone who no longer sees the chat: refused, with the worker's words.
        let refused = await model.addNote(topic: "t-grocery", text: "@Boris hi", mentions: ["boris"])
        XCTAssertFalse(refused)
        XCTAssertEqual(model.toast?.text, "Someone you named no longer sees this chat; nothing was sent.")
        XCTAssertEqual(model.toast?.isError, true)
    }

    func testANoteToMeShowsAsANoteCardWithItsHeading() async throws {
        let model = try await sharedModel()
        let note = try XCTUnwrap(model.state.messages["ts1"]?.first { $0.note != nil }, "the history note")
        XCTAssertEqual(note.note?.heading, "Ana to you")
        XCTAssertTrue(note.mentionsMe)
        XCTAssertFalse(note.isOwn)
        XCTAssertNil(note.delivery)
        XCTAssertNil(note.receipt)
        XCTAssertTrue(note.isHistory)
        // A note is a run of its own, apart from the owner's prompts around it.
        let prompt = try XCTUnwrap(model.state.messages["ts1"]?.first { $0.isOwn })
        let looks = model.rows("ts1", RowsOptions(rows: 1000, showThinking: true, showToolCalls: true)).looks
        let look = try XCTUnwrap(looks[note.id])
        XCTAssertTrue(look.first && look.last)
        // Drawn as the note card.
        let row = MessageRow(message: note, look: look, latest: false, running: false, reply: { _ in }, open: { _ in })
        let host = UIHostingController(rootView: row.environment(model))
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 300))
        window.rootViewController = host
        window.makeKeyAndVisible()
        host.view.layoutIfNeeded()
        XCTAssertGreaterThan(host.view.sizeThatFits(CGSize(width: 390, height: 1000)).height, 20)
        XCTAssertEqual(look.kind, .note)
        XCTAssertNotEqual(looks[prompt.id]?.kind, .note)
    }
}

/// A project shared with this person before any chat ran there: its header offers +, which starts
/// at the sharer's, while their Vendetta answers, as its group says; out of reach, none.
extension AppModelTests {
    private func sharedWorld(ana state: String) async throws -> AppModel {
        MockSharing.testing = true
        MockSharing.shared.world()
        MockSharing.shared.setLink("ana", state)
        addTeardownBlock { @MainActor in
            MockSharing.testing = false
            MockSharing.shared.world()
        }
        let model = model()
        model.start()
        _ = await wait { model.isOnline && model.synced && model.listing.groups["g-peer-ana-qa-hello"] != nil }
        return model
    }

    func testASharedProjectWithNoChatStartsAgentsWhileItsSharerAnswers() async throws {
        let model = try await sharedWorld(ana: "linked")
        let group = try XCTUnwrap(model.listing.groups["g-peer-ana-qa-hello"])
        XCTAssertFalse(model.state.topics.values.contains { $0.group == group.id }, "no chat ran there yet")
        XCTAssertTrue(group.startsAgents)
        XCTAssertEqual(group.shared, WireSharedFrom(by: "Ana", state: .linked))
    }

    func testASharedProjectOutOfReachOffersNoNewAgent() async throws {
        let model = try await sharedWorld(ana: "unreachable")
        let group = try XCTUnwrap(model.listing.groups["g-peer-ana-qa-hello"])
        XCTAssertFalse(group.startsAgents)
        XCTAssertEqual(group.shared?.state, .unreachable)
    }
}

/// A sandbox project with no chat yet is known by its record starting in its sandbox, so a new
/// agent there takes no login: its sandbox's Sharing grants them.
extension AppModelTests {
    func testASandboxProjectWithNoChatIsKnownByItsRecord() async throws {
        setenv("MUX_FLEET_PLACES", "1", 1)
        addTeardownBlock { unsetenv("MUX_FLEET_PLACES") }
        let model = model()
        model.start()
        _ = await wait { model.isOnline && model.synced }
        await model.refreshProjects()
        XCTAssertFalse(model.isSandboxProject("shop"), "it starts on gpu-box")
        let shop = try XCTUnwrap(model.record("shop"))
        let set = await model.setProject(shop, defaultPlace: "shop")
        XCTAssertTrue(set)
        XCTAssertFalse(model.listing.groups.values.contains { $0.name == "shop" && $0.sandbox != nil }, "no chat says so")
        XCTAssertTrue(model.isSandboxProject("shop"))
    }
}

/// What @ lists: the open chat's project first, as its page lists it, in a list held below the header.
extension AppModelTests {
    /// vendetta with a pinned agent, the owner's own order, and a team whose member runs in shop.
    private func mentioningModel() async -> AppModel {
        func row(_ topic: String, _ band: String = "live", depth: Int = 0) -> JSON {
            ["topic": .string(topic), "depth": .number(Double(depth)), "band": .string(band)]
        }
        MockList.fixed = [
            "master": "t-master",
            "sections": [
                ["id": "g-master", "title": "Chats", "rows": [row("t-coach")]],
                ["id": "g-shop", "title": "shop", "rows": [row("t-media"), row("t-tax")]],
                ["id": "g-mux", "title": "vendetta", "rows": [
                    row("t-notes", "pinned"), row("t-running"), row("t-lead"), row("t-tax", depth: 1), row("t-audit", depth: 1),
                    row("t-checklist"), row("t-docs", "exited"),
                ]],
            ],
        ]
        addTeardownBlock { @MainActor in MockList.fixed = nil }
        let model = model()
        model.start()
        _ = await wait { model.isOnline && model.synced && model.listing.list.sections.count == 3 }
        return model
    }

    func testAtListsTheChatsProjectFirstInItsPagesOrder() async throws {
        let model = await mentioningModel()
        func listed(_ topic: String?, _ term: String = "") -> [String] {
            model.mentionChoices(topic: topic, term: term).filter { $0.kind == .agent }.map(\.id)
        }
        let page = try XCTUnwrap(model.listing.tree(project: "vendetta").sections.first).topics.map(\.id)
        XCTAssertEqual(page, ["t-notes", "t-running", "t-lead", "t-tax", "t-audit", "t-checklist", "t-docs"])
        // Each once, the open chat in its place; then the rest as the list has it.
        XCTAssertEqual(listed("t-audit"), page + ["t-master", "t-coach", "t-media"])
        XCTAssertEqual(listed("t-media"), ["t-media", "t-tax", "t-master", "t-coach"] + page.filter { $0 != "t-tax" })
        // A word typed keeps the project's matches first.
        XCTAssertEqual(listed("t-audit", "t-nothing"), [])
        XCTAssertEqual(listed("t-audit", "re"), ["t-notes", "t-lead", "t-checklist"])
        XCTAssertEqual(listed("t-audit", "i").last, "t-media", "shop's Site intro after vendetta's")
        // The Master's chat, and none, put no project first.
        let list = ["t-master", "t-coach", "t-media", "t-tax"] + page.filter { $0 != "t-tax" }
        XCTAssertEqual(listed("t-master"), list)
        XCTAssertEqual(listed(nil), list)
    }

    /// What stands between the title and a list keeps its place while a row fits; then the chat's bars
    /// give way, the message box's top edge, the bars under the title, and the attachments. The list never has more than is left.
    func testAListAboveTheMessageBoxTakesTheRoomLeftUnderTheHeader() {
        let space = PickerSpace(), list = UUID()
        XCTAssertEqual(space.height(most: 220), 220, "not laid out yet")
        space.title = 64
        space.measured(.bars, 60)
        space.measured(.strip, 40)
        space.measured(.titled, 50)
        space.measured(.attached, 80)
        /// The list's height with its bottom there, then what still stands.
        func room(_ bottom: CGFloat) -> [CGFloat] {
            space.opened(list, bottom: bottom)
            return [space.height(most: 220)] + zip(PickerSpace.Part.allCases, [60, 40, 50, 80]).filter { !space.givesWay($0.0) }.map(\.1)
        }
        XCTAssertEqual(room(600), [220, 60, 40, 50, 80])
        XCTAssertEqual(room(414), [120, 60, 40, 50, 80])
        XCTAssertEqual(room(338), [44, 60, 40, 50, 80])
        XCTAssertEqual(room(337), [103, 40, 50, 80], "less than a row: the chat's bars go")
        XCTAssertEqual(room(278), [44, 40, 50, 80])
        XCTAssertEqual(room(277), [83, 50, 80], "then the message box's top edge")
        XCTAssertEqual(room(238), [44, 50, 80])
        XCTAssertEqual(room(237), [93, 80], "then those under the title")
        XCTAssertEqual(room(188), [44, 80])
        XCTAssertEqual(room(187), [123], "then the attachments")
        XCTAssertEqual(room(84), [20])
        XCTAssertEqual(room(50), [0])
        // With room again they come back.
        XCTAssertEqual(room(414), [120, 60, 40, 50, 80])
        // A list that closes after the next opened takes nothing from it.
        space.closed(UUID())
        XCTAssertEqual(space.height(most: 220), 120)
        space.closed(list)
        XCTAssertFalse(space.givesWay(.bars))
        XCTAssertEqual(space.height(most: 220), 220)
    }

    /// What stands over a list, as a chat's bars and attachments do.
    @MainActor @Observable fileprivate final class Standing {
        var bars: CGFloat? = 100
        var attached: CGFloat? = 80
        var open = false
    }

    private struct StandingView: View {
        let standing: Standing
        let space: PickerSpace

        var body: some View {
            VStack(spacing: 0) {
                Spacer(minLength: 0)
                VStack(spacing: 0) {
                    if let height = standing.bars { Color.gray.frame(height: height) }
                }
                .modifier(GivesWay(part: .bars, space: space))
                VStack(spacing: 0) {
                    // Scrolls sideways, as the attachments do.
                    if let height = standing.attached { ScrollView(.horizontal) { Color.gray.frame(width: 64, height: height) } }
                }
                .modifier(GivesWay(part: .attached, space: space))
                if standing.open {
                    ScrollView { Color.gray.frame(height: 600) }.modifier(PickerRoom(most: 220))
                }
            }
            .ignoresSafeArea()
            .environment(\.pickerSpace, space)
        }
    }

    /// A part that changes, goes, or comes while it is out of the way leaves the next list the room it
    /// really has.
    func testAPartThatChangesOutOfTheWayLeavesTheNextListItsRoom() async {
        /// The next list's height in 260 points, after `change` under a list with 60 and then `close`.
        func next(bars: CGFloat? = 100, change: (Standing) -> Void, close: (Standing) -> Void = { _ in }) async -> CGFloat {
            let standing = Standing(), space = PickerSpace()
            standing.bars = bars
            let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 375, height: 600))
            window.rootViewController = UIHostingController(rootView: StandingView(standing: standing, space: space))
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            func settle() {
                window.layoutIfNeeded()
                RunLoop.main.run(until: Date().addingTimeInterval(0.02))
            }
            func away() -> Bool { space.givesWay(.attached) && space.height(most: 220) == 60 }
            settle()
            space.title = 540
            standing.open = true
            let hidden = await wait { settle(); return away() }
            XCTAssertTrue(hidden)
            change(standing)
            for _ in 0..<5 {
                settle()
                XCTAssertTrue(away(), "it came back with no room for it")
            }
            close(standing)
            standing.open = false
            let closed = await wait { settle(); return !space.givesWay(.attached) }
            XCTAssertTrue(closed)
            space.title = 340
            standing.open = true
            _ = await wait { settle(); return space.height(most: 220) < 220 }
            return space.height(most: 220)
        }
        let same = await next(change: { _ in })
        XCTAssertEqual(same, 80)
        let changed = await next(change: { $0.bars = 30 })
        XCTAssertEqual(changed, 150)
        let gone = await next(change: { $0.bars = nil })
        XCTAssertEqual(gone, 180)
        let came = await next(bars: nil, change: { $0.bars = 100 })
        XCTAssertEqual(came, 80)
        let back = await next(change: { standing in standing.bars = nil; standing.bars = 100 })
        XCTAssertEqual(back, 80)
        let sent = await next(change: { _ in }, close: { $0.attached = nil })
        XCTAssertEqual(sent, 160)
    }

    /// "Nothing matches" stands at its own height, a row at least, and takes no more than the room left.
    func testTheMessageInPlaceOfAListTakesItsOwnHeight() async {
        let model = await mentioningModel()
        func height(_ term: String, room: CGFloat) async -> CGFloat {
            let space = PickerSpace()
            space.title = 600 - room
            var shown: CGFloat = -1
            let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 375, height: 600))
            window.rootViewController = UIHostingController(rootView: VStack(spacing: 0) {
                Spacer(minLength: 0)
                MentionPicker(term: term) { _ in }
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { shown = $0 }
            }
            .ignoresSafeArea().environment(\.pickerSpace, space).environment(model))
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            for _ in 0..<5 {
                window.layoutIfNeeded()
                RunLoop.main.run(until: Date().addingTimeInterval(0.02))
            }
            return shown
        }
        let long = String(repeating: "wider", count: 60)
        let line = await height("zzz", room: 300)
        XCTAssertEqual(line, PickerSpace.row)
        let wrapped = await height(long, room: 300)
        XCTAssertGreaterThan(wrapped, 70)
        XCTAssertLessThan(wrapped, 220)
        let held = await height(long, room: 50)
        XCTAssertEqual(held, 50)
        let none = await height("zzz", room: 0)
        XCTAssertEqual(none, 0)
    }

    /// A chat with "@" in its box, in a window as tall as a phone leaves above its keyboard.
    @MainActor private final class MentionChat {
        let window: UIWindow
        private let host: UIViewController

        /// In the app's scene: a window in none gets no keyboard, and the list opens only while its box is typed in.
        init(_ model: AppModel, width: CGFloat, height: CGFloat) throws {
            window = UIWindow(windowScene: try XCTUnwrap(UIApplication.shared.connectedScenes.lazy.compactMap { $0 as? UIWindowScene }.first))
            window.frame = CGRect(x: 0, y: 0, width: width, height: height)
            host = UIHostingController(rootView: NavigationStack { ChatView(topic: "t-running") }
                .environment(model).environment(AudioPlayback()))
            window.rootViewController = host
            window.makeKeyAndVisible()
        }

        private func views(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(views) }
        func settle() {
            host.view.layoutIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
        }
        var field: PastingTextView? { views(window).lazy.compactMap { $0 as? PastingTextView }.first }
        var list: UIScrollView? {
            views(window).lazy.compactMap { $0 as? UIScrollView }
                .first { !($0 is UITextView) && !($0 is UICollectionView) && $0.contentSize.height >= 6 * 44 }
        }
        /// Where the list shows, in the window.
        var frame: CGRect { list.map { $0.convert($0.bounds, to: window) } ?? .null }
        /// The chat's messages start below the header: its bar and the pinned page's.
        var header: CGFloat {
            views(window).lazy.compactMap { $0 as? ChatCollectionView }.first
                .map { $0.convert(CGPoint(x: 0, y: $0.bounds.minY), to: window).y + $0.contentInset.top } ?? 0
        }
        var fits: Bool { list != nil && header > 0 && frame.minY >= header && frame.height >= PickerSpace.row }
        var place: String { "the list is at \(frame.minY)...\(frame.maxY), the header ends at \(header)" }
    }

    /// The chat opened at a size, its list settled below the header with a row or more showing.
    private func mentionChat(width: CGFloat, height: CGFloat, photo: Bool = false, fits: @escaping (MentionChat) -> Bool = \.fits) async throws -> MentionChat {
        let model = await mentioningModel()
        model.setDraft("@", for: "t-running")
        if photo {
            let image = UIGraphicsImageRenderer(size: CGSize(width: 40, height: 40)).image { $0.fill(CGRect(x: 0, y: 0, width: 40, height: 40)) }
            model.setDraftAttachments([try PhotoPreparation.jpeg(from: image)], for: "t-running")
        }
        let chat = try MentionChat(model, width: width, height: height)
        addTeardownBlock { @MainActor in chat.window.isHidden = true }
        _ = await wait { chat.settle(); return chat.field != nil }
        try XCTUnwrap(chat.field).becomeFirstResponder()
        let settled = await wait { chat.settle(); return fits(chat) }
        XCTAssertTrue(settled, chat.place)
        return chat
    }

    func testTheMentionListOpensAtItsFirstRowBelowTheHeader() async throws {
        let chat = try await mentionChat(width: 375, height: 430)
        let list = try XCTUnwrap(chat.list)
        XCTAssertEqual(list.contentOffset.y, -list.adjustedContentInset.top, accuracy: 0.5)
    }

    /// On its side a phone leaves 184 points above its keyboard, less than the bars and a row need;
    /// the simulator adds the 59 and 34 its insets take upright.
    func testTheMentionListStaysBelowTheHeaderOnItsSide() async throws {
        _ = try await mentionChat(width: 852, height: 184 + 59 + 34)
    }

    func testTheMentionListStaysBelowTheHeaderOnItsSideWithAPhotoAttached() async throws {
        _ = try await mentionChat(width: 852, height: 184 + 59 + 34, photo: true)
    }

    /// With no room at all it has no height, rather than going beneath the title.
    func testTheMentionListHasNoHeightWithNoRoom() async throws {
        let chat = try await mentionChat(width: 852, height: 184, fits: { $0.list != nil && $0.frame.height == 0 })
        XCTAssertEqual(chat.frame.height, 0)
    }

    /// Another word's list opens at its first match, wherever the last one was scrolled.
    func testAnotherWordsMentionsOpenAtTheirFirstRow() async throws {
        let chat = try await mentionChat(width: 375, height: 430)
        let every = try XCTUnwrap(chat.list)
        let tall = every.contentSize.height
        every.contentOffset.y = 60
        chat.settle()
        XCTAssertEqual(try XCTUnwrap(chat.list).contentOffset.y, 60, accuracy: 0.5)
        try XCTUnwrap(chat.field).insertText("ve")
        let narrowed = await wait { chat.settle(); return chat.list.map { $0.contentSize.height < tall } ?? false }
        XCTAssertTrue(narrowed)
        let list = try XCTUnwrap(chat.list)
        XCTAssertGreaterThan(list.contentSize.height - list.bounds.height, 60, "it could still be scrolled as far")
        XCTAssertEqual(list.contentOffset.y, -list.adjustedContentInset.top, accuracy: 0.5)
    }
}
