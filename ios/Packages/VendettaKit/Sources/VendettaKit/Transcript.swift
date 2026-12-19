import Foundation

/// A chat's plan as the one bar above the composer, as the kit words it (`plan_bar.rs`).
public struct PlanBar: Decodable, Equatable, Sendable {
    public var done: Int
    public var total: Int
    /// The step in hand, or the next one.
    public var step: String?
    public var fraction: Double
    public var finished: Bool
    public var blocked: Bool
}

/// A message sent while the agent works, as a card with the actions its place allows (`queued.rs`).
public struct QueuedCard: Decodable, Equatable, Sendable, Identifiable {
    public enum Waits: String, Decodable, Sendable { case queue, harness }
    public enum Action: String, Decodable, Sendable {
        case sendNow = "send_now", edit, remove
    }
    public var id: String
    public var text: String
    public var waits: Waits
    public var sending: Bool
    public var actions: [Action]
}

public struct QueuedCards: Decodable, Equatable, Sendable {
    public var cards: [QueuedCard]
    public var paused: Bool
}

extension ChatState {
    /// The chat's pinned plan bar; nil without a plan.
    public func planBar(_ topic: String?) -> PlanBar? {
        guard let topic, let json = engine.engine.planBar(topic: topic) else { return nil }
        return try? JSONDecoder().decode(PlanBar.self, from: Data(json.utf8))
    }

    /// The cards for messages waiting while the agent works.
    public func queued(_ topic: String?, running: Bool, deliversNow: Bool) -> QueuedCards? {
        guard let topic else { return nil }
        let json = engine.engine.queued(topic: topic, running: running, deliversNow: deliversNow)
        guard let cards = try? JSONDecoder().decode(QueuedCards.self, from: Data(json.utf8)), !cards.cards.isEmpty else { return nil }
        return cards
    }
}

extension ViewMode {
    /// The stored name's mode; anything else is Normal.
    public init(name: String) {
        switch viewModeName(name: name) {
        case "reply": self = .reply
        case "all": self = .all
        default: self = .normal
        }
    }
}
