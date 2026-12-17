import Foundation

/// The calls into the kit made on the main thread while `counting`, counted
/// where every generated binding crosses into Rust (`makeRustCall` in
/// `KitFFI.swift`, as `scripts/kit.sh bindings` writes it). Tests count them
/// while views draw.
public enum KitCalls {
    nonisolated(unsafe) public static var counting = false
    nonisolated(unsafe) public private(set) static var count = 0
    /// Where the latest counted calls came from, a few frames of each stack,
    /// so a test that expected none names them.
    nonisolated(unsafe) public private(set) static var callers: [String] = []

    @inline(__always) static func crossed() {
        guard counting, Thread.isMainThread else { return }
        count += 1
        callers.append(Thread.callStackSymbols.dropFirst(3).prefix(5).joined(separator: "\n"))
        if callers.count > 12 { callers.removeFirst() }
    }

    /// The calls counted since `count` was `before`, with where the latest came from.
    public static func since(_ before: Int) -> String {
        "\(count - before) calls; the latest from:\n" + callers.suffix(min(12, count - before)).joined(separator: "\n--\n")
    }
}
