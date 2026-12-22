import SwiftUI
import VendettaKit
import XCTest

@testable import Vendetta

/// The screens that list chats, with 600 of them: what one chat's change costs the model and the redraw.
@MainActor
final class ManyChatsTests: XCTestCase {
    private static let chats = 600, projects = 20

    private static func topic(_ index: Int, state: String = "idle") -> JSON {
        // The first two of each project's chats lead the rest.
        let lead = index % 40 < projects
        return [
            "id": .string("t\(index)"), "title": .string("Agent \(index) on the checkout"), "state": .string(state),
            "group": .string("g\(index % projects)"), "master": .bool(index == 0), "manager": .bool(lead && index != 0), "read": "0",
            "managers": lead || index % 3 == 0 ? [] : [.string("t\(index % projects + 40)")],
            "created_ms": .number(1_700_000_000_000 + Double(index)), "muted": false, "reload_pending": false, "ephemeral": false, "kept": false,
        ]
    }

    private static var snapshot: JSON {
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
                        "rows": .array(stride(from: project, to: chats, by: projects).filter { $0 != 0 }.map {
                            ["topic": .string("t\($0)"), "depth": 0, "band": "live"]
                        }),
                    ]
                }),
            ],
        ]
    }

    func testWhatAChatsChangeCostsEachScreen() async throws {
        let base = FileManager.default.temporaryDirectory.appendingPathComponent("many-\(UUID().uuidString)")
        let model = AppModel(
            factory: MockServer(), keychain: MemoryCredentialStore(nil),
            persistence: StatePersistence(url: base.appendingPathComponent("state.json")),
            blobs: BlobCache(directory: base.appendingPathComponent("blobs"), kept: base.appendingPathComponent("kept")))
        model.change { $0.applying(Self.snapshot).changes }
        XCTAssertEqual(model.listing.topics.count, Self.chats)
        let screens: [(String, AnyView)] = [
            ("home", AnyView(NavigationStack { TopicListView() })),
            ("project", AnyView(NavigationStack { ProjectView(project: "project-1") })),
            ("search", AnyView(SearchSheet(query: "agent"))),
            ("add to manager", AnyView(ManagerPicker(members: ["t61"]) {})),
            ("managers", AnyView(ManagersSheet(topic: "t61"))),
            ("send to agent", AnyView(ForwardSheet(draft: "Hello"))),
            ("new agent", AnyView(NewChatScreen())),
            ("new manager", AnyView(NewAgentSheet(manager: true))),
            ("task", AnyView(TaskEditor(target: .new(nil), zone: "UTC"))),
            ("schedule", AnyView(ScheduleEditor(original: nil))),
        ]
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.lazy.compactMap { $0 as? UIWindowScene }.first)
        var seq = 1000.0
        for (name, screen) in screens {
            let window = UIWindow(windowScene: scene)
            window.rootViewController = UIHostingController(rootView: screen.environment(model).environment(AudioPlayback()))
            window.makeKeyAndVisible()
            for _ in 0..<10 {
                window.layoutIfNeeded()
                try await Task.sleep(for: .milliseconds(50))
            }
            var (changed, drawn): ([Double], [Double]) = ([], [])
            for round in 0..<30 {
                seq += 1
                let event: JSON = ["type": "topic", "seq": .number(seq), "topic": Self.topic(21, state: round % 2 == 0 ? "running" : "idle")]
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
            print(String(format: "benchmark %d chats, %@: change %.2f ms, redraw %.2f ms", Self.chats, name, median(changed), median(drawn)))
            window.isHidden = true
        }
    }
}
