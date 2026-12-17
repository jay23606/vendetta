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
        let looks = model.rows("ts1", RowsOptions(rows: 1000, showThinking: true, showToolCalls: true, foldResponses: false)).looks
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
