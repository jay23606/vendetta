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

/// The composer's settings as one line of plain text: model, effort, permission mode, context use. A tap opens the
/// agent's usage, where model and effort change.
struct ComposerSettings: View {
    let facts: ChatFacts
    /// The harness's permission mode, as the topic reports it; none where it reports none.
    var permission: String? = nil
    var open: () -> Void

    /// The mode in words, from the kit: the default one reads as nothing. Each name crosses once,
    /// so drawing the line never calls the kit.
    @MainActor private static var worded: [String: String?] = [:]

    @MainActor static func words(_ mode: String?) -> String? {
        guard let mode, !mode.isEmpty else { return nil }
        if let known = worded[mode] { return known }
        let label = permissionModeLabel(mode: mode)
        worded[mode] = .some(label)
        return label
    }

    private var line: String? {
        guard let name = facts.modelName else { return nil }
        var parts = [name]
        if let effort = facts.effort { parts.append(effort) }
        if let mode = Self.words(permission) { parts.append(mode) }
        if let context = facts.context { parts.append("\(Int((context * 100).rounded()))% context") }
        return parts.joined(separator: " · ")
    }

    var body: some View {
        if let line {
            Button {
                Haptics.select()
                open()
            } label: {
                Text(line).font(Quiet.Fonts.meta).foregroundStyle(Quiet.muted).lineLimit(1)
                    .frame(minHeight: 32).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint("Opens the agent's usage and model")
            .accessibilityIdentifier("composer-settings")
        }
    }
}
