import Foundation

/// What a chat's row shows, as the kit decides it (`chat_row::look`): the
/// state its mark draws, whether its picture dims, its unread dot and count,
/// the mark after its title, and what VoiceOver reads. Rows ask on every
/// redraw, so looks are kept by their facts: the kit is crossed only for a
/// combination not seen before.
public struct RowLook: Equatable, Sendable {
    public enum Mark: Equatable, Sendable {
        case start
        case failed(String)
        case busy(String)
    }

    public var state: AgentState
    public var dimmed: Bool
    public var unread: Bool
    /// From two unread; one is the dot alone.
    public var count: String?
    public var mark: Mark?
    public var spoken: String

    /// What a row is drawn from.
    public struct Facts: Hashable, Sendable {
        public var state: AgentState
        public var away = false
        public var sandboxDown = false
        public var unlinked = false
        public var muted = false
        public var kept = false
        public var unread = 0
        public var starting = false
        public var failed: String?
        public var deleting = false
        public var stopping = false
        public var restarting = false
        public var renaming = false
        public var muting = false
        public var keeping = false

        public init(state: AgentState) {
            self.state = state
        }

        /// A chat's own facts; the app adds its worker's reach, the unread count and what is on its way.
        public init(_ topic: Topic) {
            state = topic.state
            sandboxDown = topic.sandbox?.dimmed == true
            unlinked = !topic.access.reachable
            muted = topic.muted
            kept = topic.kept
            starting = topic.starting
            failed = topic.declared?.failed
            stopping = topic.stoppingMs != nil
        }

        var kit: KitRowFacts {
            KitRowFacts(
                state: state.rawValue, away: away, sandboxDown: sandboxDown, unlinked: unlinked, muted: muted, kept: kept,
                unread: UInt32(clamping: max(unread, 0)), starting: starting, failed: failed, deleting: deleting, stopping: stopping,
                restarting: restarting, renaming: renaming, muting: muting, keeping: keeping)
        }
    }

    init(_ kit: KitRowLook) {
        state = AgentState(rawValue: kit.state) ?? .unknown
        dimmed = kit.dimmed
        unread = kit.unread
        count = kit.count
        mark =
            switch kit.mark {
            case "start": .start
            case "failed": .failed(kit.markLabel ?? "")
            case "busy": .busy(kit.markLabel ?? "")
            default: nil
            }
        spoken = kit.spoken
    }

    private static let looks = KitMemo<Facts, RowLook>(limit: 1024)

    public static func of(_ facts: Facts) -> RowLook {
        looks(facts) { RowLook(rowLooks(rows: [$0.kit])[0]) }
    }
}

/// A manager's team strip, as the kit words it (`chat_row::team_fold`).
public struct TeamFoldWords: Equatable, Sendable {
    public var summary: String
    public var action: String
    /// Folded, its members by state in the counts' order; open, none.
    public var counts: [ProjectSummary.Count]

    private struct Key: Hashable {
        var members: [AgentState]
        var folded: Bool
    }

    private static let words = KitMemo<Key, TeamFoldWords>(limit: 256)

    /// `members` each once, at any depth.
    public static func of(_ members: [AgentState], folded: Bool) -> TeamFoldWords {
        words(Key(members: members, folded: folded)) { key in
            let fold = teamFold(members: key.members.map(\.rawValue), folded: key.folded)
            return TeamFoldWords(summary: fold.summary, action: fold.action, counts: fold.counts.map(ProjectSummary.Count.init))
        }
    }
}

extension ProjectSummary.Count {
    init(_ kit: KitStateCount) {
        self.init(state: AgentState(rawValue: kit.state) ?? .unknown, count: Int(kit.count))
    }
}

extension AgentState {
    /// The order states are counted in, the kit's: what needs the owner first, exited last.
    public static let counted: [AgentState] = countedStates().compactMap(AgentState.init(rawValue:))
}
