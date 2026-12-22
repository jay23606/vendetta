import Foundation

/// Spans of time in the kit's words ("3h", "Deletes in 2d", "20m"), as
/// clocks tick: the kit's stretches for each kind (`words::span_shapes`) are
/// asked once, and each tick fills one in Swift, asking the kit nothing.
public enum Spans {
    nonisolated(unsafe) private static var kept: SpanShapes?
    private static let lock = NSLock()

    static var shapes: SpanShapes {
        lock.withLock {
            if let kept { return kept }
            let shapes = wordsSpanShapes()
            kept = shapes
            return shapes
        }
    }

    /// `span` in the words of the stretch it falls in (`words::fill`): each
    /// unit the template names, the largest first, of what is left.
    public static func fill(_ shapes: [SpanShape], _ span: Int64) -> String {
        guard let shape = shapes.first(where: { span >= $0.fromMs && $0.untilMs.map { span < $0 } ?? true }) else { return "" }
        var rest = max(span, 0)
        var text = shape.template
        for (key, unit) in units where text.contains(key) {
            let whole = rest / unit
            rest -= whole * unit
            text = text.replacingOccurrences(of: key, with: String(whole))
        }
        return text
    }

    private static let units: [(String, Int64)] = [
        ("{w}", 604_800_000), ("{d}", 86_400_000), ("{h}", 3_600_000), ("{m}", 60_000), ("{s}", 1000),
    ]

    static func ms(_ date: Date) -> Int64 { Int64((date.timeIntervalSince1970 * 1000).rounded(.down)) }

    /// How long ago, briefly: "now", "5m", "3h", "2d", "1w"; nothing when the time is unknown.
    public static func ago(_ ms: Int64, now: Date = Date()) -> String {
        ms <= 0 ? "" : fill(shapes.ago, Self.ms(now) - ms)
    }

    public static func ago(_ date: Date, now: Date = Date()) -> String { ago(ms(date), now: now) }

    /// "Deletes in 2d", in minutes under an hour, "Deletes soon" once due.
    public static func deletesIn(_ deletesMs: Int64, now: Date = Date()) -> String {
        fill(shapes.deletesIn, deletesMs - ms(now))
    }

    /// "Status stale for 3h", from when its status was last reported.
    public static func staleFor(_ staleMs: Int64, now: Date = Date()) -> String {
        staleMs <= 0 ? fill(shapes.staleFor, 0) : fill(shapes.staleFor, ms(now) - staleMs)
    }

    /// How long something has run: "12s" in its first minute, then "20m", "1h 3m".
    public static func elapsed(_ seconds: TimeInterval) -> String {
        fill(shapes.elapsed, seconds > 0 ? Int64(seconds * 1000) : 0)
    }

    /// Background work keeping an ended turn running: "Background · 2 jobs · 12m",
    /// the time since the turn ended.
    public static func background(_ work: WireTopicBackground, now: Date = Date()) -> String {
        let heads = shapes.backgroundHeads
        let head = heads.isEmpty ? "" : heads[min(Int(work.jobs), heads.count - 1)].replacingOccurrences(of: "{n}", with: String(work.jobs))
        return work.since_ms > 0 ? head + " · " + fill(shapes.background, ms(now) - work.since_ms) : head
    }

    /// A chat's Stop control at `now`, from when its Stop was sent (`stop::stop_control`).
    public static func stop(_ stoppingMs: Int64?, now: Date = Date()) -> KitStopControl {
        let stop = shapes.stop
        guard let stoppingMs else { return stop.stop }
        let elapsed = max(ms(now) - stoppingMs, 0)
        if elapsed >= stop.forceAfterMs { return stop.force }
        let seconds = elapsed / 1000
        var stopping = stop.stopping
        stopping.label = stopping.label
            .replacingOccurrences(of: "{m}", with: String(seconds / 60))
            .replacingOccurrences(of: "{ss}", with: String(format: "%02d", Int(seconds % 60)))
        stopping.redrawInMs = 1000 - elapsed % 1000
        return stopping
    }

    /// Asks the kit for its shapes ahead of the first draw.
    public static func warm() { _ = shapes }
}
