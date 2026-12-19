import Foundation

/// Answers from the lock screen and the island: the buttons' intents run in
/// the app, which sends the same press a question card sends and answers
/// with the failure to show, or nil once it is answered.
public enum LiveAnswer {
    /// Set at launch: presses `data` on `message` in `topic`; the failure's words, or nil.
    @MainActor public static var handler: ((_ topic: String, _ message: String, _ data: String) async -> String?)?

    /// Runs the press once the app has its handler: a cold start by the intent
    /// installs it a moment after the intent begins.
    @MainActor public static func perform(topic: String, message: String, data: String) async -> String? {
        for _ in 0..<100 where handler == nil { try? await Task.sleep(nanoseconds: 100_000_000) }
        guard let handler else { return "Not sent: Vendetta did not start" }
        return await handler(topic, message, data)
    }
}
