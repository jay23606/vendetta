import SwiftUI
import VendettaKit

/// What a chat's agent records about its model, effort and context window, read
/// as its `Moment` changes: the composer's chips and context ring read it, never
/// the chat's rows.
@MainActor
@Observable
final class ChatFacts {
    private(set) var info: AgentInfo?
    private var reading: Task<Void, Never>?
    private var readingTopic: String?
    private var shownTopic: String?
    /// Asked again while the read was out, whose answer may be older than what asked.
    private var again = false

    /// When to read: as the chat opens, its agent's start finishes and its turns begin and end, and
    /// with each new message while no model is known, as a new agent records its own only once it answers.
    struct Moment: Equatable {
        var topic: String?
        var starting: Bool
        var running: Bool
        var latest: String?
    }

    func moment(topic: String?, starting: Bool, running: Bool, latest: String?) -> Moment {
        Moment(topic: topic, starting: starting, running: running, latest: modelName == nil ? latest : nil)
    }

    /// The model's short name, `Opus 5.5`.
    var modelName: String? { info?.model?.name ?? info?.model?.id }
    var effort: String? { info?.model?.effort }
    /// The share of the context window in use, 0...1.
    var context: Double? { info?.context?.fraction }

    /// Reads the figures unless this chat's read is out; a read of another chat is dropped. A failed
    /// read keeps what was known; another chat's figures never stand for this one.
    func read(_ model: AppModel, topic: String?) {
        guard let topic else { return }
        if reading != nil, readingTopic == topic {
            again = true
            return
        }
        again = false
        reading?.cancel()
        if shownTopic != topic { info = nil }
        readingTopic = topic
        reading = Task {
            let result = await model.agentInfo(topic: topic)
            guard !Task.isCancelled, readingTopic == topic else { return }
            if case .success(let value) = result, value.supported != false {
                info = value
                shownTopic = topic
            }
            reading = nil
            if again { read(model, topic: topic) }
        }
    }
}

/// What the agent runs with, in the message box: "Opus 5.5 · xhigh · bypass". How full its context is
/// takes the permission mode's place once that is much. A tap opens its info sheet, where they change.
struct ComposerSettings: View {
    let facts: ChatFacts
    /// The agent's permission mode as its harness names it.
    var mode: String?
    var open: () -> Void

    /// The permission mode in words, from the kit: the default one reads as nothing. Each name crosses
    /// once, so drawing never calls the kit.
    @MainActor private static var worded: [String: String?] = [:]

    @MainActor static func words(_ mode: String?) -> String? {
        guard let mode, !mode.isEmpty else { return nil }
        if let known = worded[mode] { return known }
        let label = permissionModeLabel(mode: mode)
        worded[mode] = .some(label)
        return label
    }

    /// The kit's words for how full a context is, asked once a percent: none until it is much.
    @MainActor private static var contexts: [Int: String?] = [:]

    @MainActor static func words(context: Double?) -> String? {
        guard let context else { return nil }
        let percent = UsageBand.percent(context)
        if let known = contexts[percent] { return known }
        let words = contextWords(percent: UInt32(max(0, percent)))
        contexts[percent] = .some(words)
        return words
    }

    var body: some View {
        if let name = facts.modelName {
            let context = Self.words(context: facts.context)
            let settings = [name, facts.effort, context == nil ? Self.words(mode) : nil].compactMap { $0 }
            Button {
                Haptics.select()
                open()
            } label: {
                HStack(spacing: 0) {
                    Text(settings.joined(separator: " · "))
                        .foregroundStyle(Quiet.ink2)
                        .lineLimit(1)
                    if let context, let used = facts.context {
                        // Whole: the names before it give way.
                        (Text(" · ").foregroundColor(Quiet.ink2)
                            + Text(context).foregroundColor(UsageBand(used) == .red ? Quiet.alarmInk : Quiet.askInk))
                            .monospacedDigit().fixedSize()
                    }
                }
                .font(.footnote)
                .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
            .accessibilityHint("Opens the agent's info, where they change")
            .accessibilityIdentifier("composer-settings")
        }
    }
}
