// Not in the simulator, whose App Intents lack what this needs.
#if canImport(AppIntents) && !targetEnvironment(simulator)
import AppIntents
import LiveActivity

/// A command mode Live Activity button: Mute, Repeat, or End. Built into
/// both the widget extension, which draws the buttons, and the app, where
/// iOS runs it, even from the lock screen.
struct CommandLineIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Command mode"
    static let isDiscoverable = false

    @Parameter(title: "Action") var action: String

    init() {}

    init(_ action: LiveCommand.Action) {
        self.action = action.rawValue
    }

    @MainActor
    func perform() async throws -> some IntentResult {
        if let action = LiveCommand.Action(rawValue: action) { LiveCommand.handler?(action) }
        return .result()
    }
}

/// A question's answer, pressed from the lock screen or the island: the same
/// press a question card sends. It runs in the app; a failure shows on the
/// activity.
struct AnswerLineIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Answer"
    static let isDiscoverable = false

    @Parameter(title: "Chat") var topic: String
    @Parameter(title: "Message") var message: String
    @Parameter(title: "Answer") var data: String

    init() {}

    init(_ ask: LiveContent.Ask, _ option: LiveContent.Option) {
        topic = ask.topic
        message = ask.message
        data = option.data
    }

    @MainActor
    func perform() async throws -> some IntentResult {
        _ = await LiveAnswer.perform(topic: topic, message: message, data: data)
        return .result()
    }
}

/// An approval's Allow or Deny: the device authenticates (Face ID) before it runs.
struct ApprovalLineIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Answer approval"
    static let isDiscoverable = false
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresLocalDeviceAuthentication

    @Parameter(title: "Chat") var topic: String
    @Parameter(title: "Message") var message: String
    @Parameter(title: "Answer") var data: String

    init() {}

    init(_ ask: LiveContent.Ask, _ option: LiveContent.Option) {
        topic = ask.topic
        message = ask.message
        data = option.data
    }

    @MainActor
    func perform() async throws -> some IntentResult {
        _ = await LiveAnswer.perform(topic: topic, message: message, data: data)
        return .result()
    }
}
#endif
