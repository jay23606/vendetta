import Foundation
import XCTest

/// The runner's speed, for tests/perf/nightly.py to scale the kit's other
/// benchmarks by: work of the kinds they do (hashing, sorting, strings,
/// closures, copies of structs, JSON through Foundation), in the same build,
/// without any of the kit's code, so no change to the kit moves it. Change it
/// only with the baseline's `kit.calibration`.
final class CalibrationBenchmarkTests: XCTestCase {
    struct Row: Codable, Equatable {
        var id: String
        var title: String
        var ts: Int64
        var tags: [String]
        var done: Bool
    }

    func testBenchmarkCalibration() throws {
        guard ProcessInfo.processInfo.environment["VENDETTA_BENCHMARK"] != nil else {
            throw XCTSkip("set VENDETTA_BENCHMARK=1 to calibrate")
        }
        var seed: UInt64 = 7
        func next() -> Int {
            seed = seed &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
            return Int(seed >> 33)
        }
        let words = ["deploy", "cache", "tests", "release", "checkout", "schema", "worker", "queue", "café", "→"]
        // Each part takes a few ms on a laptop, so no one kind of work outweighs the rest.
        let rows = (0..<2_000).map { i in
            Row(id: "r\(i)", title: (0..<8).map { _ in words[next() % words.count] }.joined(separator: " "),
                ts: Int64(next()), tags: (0..<3).map { _ in words[next() % words.count] }, done: i % 3 == 0)
        }
        let data = try JSONEncoder().encode(rows)
        let parts: [(String, () -> Void)] = [
            ("hash", {
                for _ in 0..<4 {
                    var table: [String: Int] = [:]
                    for (i, row) in rows.enumerated() { table[row.id + row.tags[0]] = i }
                    var hits = 0
                    for row in rows where table[row.id + row.tags[0]] != nil { hits += 1 }
                    precondition(hits == rows.count)
                }
            }),
            ("sort", { _ = rows.sorted { ($0.ts, $0.id) < ($1.ts, $1.id) }.map(\.id) }),
            ("strings", {
                var length = 0
                for row in rows.prefix(600) {
                    let line = row.title.uppercased() + " " + row.tags.joined(separator: ",")
                    length += line.split(separator: " ").filter { $0.contains("E") }.count
                }
                precondition(length > 0)
            }),
            ("copies", {
                for _ in 0..<40 {
                    var copy = rows
                    for i in copy.indices where copy[i].done { copy[i].title += "!" }
                    precondition(copy != rows)
                }
            }),
            ("json", { _ = try! JSONDecoder().decode([Row].self, from: data) }),
        ]
        let clock = ContinuousClock()
        var total = 0.0
        for (label, body) in parts {
            body()
            var best = Duration.seconds(1000)
            for _ in 0..<5 {
                let start = clock.now
                body()
                best = min(best, clock.now - start)
            }
            let ms = Double(best.components.attoseconds) / 1e15 + Double(best.components.seconds) * 1000
            print(String(format: "calibration %@: %.3f ms", label, ms))
            total += ms
        }
        print(String(format: "benchmark calibration: %.3f ms", total))
    }
}
