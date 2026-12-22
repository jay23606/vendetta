import SwiftUI
import VendettaKit
import XCTest

@testable import Vendetta

/// What the screens outside a chat draw and where they take a tap.
@MainActor
final class ScreenRowTests: XCTestCase {
    private var window: UIWindow?

    override func tearDown() async throws {
        window?.isHidden = true
        window = nil
    }

    private func synced() async -> AppModel {
        let name = "rows-\(UUID().uuidString)"
        let base = FileManager.default.temporaryDirectory.appendingPathComponent(name)
        let model = AppModel(
            factory: MockServer(),
            keychain: MemoryCredentialStore(StoredCredentials(server: URL(string: "wss://mock.invalid/v1")!, token: MockServer.token, device: "mock-device")),
            persistence: StatePersistence(url: base.appendingPathComponent("state.json")),
            blobs: BlobCache(directory: base.appendingPathComponent("blobs"), kept: base.appendingPathComponent("kept")))
        model.start()
        for _ in 0..<200 where !(model.isOnline && model.synced) { try? await Task.sleep(nanoseconds: 25_000_000) }
        return model
    }

    private func show(_ view: some View, width: CGFloat = 370) -> CGSize {
        let host = UIHostingController(rootView: AnyView(view.frame(width: width)))
        let shown = UIWindow(frame: CGRect(x: 0, y: 0, width: width, height: 400))
        shown.rootViewController = host
        shown.makeKeyAndVisible()
        window = shown
        for _ in 0..<4 {
            host.view.layoutIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))
        }
        // The size asked for counts the window's safe area, which is not the view's.
        let whole = host.sizeThatFits(in: CGSize(width: width, height: 2000))
        let edges = host.view.safeAreaInsets
        return CGSize(width: whole.width - edges.left - edges.right, height: whole.height - edges.top - edges.bottom)
    }

    /// Where the row of `topic` draws its team's fold, and the row's size; nil where it draws none.
    private func fold(
        _ model: AppModel, _ topic: Topic, choosing: Bool = false, size: DynamicTypeSize = .large
    ) throws -> (place: CGRect, row: CGSize)? {
        let pair = try XCTUnwrap(model.homeListing.tree(exited: true).sections.lazy.compactMap { $0.teams["t-lead"] }.first)
        let row = try XCTUnwrap(model.homeListing.tree(exited: true).sections.lazy.flatMap(\.rows).first { $0.id == "t-lead" })
        let team = try XCTUnwrap(TeamFold(row: row, folded: false, teams: ["t-lead": pair]) {})
        var found: (CGRect, CGSize)?
        let view = ChatListRow(
            topic: topic, title: topic.title, team: team, choice: choosing ? .init(selected: false) {} : nil, inProject: true
        ) { _ in }
        .overlayPreferenceValue(TeamFoldPlace.self) { place in
            GeometryReader { proxy in
                Color.clear.onAppear { found = place.map { (proxy[$0], proxy.size) } }
            }
        }
        _ = show(view.environment(model).environment(AudioPlayback()).environment(\.dynamicTypeSize, size))
        return found.map { (place: $0.0, row: $0.1) }
    }

    /// A team's fold is drawn, and so tapped, on every manager's row that lists its members: a working one's,
    /// after its words, and a settled one's, whose row is a single line. While choosing, on none.
    func testATeamsFoldIsDrawnOnEveryManagersRowButWhileChoosing() async throws {
        let model = await synced()
        let lead = try XCTUnwrap(model.listing.topics["t-lead"])
        var settled = lead
        settled.settled = WireSettled(at_ms: 1, why: .manual)
        for (name, topic) in [("working", lead), ("settled", settled)] {
            for size in [DynamicTypeSize.large, .accessibility3] {
                let fold = try XCTUnwrap(try fold(model, topic, size: size), "\(name) at \(size)")
                let area = TeamFoldButton.area(fold.place, in: fold.row)
                XCTAssertTrue(CGRect(origin: .zero, size: fold.row).insetBy(dx: -0.5, dy: -0.5).contains(area), "\(name) at \(size): \(area) in \(fold.row)")
                XCTAssertGreaterThanOrEqual(area.height, 44, "\(name) at \(size)")
                XCTAssertGreaterThanOrEqual(area.width, 44, "\(name) at \(size)")
                XCTAssertTrue(area.insetBy(dx: -0.5, dy: -0.5).contains(fold.place), "\(name) at \(size)")
            }
            XCTAssertNil(try fold(model, topic, choosing: true), "\(name), choosing")
        }
    }

    func testAFoldsTapAreaFollowsWhatIsDrawn() {
        let row = CGSize(width: 370, height: 60)
        // Before the row's git counts: over the team's words, not the counts.
        let words = TeamFoldButton.area(CGRect(x: 200, y: 38, width: 100, height: 16), in: row)
        XCTAssertEqual(words, CGRect(x: 192, y: 16, width: 116, height: 44))
        // A chevron alone at the row's end stays inside it.
        let mark = TeamFoldButton.area(CGRect(x: 361, y: 15, width: 9, height: 16), in: CGSize(width: 370, height: 46))
        XCTAssertEqual(mark, CGRect(x: 326, y: 1, width: 44, height: 44))
    }

    /// A heading's marks go beneath its name before they take the name's room, and always at the largest text.
    func testAProjectsMarksGoBeneathItsName() async throws {
        let model = await synced()
        let section = try XCTUnwrap(model.homeListing.tree(exited: true).sections.first { $0.title == "vendetta" })
        func height(_ width: CGFloat, _ size: DynamicTypeSize, need: FileNeed?) -> CGFloat {
            let header = ProjectHeader(section: section, summary: model.summaries["vendetta"], need: need)
            return show(header.environment(model).environment(\.dynamicTypeSize, size), width: width).height
        }
        let line = height(280, .large, need: .invalid)
        XCTAssertGreaterThan(height(150, .large, need: .invalid), line * 1.5, "no room for both")
        let bare = show(Text(section.title).font(Quiet.Fonts.heading).environment(\.dynamicTypeSize, .accessibility3), width: 280).height
        XCTAssertGreaterThan(height(280, .accessibility3, need: .invalid), bare * 1.5, "the largest text")
    }

    /// Folded, a heading also says how many work, the number only above one.
    func testAFoldedProjectSaysHowManyWork() async throws {
        let model = await synced()
        let section = TreeSection(id: "g", title: "vendetta", topics: [Topic(id: "t", title: "t", state: .running, group: "g")])
        func width(_ working: Int, folded: Bool) -> CGFloat {
            let summary = ProjectSummary(name: "vendetta", counts: [.init(state: .running, count: working)], exited: 0, chats: [])
            let host = UIHostingController(rootView: ProjectHeader(section: section, summary: summary, folded: folded).fixedSize().environment(model))
            return host.sizeThatFits(in: CGSize(width: 1000, height: 100)).width
        }
        XCTAssertEqual(width(3, folded: false), width(1, folded: false))
        XCTAssertGreaterThan(width(1, folded: true), width(1, folded: false) + 14)
        XCTAssertGreaterThan(width(3, folded: true), width(1, folded: true) + 3)
    }

    /// A schedule's row says its zone only where that zone's clock reads otherwise than the viewer's now.
    func testAScheduleOnAnotherClockSaysItsZone() throws {
        let zone = { TimeZone(identifier: $0)! }
        let winter = Date(timeIntervalSince1970: 1_798_000_000), summer = Date(timeIntervalSince1970: 1_782_000_000)
        XCTAssertFalse(ScheduleText.otherClock("Europe/Athens", now: winter, viewer: zone("Europe/Helsinki")))
        XCTAssertFalse(ScheduleText.otherClock("UTC", now: winter, viewer: zone("Europe/London")))
        XCTAssertTrue(ScheduleText.otherClock("UTC", now: summer, viewer: zone("Europe/London")))
        XCTAssertTrue(ScheduleText.otherClock("Nowhere/None", now: winter, viewer: zone("UTC")))
        var nightly = Schedule(id: "n", cron: "30 7 * * *", timezone: "Europe/Athens")
        nightly.description = "Daily at 07:30"
        XCTAssertEqual(ScheduleText.rule(nightly, now: winter, viewer: zone("Europe/Helsinki")), "Daily at 07:30")
        XCTAssertEqual(ScheduleText.rule(nightly, now: winter, viewer: zone("Europe/London")), "Daily at 07:30, Europe/Athens")
    }

    func testTheTabBarHasNoRuleAndNumbersThatRead() {
        let bar = Quiet.tabBar()
        XCTAssertEqual(bar.shadowColor ?? .clear, .clear)
        for item in [bar.stackedLayoutAppearance, bar.inlineLayoutAppearance, bar.compactInlineLayoutAppearance] {
            XCTAssertEqual(item.normal.badgeBackgroundColor, Quiet.askInkUI)
            XCTAssertEqual(item.selected.badgeBackgroundColor, Quiet.askInkUI)
        }
    }

    func testATonesFillAndItsInkAreApart() {
        XCTAssertEqual(UiTone.fill("ask"), Quiet.ask)
        XCTAssertEqual(UiTone.color("ask"), Quiet.askInk)
        XCTAssertEqual(UiTone.fill("alarm"), Quiet.alarm)
        XCTAssertEqual(UiTone.fill("ok"), Quiet.live)
        XCTAssertNil(UiTone.fill(nil))
    }

    /// Both voice views colour a phase alike, and tell waiting for the owner from hearing them.
    func testVoiceViewsShareTheirColours() {
        XCTAssertEqual(VoiceSound(VoiceCall.Phase.speaking).tone, VoiceSound(VoiceMode.Phase.speaking, heard: false).tone)
        XCTAssertEqual(VoiceSound(VoiceCall.Phase.listening).tone, VoiceSound(VoiceMode.Phase.listening, heard: false).tone)
        XCTAssertEqual(VoiceSound(VoiceCall.Phase.hearing).tone, VoiceSound(VoiceMode.Phase.listening, heard: true).tone)
        XCTAssertNotEqual(VoiceSound(VoiceCall.Phase.listening).tone, VoiceSound(VoiceCall.Phase.hearing).tone)
    }

    /// What reads on the accent is worked out when the accent changes, never as a view asks.
    func testWhatReadsOnTheAccentIsKept() {
        let store = AccentStore.shared
        let (context, match) = (store.context, store.matchProjects)
        defer { (store.context, store.matchProjects) = (context, match) }
        store.matchProjects = true
        store.context = nil
        KitCalls.counting = true
        defer { KitCalls.counting = false }
        let before = KitCalls.count
        store.context = 6
        XCTAssertGreaterThan(KitCalls.count, before, "a new project's colour")
        let changed = KitCalls.count
        for _ in 0..<10 { _ = Color.onApp }
        store.context = 6
        XCTAssertEqual(KitCalls.count, changed)
    }

    /// Switching the device between 12 and 24 hours widens the times' column at once.
    func testTheTimesColumnFollowsTheClock() {
        var twelve = false
        let clock = ClockHours { twelve }
        let narrow = clock.column
        twelve = true
        NotificationCenter.default.post(name: NSLocale.currentLocaleDidChangeNotification, object: nil)
        for _ in 0..<20 where !clock.twelve { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) }
        XCTAssertGreaterThan(clock.column, narrow)
    }
}
