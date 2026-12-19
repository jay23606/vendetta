import Foundation

#if canImport(ActivityKit) && os(iOS)
    import ActivityKit
#endif

/// Answers from the lock screen and the island: the buttons' intents run in
/// the app, which sends the same press a question card sends and answers
/// with the failure to show, or nil once it is answered.
public enum LiveAnswer {
    /// Set at launch: presses `data` on `message` in `topic`; the failure's words, or nil.
    @MainActor public static var handler: ((_ topic: String, _ message: String, _ data: String) async -> String?)?

    /// Runs the press once the app has its handler, and puts any failure on the
    /// status activity before returning: iOS may suspend the app right after.
    @MainActor public static func perform(topic: String, message: String, data: String) async -> String? {
        for _ in 0..<100 where handler == nil { try? await Task.sleep(nanoseconds: 100_000_000) }
        let failure: String?
        if let handler {
            failure = await handler(topic, message, data)
        } else {
            failure = "Not sent: Vendetta did not start"
        }
        if let failure { await show(failure) }
        return failure
    }

    /// The failure on the status activity, until the server's next update.
    @MainActor public static func show(_ text: String) async {
        #if canImport(ActivityKit) && os(iOS)
            for activity in Activity<VendettaActivity>.activities
            where activity.attributes.kind == .status && activity.activityState == .active {
                var state = activity.content.state
                state.failure = String(text.prefix(60))
                let content = ActivityContent(state: state, staleDate: activity.content.staleDate, relevanceScore: 50)
                await activity.update(content)
            }
        #endif
    }
}
