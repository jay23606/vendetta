import Foundation

/// The calls into the kit made on the main thread while `counting`, counted
/// where every generated binding crosses into Rust (`makeRustCall` in
/// `KitFFI.swift`, as `scripts/kit.sh bindings` writes it). Tests count them
/// while views draw.
public enum KitCalls {
    nonisolated(unsafe) public static var counting = false
    nonisolated(unsafe) public private(set) static var count = 0

    @inline(__always) static func crossed() {
        guard counting, Thread.isMainThread else { return }
        count += 1
    }
}
