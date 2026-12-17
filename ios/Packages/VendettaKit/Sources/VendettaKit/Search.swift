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

    /// What a message search reads of the state (`MessageSearch`): taken on the main actor in
    /// microseconds; the engine is read a chat at a time from there.
    public var messageSearch: MessageSearch {
        MessageSearch(engine: engine.engine, messages: messages, muted: topics.mapValues(\.muted))
    }

    /// Messages whose text, transcript, or responses contain the query,
    /// ignoring case and diacritics: those in unmuted chats first, each
    /// newest first, each with its snippet, as the kit finds and ranks them.
    public func search(_ query: String, limit: Int = 50) -> [SearchHit] {
        messageSearch.search(query, limit: limit, cancelled: { false }) ?? []
    }
}

/// What a message search holds while it waits and scans: the chats' engine itself, whose lock
/// each chat's scan takes alone, and the messages and chats as they were, never the state's
/// engine box, so the state goes on changing in place while it runs.
public struct MessageSearch: Sendable {
    let engine: ChatEngine
    let messages: [String: [Message]]
    let muted: [String: Bool]

    /// The messages a search in `scope` finds: none unless the scope takes
    /// messages; otherwise, once typing has paused for `delay`, a scan away
    /// from the main actor, a chat at a time. Nil when cancelled, as a newer
    /// query or scope replaces this one.
    @concurrent
    public func results(_ query: String, scope: SearchScope, delay: Duration = ChatState.messageSearchDelay) async
        -> MessageResults?
    {
        guard scope.findsMessages, ChatState.searchable(query) else { return MessageResults() }
        if delay > .zero { try? await Task.sleep(for: delay) }
        guard !Task.isCancelled, let hits = search(query, cancelled: { Task.isCancelled }) else { return nil }
        return MessageResults(query: query, hits: hits)
    }

    /// The search, a chat at a time; nil once `cancelled`.
    func search(_ query: String, limit: Int = 50, cancelled: () -> Bool) -> [SearchHit]? {
        let limit = UInt32(max(0, limit))
        var found: [KitSearchHit] = []
        for chat in [nil] + muted.keys.sorted().map(Optional.some) {
            if cancelled() { return nil }
            found += engine.searchMessages(query: query, scoped: true, topic: chat, limit: limit)
        }
        let hits = found.compactMap { hit in
            messages[ChatState.key(hit.topic)]?.first { $0.id == hit.id }.map { SearchHit(topic: hit.topic, message: $0, snippet: hit.snippet) }
        }
        let order = rankHits(times: hits.map(\.message.ts), muted: hits.map { $0.topic.flatMap { muted[$0] } == true }, limit: limit)
        return order.map { hits[Int($0)] }
    }
}

extension Array {
    /// The elements with the muted after the rest, each keeping its order,
    /// as the kit ranks History and searches (owner, 2026-12-08).
    public func mutedLast(_ muted: (Element) -> Bool) -> [Element] {
        unmutedFirst(muted: map(muted)).map { self[Int($0)] }
    }
}
