import SwiftUI
import VendettaKit
import XCTest

@testable import Vendetta

/// A link, a push or anything else that opens a chat closes the sheets, dialogs and pictures over the
/// app's screen; a form among them keeps what was typed.
@MainActor
final class CoversTests: XCTestCase {
    private var window: UIWindow?

    override func tearDown() async throws {
        window?.rootViewController?.dismiss(animated: false, completion: nil)
        window?.isHidden = true
        window = nil
    }

    private func synced() async -> AppModel {
        let base = FileManager.default.temporaryDirectory.appendingPathComponent("covers-\(UUID().uuidString)")
        let model = AppModel(
            factory: MockServer(),
            keychain: MemoryCredentialStore(StoredCredentials(server: URL(string: "wss://mock.invalid/v1")!, token: MockServer.token, device: "mock-device")),
            persistence: StatePersistence(url: base.appendingPathComponent("state.json")),
            blobs: BlobCache(directory: base.appendingPathComponent("blobs"), kept: base.appendingPathComponent("kept")))
        model.start()
        _ = await wait { model.isOnline && model.synced }
        return model
    }

    private func wait(_ seconds: Double = 8, _ done: () -> Bool) async -> Bool {
        let end = Date().addingTimeInterval(seconds)
        while !done() {
            guard Date() < end else { return false }
            window?.layoutIfNeeded()
            try? await Task.sleep(for: .milliseconds(20))
        }
        return true
    }

