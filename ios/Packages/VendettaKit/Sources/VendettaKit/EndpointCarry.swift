import Foundation

/// What an endpoint switch carries, between a coordinator and one of its workers
/// (docs/app-protocol.md, "Workers"): each endpoint gives the same chat its own id,
/// so the open chats and the drafts move to the chats with the same `fleetKey` once
/// the new endpoint's snapshot is in (the kit's `carry_switch`).
public struct EndpointCarry {
    /// Where the old endpoint's chats are on the new one.
    public struct Moves {
        let moves: KitCarryMoves

        /// The open chat's counterpart; nil when it has none there, so the list shows instead.
        public func open(_ id: String) -> String? {
            moves.opens[id] ?? id
        }

        /// Whether `id` waits for its counterpart: the new endpoint names its `fleetKey`
        /// later, as a coordinator does once its worker lists the chat again.
        public func waits(_ id: String) -> Bool { moves.waiting.contains(id) }

        /// Each draft under its chat's new id; a waiting chat's keeps its id until it moves.
        public var drafts: [String: String] { moves.drafts }
    }

    private let kit = KitCarrySwitch()

    public init() {}

    public static func topics(_ topics: some Sequence<Topic>) -> [KitCarryTopic] {
        topics.map { KitCarryTopic(id: $0.id, fleetKey: $0.fleetKey) }
    }

    /// How long a chat waits for the new endpoint to name it after a switch.
    public static let waitLimit = Double(carryWaitMs()) / 1000

    /// Whether some chat still waits for its counterpart.
    public var isWaiting: Bool { kit.isWaiting() }

    /// The endpoint changed: the chats as they were, unless an earlier switch still waits.
    public func switched(from topics: [KitCarryTopic]) { kit.switched(topics: topics) }

    /// The new endpoint's snapshot is in: the moves of `drafts` and the open chats, or nil
    /// when no switch waited.
    public func landed(on topics: [KitCarryTopic], drafts: [String: String]) -> Moves? {
        kit.landed(topics: topics, drafts: drafts).map(Moves.init)
    }

    /// The new endpoint named some waiting chats since: the moves of those that stopped waiting.
    public func named(on topics: [KitCarryTopic], drafts: [String: String]) -> Moves? {
        kit.named(topics: topics, drafts: drafts).map(Moves.init)
    }

    /// Stops waiting: what still waits has no counterpart, by its old ids.
    public func giveUp() -> Set<String> { Set(kit.giveUp()) }
}
