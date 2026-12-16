import XCTest

@testable import VendettaKit

final class PushTargetTests: XCTestCase {
    private let topics: ChatState = {
        func keyed(_ id: String, _ title: String, _ key: String?) -> JSON {
            guard case .object(var object) = topic(id, title, "idle") else { return .null }
            if let key { object["fleet_key"] = .string(key) }
            return .object(object)
        }
        var state = ChatState()
        _ = state.apply([
            "type": "snapshot", "epoch": "e1", "seq": 1, "device": "d1",
            "features": ["personal_hub": false, "narration": false, "narration_rewrite": false, "voice_max_seconds": 900],
            "groups": [],
            "topics": [keyed("t-worker-7", "Fix", "k-fix"), keyed("t-worker-9", "Coach", "k-coach"), keyed("t-solo", "Solo", nil)],
            "messages": [], "root_read": "0", "queues": [],
        ])
        return state
    }()

    func testTheFleetKeyFindsTheChatWhateverItsIdHere() {
        // The coordinator pushed with its own id; this device is on a worker.
        let push = PushTarget(["topic": "t-coord-3", "fleet_key": "k-coach", "message": "1"])
        XCTAssertEqual(push.resolve(in: topics), .open("t-worker-9"))
        // Its id here names another chat: the key wins.
        XCTAssertEqual(PushTarget(topic: "t-worker-7", fleetKey: "k-coach").resolve(in: topics), .open("t-worker-9"))
    }

    func testAnIdOpensItsChatWhenNoKeySaysOtherwise() {
        XCTAssertEqual(PushTarget(topic: "t-worker-7", fleetKey: nil).resolve(in: topics), .open("t-worker-7"))
        XCTAssertEqual(PushTarget(topic: "t-solo", fleetKey: "k-solo").resolve(in: topics), .open("t-solo"))
    }

    func testAChatNotListedYetWaits() {
        XCTAssertEqual(PushTarget(topic: "t-new", fleetKey: "k-new").resolve(in: topics), .wait)
        XCTAssertEqual(PushTarget(topic: "t-new", fleetKey: nil).resolve(in: topics), .wait)
        // Same id, another conversation.
        XCTAssertEqual(PushTarget(topic: "t-worker-7", fleetKey: "k-new").resolve(in: topics), .wait)
    }

    func testARootPushOpensTheRootChat() {
        XCTAssertEqual(PushTarget(["aps": ["alert": ["title": "Master"]], "message": "2"]).resolve(in: topics), .open(nil))
    }
}
