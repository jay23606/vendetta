import SwiftUI
import VendettaKit
import XCTest

@testable import Vendetta

/// The screens that list chats, with 600 of them: what one chat's change costs the model and the redraw.
@MainActor
final class ManyChatsTests: XCTestCase {
    private static let chats = 600, projects = 20

    private static func topic(_ index: Int, state: String = "idle", title: String? = nil) -> JSON {
        // The first two of each project's chats lead the rest.
        let lead = index % 40 < projects
        return [
            "id": .string("t\(index)"), "title": .string(title ?? "Agent \(index) on the checkout"), "state": .string(state),
            "group": .string("g\(index % projects)"), "master": .bool(index == 0), "manager": .bool(lead && index != 0), "read": "0",
            "managers": lead || index % 3 == 0 ? [] : [.string("t\(index % projects + 40)")],
            "created_ms": .number(1_700_000_000_000 + Double(index)), "muted": false, "reload_pending": false, "ephemeral": false, "kept": false,
        ]
    }

    private static func snapshot(_ chats: Int = chats) -> JSON {
        [
            "type": "snapshot", "epoch": "e1", "seq": 1000, "device": "d1",
            "features": ["personal_hub": true, "narration": false, "narration_rewrite": false, "voice_max_seconds": 900],
            "groups": .array((0..<projects).map { ["id": .string("g\($0)"), "name": .string("project-\($0)")] }),
            "topics": .array((0..<chats).map { topic($0, state: $0 % 7 == 0 ? "running" : "idle") }),
            "messages": [], "root_read": "0", "queues": [],
            "list": [
                "master": "t0",
                "sections": .array((0..<projects).map { project in
                    [
                        "id": .string("g\(project)"), "title": .string("project-\(project)"),
                        // One more than there are chats: the one that comes meanwhile.
                        "rows": .array((Array(stride(from: project, to: chats, by: projects)) + (chats < 81 && project == 1 ? [81] : [])).filter { $0 != 0 }.map {
                            ["topic": .string("t\($0)"), "depth": 0, "band": "live"]
                        }),
                    ]
                }),
            ],
        ]
    }

    private func model(_ chats: Int) -> AppModel {
        let base = FileManager.default.temporaryDirectory.appendingPathComponent("many-\(UUID().uuidString)")
        let model = AppModel(
            factory: MockServer(), keychain: MemoryCredentialStore(nil),
            persistence: StatePersistence(url: base.appendingPathComponent("state.json")),
            blobs: BlobCache(directory: base.appendingPathComponent("blobs"), kept: base.appendingPathComponent("kept")))
        model.change { $0.applying(Self.snapshot(chats)).changes }
        return model
    }

    /// The home list's order, its menu's Mark all as read and a card's last reply follow the chats, and hold
    /// still for what does not touch them.
    func testWhatScreensReadFollowsTheChats() {
        let model = model(45)
        var seq = 1000
        func send(_ event: JSON) {
            seq += 1
            guard case .object(var event) = event else { return }
            event["seq"] = .number(Double(seq))
            model.change { $0.applying(.object(event)).changes }
        }
        func say(_ topic: String, _ id: Int, _ text: String, more: [String: JSON] = [:]) {
            let message: [String: JSON] = [
                "id": .string(String(id)), "topic": .string(topic), "from": "agent", "ts": .number(1_800_000_000_000 + Double(id)),
                "kind": "text", "format": "plain", "text": .string(text),
            ]
            send(["type": "message", "message": .object(message.merging(more) { $1 })])
        }
        let feed = model.feed("t21"), layout = model.homeLayout
        XCTAssertNil(feed.lastReply)
        XCTAssertFalse(model.hasHomeUnreadChats)
        say("t21", 2001, "First")
        XCTAssertEqual(feed.lastReply, "First")
        XCTAssertTrue(model.hasHomeUnreadChats)
        say("t21", 2002, "All of it", more: ["responses": ["Weighing it", "Second"], "thinking": [0]])
        XCTAssertEqual(feed.lastReply, "Second")
        XCTAssertEqual(model.homeLayout, layout, "a message moves no row")
        send(["type": "topic", "topic": Self.topic(81)])
        XCTAssertNotEqual(model.homeLayout, layout, "a new chat does")
    }

