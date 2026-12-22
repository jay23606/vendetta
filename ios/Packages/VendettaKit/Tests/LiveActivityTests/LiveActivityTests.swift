import Foundation
import XCTest

@testable import LiveActivity

/// Replays fixtures/kit/live.json: every content the kit accepts decodes with
/// plain `Codable`, as ActivityKit decodes a push's `content-state`, and
/// encodes back to the same JSON. Codable ignores unknown keys, so of the
/// kit's refusals only wrong shapes fail here; the server refuses the rest.
final class LiveActivityTests: XCTestCase {
    private func fixture() throws -> [String: Any] {
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .appendingPathComponent("../../../../../fixtures/kit/live.json").standardized
        return try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as! [String: Any]
    }

    func testKitContentsDecodeAndEncodeUnchanged() throws {
        let valid = try fixture()["valid"] as! [[String: Any]]
        XCTAssertFalse(valid.isEmpty)
        for case_ in valid {
            let json = try JSONSerialization.data(withJSONObject: case_["content"]!)
            let content = try JSONDecoder().decode(LiveContent.self, from: json)
            let back = try JSONSerialization.jsonObject(with: JSONEncoder().encode(content)) as! NSDictionary
            XCTAssertEqual(back, case_["content"] as! NSDictionary, "\(case_["name"]!)")
        }
    }

    func testWrongShapesFailToDecode() {
        for json in [#"{"subtitle":"no title"}"#, #"{"title":"x","progress":{"value":"3"}}"#, #"{"title":"x","timer":{"ends":"soon"}}"#] {
            XCTAssertThrowsError(try JSONDecoder().decode(LiveContent.self, from: Data(json.utf8)), json)
        }
    }

