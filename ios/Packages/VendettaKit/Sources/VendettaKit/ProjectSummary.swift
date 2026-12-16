import Foundation

/// A project as the projects view lists it, like the terminal chooser's
/// project rows: its agents counted by state, each count before its state's
/// icon, only the states it has, then its exited conversations.
public struct ProjectSummary: Equatable, Sendable, Identifiable {
    public struct Count: Equatable, Sendable {
        public var state: AgentState
        public var count: Int
    }

    public var name: String
    /// Live agents by state, in the kit's order (what needs the owner first), only states it has.
    public var counts: [Count]
    /// Exited chats here, and exited conversations history lists here whose chat no list holds.
    public var exited: Int
    /// The project's chats, managers' members from other projects included.
    public var chats: [String]
    /// The most urgent state an agent here waits on the owner in, if any.
    public var attention: AgentState?
    /// What VoiceOver reads after the name.
    public var spoken: String
    public var id: String { name }

    /// The counts of what waits on the owner alone, for where the rest has no room.
    public var waiting: ProjectSummary {
        var summary = self
        summary.counts = counts.filter { $0.state.needsAttention }
        return summary
    }

    /// How many agents run here, exited ones left out.
    public var live: Int { counts.reduce(0) { $0 + $1.count } }

    public init(name: String, counts: [Count], exited: Int, chats: [String], attention: AgentState? = nil, spoken: String = "") {
        self.name = name
        self.counts = counts
        self.exited = exited
        self.chats = chats
        self.attention = attention
        self.spoken = spoken
    }

    private struct Key: Hashable {
        var sections: [[String]]
        var states: [[AgentState]]
        var ended: [[String?]]
    }

    private static let lists = KitMemo<Key, [KitSummary]>(limit: 8)

    /// Every project, in the tree's order, the server's, counted by the kit
    /// (`chat_row::summary`). `tree` should list exited chats, so they count,
    /// and each chat once (`Listing.tree(once:)`): a member beneath a manager
    /// in another project counts with its manager, not in its own project too.
    /// A conversation whose chat the tree holds anywhere counts there.
    public static func list(tree: Tree, history: [HistoryEntry]) -> [ProjectSummary] {
        let sections = tree.sections
        let ended = history.filter(\.exited)
        let key = Key(
            sections: sections.map { [$0.title] + $0.topics.map(\.id) }, states: sections.map { $0.topics.map(\.state) },
            ended: ended.map { [$0.project, $0.topic] })
        let kit = lists(key) { _ in
            projectSummaries(
                sections: sections.map { KitSummarySection(name: $0.title, states: $0.topics.map(\.state.rawValue)) },
                ended: ended.map { KitEnded(project: $0.project, topic: $0.topic) },
                held: sections.flatMap { $0.topics.map(\.id) })
        }
        return zip(sections, kit).map { section, summary in
            ProjectSummary(
                name: section.title, counts: summary.counts.map(Count.init), exited: Int(summary.exited), chats: section.topics.map(\.id),
                attention: summary.attention.flatMap(AgentState.init(rawValue:)), spoken: summary.spoken)
        }
    }
}

extension TreeSection {
    /// Whether `title` holds `query`, whatever the case, or there is none.
    public static func matches(_ title: String, _ query: String) -> Bool {
        treeTitleMatches(title: title, query: query)
    }

    /// The agents whose names hold `query`, as a project's screen searches
    /// them: a manager that matches keeps its team, one that does not shows
    /// with those of its members that do, at any depth.
    public func matching(_ query: String) -> TreeSection {
        guard !query.trimmingCharacters(in: .whitespaces).isEmpty else { return self }
        let (rows, topics, managers) = kit
        var section = self
        section.rows = Self.nested(treeMatching(rows: rows, titles: topics.map(\.title), query: query), topics: topics, managers: managers)
        return section
    }
}
