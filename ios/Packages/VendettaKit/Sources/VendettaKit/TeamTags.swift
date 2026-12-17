import Foundation

/// The tag beside a member's name: its managers' names, all of them where it
/// is drawn beneath none, the others where it is drawn beneath one. A manager
/// carries no tag: its avatar's team badge marks it.
public enum TeamTag: Hashable, Sendable {
    /// The managers' names, as their chats show them, oldest first; `also`
    /// where the member is drawn beneath another of its managers.
    case member([String], also: Bool = false)

    /// How long a manager's name may be in a member's tag.
    public static let limit = 24

    /// The tag of `topic` among `topics`, or nil. `under` is the manager a row
    /// is drawn directly beneath, which says whose it is already. Managers not
    /// among `topics` are left out: never guessed.
    public static func of(_ topic: Topic, in topics: [String: Topic], under: String? = nil) -> TeamTag? {
        if topic.master { return nil }
        let names = others(of: topic, in: topics, under: under).map { $0.title.trimmingCharacters(in: .whitespacesAndNewlines) }
        return names.isEmpty ? nil : .member(names, also: under.map(topic.managers.contains) ?? false)
    }

    /// The managers a member's tag names, oldest first: each of its managers
    /// among `topics` but `under`, the Master, and itself.
    public static func others(of topic: Topic, in topics: [String: Topic], under: String? = nil) -> [Topic] {
        var seen: Set<String> = []
        return topic.managers.compactMap { id in
            guard id != topic.id, id != under, seen.insert(id).inserted, let manager = topics[id], !manager.master,
                !manager.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else { return nil }
            return manager
        }
    }

    /// The tag of the chat `id`, for views that know only its id.
    public static func of(id: String?, in topics: [String: Topic], under: String? = nil) -> TeamTag? {
        id.flatMap { topics[$0] }.flatMap { of($0, in: topics, under: under) }
    }

    /// `name` cut to `limit` characters, the last of them an ellipsis, as the kit words it.
    public static func shortened(_ name: String, limit: Int = TeamTag.limit) -> String {
        teamShortened(name: name, limit: UInt32(max(0, limit)))
    }

    /// What the tag reads after its glyph: `also` beneath another manager and
    /// the first managers' names, then how many more.
    public func names(limit: Int = TeamTag.limit) -> String {
        switch self {
        case .member(let names, let also):
            Self.words(Key(names: names, also: also, limit: limit)) {
                teamMemberNames(names: names, also: also, limit: UInt32(max(0, limit)))
            }
        }
    }

    /// The kit's words for a tag, asked once for each: rows draw tags on every pass.
    private struct Key: Hashable {
        var names: [String]
        var also: Bool
        /// Nil for what VoiceOver reads.
        var limit: Int?
    }
    nonisolated(unsafe) private static var said: [Key: String] = [:]
    private static let lock = NSLock()

    private static func words(_ key: Key, ask: () -> String) -> String {
        lock.lock()
        defer { lock.unlock() }
        if let words = said[key] { return words }
        let words = ask()
        // Managers come and go: start over well before it grows.
        if said.count > 2_000 { said.removeAll() }
        said[key] = words
        return words
    }

    /// A tag's words as a row draws them and as VoiceOver reads them,
    /// worked out with the listing (`Listing.tagWords`), never while drawing.
    public struct Words: Equatable, Sendable {
        public var drawn: String
        public var spoken: String
    }

    /// Its words as a row draws them: two names at most, shorter when there
    /// are two, then how many more.
    public var words: Words {
        switch self {
        case .member(let names, _): Words(drawn: self.names(limit: names.count > 1 ? 14 : 18), spoken: spoken)
        }
    }

    /// What the tag reads: `↳` and the managers' names.
    public var text: String { "↳ " + names() }

    /// What VoiceOver reads, the managers' names in full.
    public var spoken: String {
        switch self {
        case .member(let names, let also):
            Self.words(Key(names: names, also: also, limit: nil)) { teamMemberSpoken(names: names, also: also) }
        }
    }
}
