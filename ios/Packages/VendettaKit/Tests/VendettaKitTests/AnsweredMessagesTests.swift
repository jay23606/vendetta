import XCTest

@testable import VendettaKit

final class AnsweredMessagesTests: XCTestCase {
    func edit(_ id: String, _ fields: [String: JSON]) -> JSON {
        var message: [String: JSON] = ["id": .string(id)]
        message.merge(fields) { $1 }
        return ["type": "edit", "message": .object(message)]
    }

    func testAnEditThatClosedTheCardCounts() {
        var answered = AnsweredMessages()
        let button: JSON = ["text": "Allow", "data": "a"]
        answered.note([
            edit("a", ["buttons": []]),
            edit("b", ["buttons": [[button]], "question": ["resolved": true]]),
            edit("c", ["buttons": [[button]], "approval": ["decision": "allowed"]]),
            edit("d", ["buttons": [[button]]]),
            ["type": "buttons_cleared", "id": "e"],
        ])
        XCTAssertEqual(["a", "b", "c", "d", "e"].map(answered.contains), [true, true, true, false, true])
    }

    func testTheOldestGoFirstAndTheNewestStays() {
        var answered = AnsweredMessages()
        for number in 0...AnsweredMessages.capacity { answered.insert("m\(number)") }
        XCTAssertFalse(answered.contains("m0"))
        XCTAssertTrue(answered.contains("m1"))
        XCTAssertTrue(answered.contains("m\(AnsweredMessages.capacity)"))
        answered.insert("m1")
        answered.insert("m\(AnsweredMessages.capacity + 1)")
        XCTAssertFalse(answered.contains("m1"), "a repeat does not renew it: it was next to go")
        XCTAssertTrue(answered.contains("m2"))
    }
}