    /// A screen left open lists a chat that comes meanwhile.
    func testOpenScreensListAChatThatComesMeanwhile() async throws {
        let screens: [(String, AnyView)] = [
            ("project", AnyView(NavigationStack { ProjectView(project: "project-1") })),
            ("search", AnyView(SearchSheet(query: "Zebra"))),
            ("add to manager", AnyView(ManagerPicker(members: ["t2"]) {})),
            ("managers", AnyView(ManagersSheet(topic: "t2"))),
            ("send to agent", AnyView(ForwardSheet(draft: "Hello"))),
            ("mentions", AnyView(MentionPicker(term: "Zebra") { _ in })),
        ]
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.lazy.compactMap { $0 as? UIWindowScene }.first)
        for (name, screen) in screens {
            let model = model(45)
            let window = UIWindow(windowScene: scene)
            window.rootViewController = UIHostingController(rootView: screen.environment(model).environment(AudioPlayback()))
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            func settle(until done: () -> Bool) async throws {
                for _ in 0..<150 where !done() {
                    window.layoutIfNeeded()
                    try await Task.sleep(for: .milliseconds(20))
                }
            }
            // Until it holds still.
            var (before, still) = (Self.length(window), 0)
            try await settle {
                let now = Self.length(window)
                still = now == before ? still + 1 : 0
                before = now
                return still == 15
            }
            let event: JSON = ["type": "topic", "seq": 1001, "topic": Self.topic(81, title: "Zebra")]
            model.change { $0.applying(event).changes }
            XCTAssertNotNil(model.listing.topics["t81"])
            try await settle { Self.length(window) != before }
            XCTAssertNotEqual(Self.length(window), before, name)
        }
    }

    /// How many rows a screen lists, or how tall they are where they are no list of UIKit's.
    private static func length(_ view: UIView) -> CGFloat {
        let own: CGFloat =
            if let list = view as? UICollectionView {
                CGFloat((0..<list.numberOfSections).reduce(0) { $0 + list.numberOfItems(inSection: $1) })
            } else if let list = view as? UIScrollView {
                list.contentSize.height
            } else {
                0
            }
        return view.subviews.reduce(own) { $0 + length($1) }
    }

    func testWhatAChatsChangeCostsEachScreen() async throws {
        let screens: [(String, AnyView)] = [
            ("home", AnyView(NavigationStack { TopicListView() })),
            ("project", AnyView(NavigationStack { ProjectView(project: "project-1") })),
            ("search", AnyView(SearchSheet(query: "agent"))),
            ("add to manager", AnyView(ManagerPicker(members: ["t61"]) {})),
            ("managers", AnyView(ManagersSheet(topic: "t61"))),
            ("send to agent", AnyView(ForwardSheet(draft: "Hello"))),
            ("mentions", AnyView(MentionPicker(term: "agent") { _ in })),
            ("new agent", AnyView(NewChatScreen())),
            ("new manager", AnyView(NewAgentSheet(manager: true))),
            ("task", AnyView(TaskEditor(target: .new(nil), zone: "UTC"))),
            ("schedule", AnyView(ScheduleEditor(original: nil))),
        ]
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.lazy.compactMap { $0 as? UIWindowScene }.first)
        var costs: [String] = []
        for (name, screen) in screens {
            // Each its own model, so a screen measured before redraws nothing.
            let model = model(Self.chats)
            XCTAssertEqual(model.listing.topics.count, Self.chats)
            let window = UIWindow(windowScene: scene)
            window.rootViewController = UIHostingController(rootView: screen.environment(model).environment(AudioPlayback()))
            window.makeKeyAndVisible()
            for _ in 0..<20 {
                window.layoutIfNeeded()
                try await Task.sleep(for: .milliseconds(50))
            }
            var seq = 1000.0
            // A chat of the project shown, then one of another project.
            for index in [21, 22] {
                var (changed, drawn): ([Double], [Double]) = ([], [])
                for round in 0..<30 {
                    seq += 1
                    let event: JSON = ["type": "topic", "seq": .number(seq), "topic": Self.topic(index, state: round % 2 == 0 ? "running" : "idle")]
                    let start = CACurrentMediaTime()
                    model.change { $0.applying(event).changes }
                    let between = CACurrentMediaTime()
                    window.layoutIfNeeded()
                    CATransaction.flush()
                    changed.append((between - start) * 1000)
                    drawn.append((CACurrentMediaTime() - between) * 1000)
                    try await Task.sleep(for: .milliseconds(20))
                }
                func median(_ all: [Double]) -> Double { all.sorted()[all.count / 2] }
                costs.append(String(
                    format: "benchmark %d chats, %@, t%d: change %.2f ms, redraw %.2f ms", Self.chats, name, index, median(changed), median(drawn)))
            }
            window.isHidden = true
            window.rootViewController = nil
        }
        let report = XCTAttachment(string: costs.joined(separator: "\n"))
        report.name = "many-chats"
        report.lifetime = .keepAlways
        add(report)
    }
}
