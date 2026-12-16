import Foundation

/// What a search looks through. Each search starts on titles; messages are
/// searched only when the owner picks them.
public enum SearchScope: String, CaseIterable, Sendable {
    case titles = "Titles", messages = "Messages", all = "All"

    /// Where every new search starts: chat and project names.
    public static let initial = SearchScope.titles

    public var findsTitles: Bool { self != .messages }
    public var findsMessages: Bool { self != .titles }
}

/// Messages a search found, and the query they match.
public struct MessageResults: Equatable, Sendable {
    public var query: String
    public var hits: [SearchHit]

    public init(query: String = "", hits: [SearchHit] = []) {
        self.query = query
        self.hits = hits
    }
}

extension ChatState {
    /// How long typing pauses before messages are searched.
    public static let messageSearchDelay = Duration.milliseconds(250)

    /// Whether a query is long enough to search with.
    public static func searchable(_ query: String) -> Bool {
        query.trimmingCharacters(in: .whitespaces).count >= 2
    }

    /// The messages a search in `scope` finds: none unless the scope takes
    /// messages; otherwise, once typing has paused for `delay`, the scan,
    /// away from the main actor. Nil when cancelled, as a newer query or
    /// scope replaces this one.
    @concurrent
    public func messageResults(_ query: String, scope: SearchScope, delay: Duration = messageSearchDelay) async
        -> MessageResults?
    {
        guard scope.findsMessages, Self.searchable(query) else { return MessageResults() }
        if delay > .zero { try? await Task.sleep(for: delay) }
        guard !Task.isCancelled else { return nil }
        let hits = search(query)
        return Task.isCancelled ? nil : MessageResults(query: query, hits: hits)
    }

    /// Messages whose text, transcript, or responses contain the query,
    /// ignoring case and diacritics: those in unmuted chats first, each
    /// newest first, each with its snippet, as the kit finds and ranks them.
    public func search(_ query: String, limit: Int = 50) -> [SearchHit] {
        engine.engine.searchMessages(query: query, scoped: false, topic: nil, limit: UInt32(max(0, limit))).compactMap { hit in
            find(hit.topic, id: hit.id).map { SearchHit(topic: hit.topic, message: $0, snippet: hit.snippet) }
        }
    }
}

extension Array {
    /// The elements with the muted after the rest, each keeping its order,
    /// as the kit ranks History and searches (owner, 2026-12-08).
    public func mutedLast(_ muted: (Element) -> Bool) -> [Element] {
        unmutedFirst(muted: map(muted)).map { self[Int($0)] }
    }
}