    func testUnknownTonesAndKeysStillDecode() throws {
        let content = try JSONDecoder().decode(
            LiveContent.self, from: Data(#"{"title":"x","tone":"sparkle","status":{"text":"Rest","tone":"new"},"later":1}"#.utf8))
        XCTAssertEqual(content.tone, "sparkle")
        XCTAssertEqual(content.status?.tone, "new")
    }

    func testAttributesAreTheServersShape() throws {
        let attributes = try JSONDecoder().decode(LiveAttributes.self, from: Data(#"{"kind":"agent","key":"agent.conv-1.1800000000000"}"#.utf8))
        XCTAssertEqual(attributes, LiveAttributes(kind: .agent, key: "agent.conv-1.1800000000000"))
    }

    func testSourceDecodesAndEncodesWhenSet() throws {
        let content = try JSONDecoder().decode(
            LiveContent.self, from: Data(#"{"title":"Bracket print","source":"bambu-watch-p1p"}"#.utf8))
        XCTAssertEqual(content.source, "bambu-watch-p1p")
        XCTAssertNil(content.link)
        let bare = try JSONSerialization.jsonObject(with: JSONEncoder().encode(LiveContent(title: "x"))) as! [String: Any]
        XCTAssertNil(bare["source"])
    }

    func testLinksAndProgress() {
        XCTAssertEqual(LiveContent(title: "x", topic: "t-1").link?.absoluteString, "vendetta://topic/t-1")
        XCTAssertNil(LiveContent(title: "x").link)
        XCTAssertEqual(LiveContent.Progress(value: 3, total: 5).fraction, 0.6, accuracy: 1e-9)
    }

    func testUsageTurnsAmberAtEightyAndRedAtNinetyFive() throws {
        let content = try JSONDecoder().decode(
            LiveContent.self,
            from: Data(#"{"title":"x","usage":[{"name":"Claude","used":79,"window":"week","resets":1800000000000},{"name":"OpenAI","used":95,"window":"5h"}]}"#.utf8))
        let usage = try XCTUnwrap(content.usage)
        XCTAssertEqual(usage.map(\.tone), ["bar", "alarm"])
        XCTAssertEqual(usage.map(\.critical), [false, true])
        XCTAssertEqual(usage[0].resets, 1_800_000_000_000)
        let at = { LiveContent.Usage(name: "Claude", used: $0, window: "week") }
        XCTAssertEqual([80, 94].map { at($0).tone }, ["ask", "ask"])
        XCTAssertEqual([79, 80].map { at($0).high }, [false, true])
    }

    func testTheFleetLeadsWithWhoNeedsTheOwner() {
        let busy = LiveFleet(.init(needs: 3, working: 12))
        XCTAssertEqual(busy.headline, "3 need you")
        XCTAssertEqual(busy.aside, "12 working")
        XCTAssertEqual(busy.state, .question)
        XCTAssertEqual(busy.count, 3)
        XCTAssertEqual(LiveFleet(.init(needs: 2, working: 0, approvals: 1)).state, .approval)
        // The usage icon only while nobody asks.
        XCTAssertEqual(LiveFleet(.init(needs: 2, working: 1, limited: 2)).state, .limited)
        XCTAssertEqual(LiveFleet(.init(needs: 2, working: 1, limited: 1)).state, .question)
        XCTAssertEqual(LiveFleet(.init(needs: 2, working: 1, approvals: 1, limited: 1)).state, .approval)
        XCTAssertNil(LiveFleet(.init(needs: 1, working: 0)).aside)
        XCTAssertEqual(LiveFleet(.init(needs: 1, working: 0)).headline, "1 needs you")
        let working = LiveFleet(.init(needs: 0, working: 4))
        XCTAssertEqual(working.headline, "4 working")
        XCTAssertEqual(working.state, .working)
        XCTAssertNil(working.aside)
        let quiet = LiveFleet(nil)
        XCTAssertEqual(quiet.headline, "Nothing running")
        XCTAssertEqual(quiet.state, .quiet)
        XCTAssertNil(quiet.count)
    }

    func testTextShortensAtAWord() {
        XCTAssertEqual(
            LiveWords.candidates("Move the checkout, now"),
            ["Move the checkout, now", "Move the checkout…", "Move the…", "Move…"])
        XCTAssertEqual(LiveWords.candidates("infra-tools"), ["infra-tools", "infra…"])
        // One the server already shortened gets no second ellipsis.
        XCTAssertEqual(LiveWords.candidates("Move the…"), ["Move the…", "Move…"])
        XCTAssertEqual(LiveWords.candidates("one"), ["one"])
    }

    func testAsksDecodeWithTheirAnswersAndLinkTheirChat() throws {
        let content = try JSONDecoder().decode(
            LiveContent.self,
            from: Data(
                #"{"title":"x","asks":[{"kind":"approval","topic":"t 1","message":"m2","agent":"Checkout","host":"forge","options":[{"label":"Allow","data":"a:allow"}]}],"failure":"Not sent"}"#
                    .utf8))
        let ask = try XCTUnwrap(content.asks?.first)
        XCTAssertTrue(ask.approval)
        XCTAssertEqual(ask.host, "forge")
        XCTAssertEqual(ask.options?.first?.data, "a:allow")
        XCTAssertEqual(ask.answers, [], "without its text it offers no answer")
        XCTAssertEqual(ask.link?.absoluteString, "vendetta://topic/t%201")
        XCTAssertEqual(content.failure, "Not sent")
    }

    /// An answer stands only beside the words it answers, an approval's beside all of them.
    func testAnswersComeOnlyWithTheirWords() {
        func answers(_ kind: String, _ text: String?) -> Int {
            LiveContent.Ask(kind: kind, topic: "t", message: "m", agent: "A", text: text, options: [.init(label: "One", data: "d")]).answers.count
        }
        XCTAssertEqual(["git push", "git push origin…", "", nil].map { answers("approval", $0) }, [1, 0, 0, 0])
        XCTAssertEqual(["Which one?", "Which of the…", nil].map { answers("question", $0) }, [1, 1, 0])
    }

    func testAWaitSaysSinceWhen() throws {
        let zone = try XCTUnwrap(TimeZone(identifier: "Europe/Berlin"))
        let now = Date(timeIntervalSince1970: 1_797_928_200)  // Tue 22 Dec 2026, 09:30
        func words(_ hours: Double, _ locale: String = "en_GB") -> String {
            LiveSince.words(Int64((now.timeIntervalSince1970 - hours * 3600) * 1000), now: now, locale: Locale(identifier: locale), zone: zone)
        }
        XCTAssertEqual(words(0.5), "since 09:00")
        XCTAssertEqual(words(0.5, "en_US").replacingOccurrences(of: "\u{202F}", with: " "), "since 9:00 AM")
        XCTAssertEqual(words(10), "since Mon")
        XCTAssertEqual(words(24 * 8), "since 14 Dec")
    }

    @MainActor func testAnAnswerWaitsForTheAppsHandlerAndReturnsItsFailure() async {
        LiveAnswer.handler = { topic, message, data in "\(topic)/\(message)/\(data)" }
        let failure = await LiveAnswer.perform(topic: "t", message: "m", data: "d")
        XCTAssertEqual(failure, "t/m/d")
        LiveAnswer.handler = nil
    }

    /// An answer that didn't go through is said however little room there is; Allow stands only by all it allows,
    /// and no answer without a word of what it answers.
    func testEveryLayoutOfOneAgentSaysAnAnswerFailed() {
        for approval in [true, false] {
            let ask = LiveContent.Ask(
                kind: approval ? "approval" : "question", topic: "t", message: "m", agent: "Checkout", host: "desk", text: "Wants to run make",
                since: 0, options: [.init(label: "Allow", data: "a")])
            for high in [true, false] {
                let failed = LiveSingleLayout.all(ask, failed: true, high: high)
                XCTAssertTrue(failed.allSatisfy(\.foot))
                XCTAssertEqual(failed.last?.words, LiveAskWords.none)
                let fine = LiveSingleLayout.all(ask, failed: false, high: high)
                XCTAssertEqual(fine.last, .init(words: .cut(1), foot: false))
                for layout in failed + fine where layout.words != .whole {
                    XCTAssertEqual(layout.words.answers(ask).isEmpty, approval || layout.words == .none)
                }
            }
        }
    }
}
