import Foundation
import VendettaKit

#if DEBUG

/// The mock's live edits (`-UITestLiveDiffs` or MUX_LIVE_DIFFS), off otherwise so the other
/// fixtures stay as they are: the working turn in Run's chat names its edits, as the server does
/// (docs/app-protocol.md, "Live edits"), and the mock notes what a client asks of it.
enum MockLiveDiffs {
    /// Tests turn the mock's live edits on without a launch argument.
    nonisolated(unsafe) static var testing = false
    /// The `live_diffs` a hello carried (nil: it said nothing), and each `live_diffs` request's `on`.
    nonisolated(unsafe) static var hellos: [Bool?] = []
    nonisolated(unsafe) static var requests: [Bool] = []

    static var on: Bool {
        testing || ProcessInfo.processInfo.arguments.contains("-UITestLiveDiffs")
            || ProcessInfo.processInfo.environment["MUX_LIVE_DIFFS"] != nil
    }

    static let mark = String(Character(Unicode.Scalar(0xFDD1)!))

    /// The turn's responses with the key marks of its tool lines.
    static func responses(_ responses: [JSON]) -> [JSON] {
        guard on else { return responses }
        return responses.map { response in
            guard let text = response.string else { return response }
            return .string(
                text.replacingOccurrences(
                    of: "⏺ Edit(src/scheduler/retry.rs)", with: "⏺ Edit(src/scheduler/attempt.rs)\(mark)ka1\(mark)\n\n⏺ Write(src/scheduler/lease.rs)\(mark)kb2\(mark)"))
        }
    }

    static var fields: [String: JSON] {
        guard on else { return [:] }
        return ["edits": edits, "edits_link": "vendetta://page/diff/work-9"]
    }

    static let edits: JSON = [
        [
            "key": "ka1", "status": "applied",
            "files": [
                [
                    "path": "src/scheduler/attempt.rs", "added": 3, "removed": 2,
                    "lines": [
                        "@ fn retry",
                        " fn retry(lease: &Lease) -> Result<()> {",
                        "-    lease.rearm();",
                        "-    attempt().await",
                        "+    let result = attempt().await;",
                        "+    lease.rearm();",
                        "+    result",
                        " }",
                    ],
                ]
            ],
        ],
        [
            "key": "kb2", "status": "pending",
            "files": [
                [
                    "path": "src/scheduler/lease.rs", "added": 60, "removed": 0, "new_file": true, "truncated": true,
                    "lines": ["+pub struct Lease {", "+    timer: Timer,", "+}", "+", "+impl Lease {", "+    pub fn rearm(&self) {}", "+}"],
                ]
            ],
        ],
    ]

    /// Notes a hello's preference and a `live_diffs` request.
    static func note(_ frame: JSON) {
        switch frame["type"].string {
        case "hello": hellos.append(frame["live_diffs"].bool)
        case "live_diffs": requests.append(frame["on"].bool ?? true)
        default: break
        }
    }
}

#endif