    private func show(_ view: some View, _ model: AppModel) throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.lazy.compactMap { $0 as? UIWindowScene }.first)
        let shown = UIWindow(windowScene: scene)
        shown.rootViewController = UIHostingController(rootView: AnyView(view.environment(model).environment(AudioPlayback())))
        shown.makeKeyAndVisible()
        window = shown
    }

    private var cover: UIViewController? { window?.rootViewController?.presentedViewController }

    /// The first field of what stands over the screen that takes text.
    private var field: (any UIView & UITextInput)? {
        func find(_ view: UIView) -> (any UIView & UITextInput)? {
            if let field = view as? UITextField { return field }
            if let field = view as? UITextView, field.isEditable { return field }
            return view.subviews.lazy.compactMap(find).first
        }
        return UIApplication.shared.topCover.flatMap { find($0.view) }
    }

    private var words: String? {
        (field as? UITextField)?.text ?? (field as? UITextView)?.text
    }

    private func type(_ text: String, after: String = "") async throws {
        let ready = await wait { self.field?.window != nil }
        XCTAssertTrue(ready)
        let field = try XCTUnwrap(field)
        field.becomeFirstResponder()
        field.insertText(text)
        let typed = await wait { self.words == after + text }
        XCTAssertTrue(typed)
    }

    /// A sheet's state goes back to closed as UIKit closes it, which isim does not do: there it comes up again.
    private func needsStateReset(_ nest: Nest) async throws {
        nest.first = true
        _ = await wait { self.cover != nil && self.cover?.isBeingPresented == false }
        window?.rootViewController?.dismiss(animated: true, completion: nil)
        guard await wait(3, { !nest.first }) else { throw XCTSkip("isim leaves the state of a sheet UIKit closed") }
        _ = await wait { self.cover == nil }
    }

    /// Each sheet and screen the app's root opens.
    func testALinkClosesWhatStandsOverTheChats() async throws {
        let model = await synced()
        try show(RootView(), model)
        let asks: [(String, () -> Void, () -> Bool)] = [
            ("search", { model.openSearch() }, { model.searchOpen }),
            ("terminal", { model.inspect(topic: "t-lead") }, { model.inspection != nil }),
            ("new agent", { model.newAgentAsk = NewAgentAsk(project: nil, draft: nil) }, { model.newAgentAsk != nil }),
            ("forward", { model.forwardAsk = ForwardAsk(draft: "Hello") }, { model.forwardAsk != nil }),
        ]
        for (index, (name, open, stands)) in asks.enumerated() {
            open()
            let up = await wait { self.cover != nil }
            XCTAssertTrue(up, name)
            let topic = index.isMultiple(of: 2) ? "t-coach" : "t-lead"
            model.openLink(.topic(topic))
            XCTAssertEqual(model.path, [.topic(topic)], name)
            let closed = await wait { self.cover == nil }
            XCTAssertTrue(closed, name)
            XCTAssertFalse(stands(), name)
        }
    }

    /// A sheet a view opens from its own state closes too, with what stands on it, and can open again.
    func testALinkClosesASheetOnASheet() async throws {
        let model = await synced()
        let nest = Nest()
        try show(NestView(nest: nest), model)
        try await needsStateReset(nest)
        for _ in 0..<2 {
            nest.first = true
            let first = await wait { self.cover != nil }
            XCTAssertTrue(first)
            nest.second = true
            let second = await wait { self.cover?.presentedViewController != nil }
            XCTAssertTrue(second)
            model.show(.topic("t-coach"))
            let closed = await wait { self.cover == nil && !nest.first && !nest.second }
            XCTAssertTrue(closed)
        }
    }

    /// Tapped as a sheet still comes up, it closes that one as well.
    func testALinkClosesASheetStillComingUp() async throws {
        let model = await synced()
        let nest = Nest()
        try show(NestView(nest: nest), model)
        try await needsStateReset(nest)
        nest.first = true
        let coming = await wait { self.cover != nil }
        XCTAssertTrue(coming)
        model.show(.topic("t-coach"))
        let closed = await wait { self.cover == nil && !nest.first }
        XCTAssertTrue(closed)
    }

    /// A link in a sheet to a reply of the chat beneath it shows that chat.
    func testAReferenceToTheChatBeneathClosesTheSheet() async throws {
        let model = await synced()
        let refs = try XCTUnwrap(model.state.messages["t-lead"]?.first { $0.refs != nil && $0.from == .agent }?.refs)
        let nest = Nest()
        try show(NestView(nest: nest), model)
        try await needsStateReset(nest)
        model.show(.topic("t-running"))
        nest.first = true
        let up = await wait { self.cover != nil }
        XCTAssertTrue(up)
        await model.openReference(try XCTUnwrap(Reference(link: refs[0].link)), refs: refs, from: "t-running")
        let closed = await wait { self.cover == nil }
        XCTAssertTrue(closed)
        XCTAssertEqual(model.path, [.topic("t-running")])
        XCTAssertEqual(model.referenceTarget?.topic, "t-running")
    }

    /// What a page or a link opens over the screen comes up in place of a sheet that stands there.
    func testALinkToASheetOpensItInPlaceOfAnother() async throws {
        let model = await synced()
        let nest = Nest()
        try show(NestView(nest: nest), model)
        try await needsStateReset(nest)
        try show(RootView(), model)
        model.openSearch()
        let up = await wait { self.cover != nil }
        XCTAssertTrue(up)
        let search = cover
        model.follow(.navigate("new_agent", ["draft": "From a page"]), plugin: "dashboard")
        let opened = await wait { self.cover != nil && self.cover !== search && self.words == "From a page" }
        XCTAssertTrue(opened)
        XCTAssertFalse(model.searchOpen)
        model.closeCovers { model.openSearch("lead") }
        let searching = await wait { self.words == "lead" }
        XCTAssertTrue(searching)
    }

    /// The owner opened a sheet while a tapped push waited for its chat: it stays.
    func testAPushWaitingForItsChatLeavesASheetOpenedMeanwhile() async throws {
        let model = await synced()
        let nest = Nest()
        try show(NestView(nest: nest), model)
        for before in [false, true] {
            model.path = []
            nest.first = before
            if before {
                let up = await wait { self.cover != nil }
                XCTAssertTrue(up)
            }
            model.openPush(["topic": "t-later", "message": "1"])
            nest.first = true
            let up = await wait { self.cover != nil }
            XCTAssertTrue(up)
            let from = try XCTUnwrap(model.pendingPush?.from)
            XCTAssertEqual(model.stayed(from), before)
            nest.first = false
            let down = await wait { self.cover == nil }
            XCTAssertTrue(down)
            XCTAssertTrue(model.stayed(from))
        }
        model.pendingPush?.expiry.cancel()
        model.pendingPush = nil
    }

    /// Every form that takes words has them again when opened after a link closed it, and not after Cancel.
    func testAFormALinkClosedKeepsWhatWasTyped() async throws {
        let model = await synced()
        let probe = Nest()
        try show(NestView(nest: probe), model)
        try await needsStateReset(probe)
        await model.refreshProjects()
        let project = try XCTUnwrap(model.projects.first { !$0.isChats })
        let forms: [(String, AnyView)] = [
            ("agent", AnyView(NewChatScreen())),
            ("schedule", AnyView(ScheduleEditor(original: nil))),
            ("task", AnyView(TaskEditor(target: .new(nil), zone: "UTC"))),
            ("project", AnyView(ProjectSettingsSheet(project: project))),
        ]
        for (name, form) in forms {
            let nest = Nest()
            nest.form = AnyView(form.environment(model))
            try show(NestView(nest: nest), model)
            nest.first = true
            let up = await wait { self.field?.window != nil }
            XCTAssertTrue(up, name)
            let empty = words ?? ""
            try await type("x1", after: empty)
            model.show(.topic("t-coach"))
            let closed = await wait { self.cover == nil && !nest.first }
            XCTAssertTrue(closed, name)
            nest.first = true
            let back = await wait { self.words == empty + "x1" }
            XCTAssertTrue(back, name)
            nest.first = false
            let down = await wait { self.cover == nil }
            XCTAssertTrue(down, name)
            nest.first = true
            let again = await wait { self.field?.window != nil }
            XCTAssertTrue(again, name)
            try? await Task.sleep(for: .milliseconds(200))
            XCTAssertEqual(words ?? "", empty, name)
            nest.first = false
            let over = await wait { self.cover == nil }
            XCTAssertTrue(over, name)
            window?.isHidden = true
        }
    }

    /// A draft goes back once, to its own form, and not after the form was sent.
    func testADraftGoesBackOnceToItsForm() {
        let forms = FormDrafts()
        let (a, b) = (UUID(), UUID())
        forms.opened(a, "a") { "one" }
        forms.opened(b, "b") { nil }
        forms.keep()
        XCTAssertNil(forms.take("b", as: String.self))
        XCTAssertEqual(forms.take("a"), "one")
        XCTAssertNil(forms.take("a", as: String.self))
        forms.keep()
        forms.drop("a")
        XCTAssertNil(forms.take("a", as: String.self))
        forms.closed(a)
        forms.keep()
        XCTAssertNil(forms.take("a", as: String.self))
    }
}

@MainActor @Observable
private final class Nest {
    var first = false
    var second = false
    var form = AnyView(Text("First"))
}

private struct NestView: View {
    @Bindable var nest: Nest

    var body: some View {
        Text("Screen").sheet(isPresented: $nest.first) {
            nest.form.sheet(isPresented: $nest.second) { Text("Second") }
        }
    }
}
