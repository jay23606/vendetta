import LiveActivity
import VendettaKit
import XCTest

@testable import Vendetta

/// The status Live Activity's first content counts what the server's does, and a read or an answer removes
/// the notifications it makes stale.
final class NoticeConsistencyTests: XCTestCase {
    /// As the server counts it (`plugins/app/src/app/live.rs`): a muted agent too, but not a muted one out of
    /// usage, nor a chat put away; a tap opens the longest wait.
    @MainActor func testTheStatusActivityCountsWhatWaitsAndOpensTheLongestWait() {
        let now = Date(timeIntervalSince1970: 1000)
        func chat(_ id: String, _ state: AgentState, muted: Bool = false, change: (inout Topic) -> Void = { _ in }) -> Topic {
            var topic = Topic(id: id, title: id, state: state, group: "g", muted: muted)
            change(&topic)
            return topic
        }
        let since: [String: Int64] = ["asks": 500, "approval": 300, "limited": 100, "runs": 700, "muted-runs": 800]
        func status(_ topics: [Topic]) -> LiveContent { LiveActivities.status(topics, now: now) { since[$0.id] ?? 0 } }
        let working = [chat("runs", .running), chat("muted-runs", .running, muted: true), chat("done", .exited)]
        let waiting = [
            chat("asks", .question, muted: true), chat("approval", .approval), chat("limited", .limited),
            chat("muted-limited", .limited, muted: true),
            chat("snoozed", .question) { $0.snoozedUntilMs = 1_000_001 },
            chat("settled", .approval) { $0.settled = WireSettled(at_ms: 1, why: .manual) },
        ]
        let all = status(working + waiting)
        XCTAssertEqual(all.summary, LiveContent.Summary(needs: 3, working: 2, approvals: 1, limited: 1))
        XCTAssertEqual(all.title, "3 need you")
        XCTAssertEqual(all.topic, "approval")
        let limited = status(working + [waiting[2]])
        XCTAssertEqual(LiveFleet(limited.summary).state, .limited)
        XCTAssertEqual(limited.topic, "limited")
        XCTAssertEqual(status(working).topic, "muted-runs", "the one active last")
        XCTAssertEqual(status([chat("woken", .question) { $0.snoozedUntilMs = 1_000_000 }]).summary?.needs, 1)
    }

    func testClearsRemoveAChatsNoticesUpToItsReadAndAnAnsweredQuestions() {
        let reply: [AnyHashable: Any] = ["topic": "t1", "message": "100"]
        let later: [AnyHashable: Any] = ["topic": "t1", "message": "200"]
        let other: [AnyHashable: Any] = ["topic": "t2", "message": "100"]
        let root: [AnyHashable: Any] = ["message": "100"]
        let read = DeliveredNotices.Clear(topic: "t1", upto: "150")
        XCTAssertTrue(DeliveredNotices.matches(reply, read))
        XCTAssertFalse(DeliveredNotices.matches(later, read))
        XCTAssertFalse(DeliveredNotices.matches(other, read))
        XCTAssertFalse(DeliveredNotices.matches(root, read))
        XCTAssertTrue(DeliveredNotices.matches(root, .init(topic: nil, upto: "150")))
        let answered = DeliveredNotices.Clear(topic: "t1", message: "200")
        XCTAssertTrue(DeliveredNotices.matches(later, answered))
        XCTAssertFalse(DeliveredNotices.matches(reply, answered))
        XCTAssertEqual(
            DeliveredNotices.parse([["topic": "t1", "upto": "150"], ["topic": "t1", "message": "200"]]),
            [read, answered])
    }
}
