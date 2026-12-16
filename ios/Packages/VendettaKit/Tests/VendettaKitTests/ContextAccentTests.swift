import Foundation
import XCTest
@testable import VendettaKit

/// Replays fixtures/kit/colors.json: project colours and accents as the kit
/// tunes them, which the web draws too.
final class ContextAccentTests: XCTestCase {
    func fixture() throws -> JSON {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../../../fixtures/kit/colors.json").standardized
        return try JSON.parse(String(contentsOf: url, encoding: .utf8))
    }

    func testColoursAndAccentsAreTheKits() throws {
        let cases = try fixture()
        for index in ProjectColor.all {
            for (dark, theme) in [(false, "light"), (true, "dark")] {
                XCTAssertEqual(ProjectColor.rgb(index, dark: dark).description, cases["project"][theme][Int(index)].string)
                let accent = ContextAccent.rgb(index, dark: dark)
                XCTAssertEqual(accent.description, cases["accent"][theme][Int(index)].string)
                XCTAssertEqual(ProjectColor.rgb(index + 12, dark: dark), ProjectColor.rgb(index, dark: dark))
            }
        }
    }

    func testForegroundIsTheBetterOfWhiteAndBlack() {
        XCTAssertEqual(ContextAccent.foreground(on: TermColor(r: 0x10, g: 0x30, b: 0x80)), TermColor(r: 255, g: 255, b: 255))
        XCTAssertEqual(ContextAccent.foreground(on: TermColor(r: 0xa0, g: 0xe0, b: 0x90)), TermColor(r: 0, g: 0, b: 0))
    }
}
