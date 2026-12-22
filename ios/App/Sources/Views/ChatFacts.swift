import SwiftUI
import VendettaKit

/// What a chat's agent records about its model, effort and context window, read
/// when the chat opens and again as each turn ends: the composer's chips and
/// context ring read it, never the chat's rows.
@MainActor
@Observable
final class ChatFacts {
    private(set) var info: AgentInfo?
    private var reading: Task<Void, Never>?
    private var readingTopic: String?
    private var shownTopic: String?

    /// The model's short name, `Opus 5.5`.
    var modelName: String? { info?.model?.name ?? info?.model?.id }
    var effort: String? { info?.model?.effort }
    /// The share of the context window in use, 0...1.
    var context: Double? { info?.context?.fraction }

    /// Reads the figures unless this chat's read is out; a read of another chat is dropped. A failed
    /// read keeps what was known; another chat's figures never stand for this one.
    func read(_ model: AppModel, topic: String?) {
        guard let topic else { return }
        if reading != nil, readingTopic == topic { return }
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
        }
    }
}

/// The agent's model and effort in the message box, "Opus 5.5 · xhigh", and beside them how much of its
/// context is used once that is much. A tap opens its info sheet, where they change.
struct ComposerSettings: View {
    let facts: ChatFacts
    var open: () -> Void
    /// The share of the context from which it is said.
    static let full = 0.8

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

    var body: some View {
        if let name = facts.modelName {
            Button {
                Haptics.select()
                open()
            } label: {
                HStack(spacing: 10) {
                    Text([name, facts.effort].compactMap { $0 }.joined(separator: " · "))
                        .foregroundStyle(Quiet.ink2)
                        .lineLimit(1)
                    if let context = facts.context, context >= Self.full {
                        let used = Int((context * 100).rounded())
                        Text("\(used)% used").foregroundStyle(context >= 0.95 ? Quiet.alarmInk : Quiet.askInk).monospacedDigit().fixedSize()
                            .accessibilityLabel("\(used)% of its context used")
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
