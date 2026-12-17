import Foundation

/// How long the agent's running turn has taken, as the working line says it.
public enum Elapsed {
    /// "12s", "1m 20s", "1h 3m".
    public static func text(_ seconds: TimeInterval) -> String { elapsedText(seconds: seconds) }
}

extension ChatState {
    /// When a chat's running turn began, as the kit works it out over every
    /// message it holds: the worker's `started` (milliseconds) whenever it
    /// says; else the owner's prompt unless a final reply came after it, never
    /// after `seen`, when the app first saw the agent running; else `seen`.
    /// Worked out as the chat changes, never each time the elapsed time is drawn.
    public func turnStart(_ topic: String?, seen: Date, started: Int64? = nil) -> Date {
        let ms = engine.engine.turnStart(topic: topic, started: started, seenMs: Int64(seen.timeIntervalSince1970 * 1000))
        return Date(timeIntervalSince1970: TimeInterval(ms) / 1000)
    }
}
