import Foundation

/// The messages the server says no longer take an answer, newest last, kept to
/// a bounded few: how a lock screen answer learns it went through when the chat
/// is not held here (the app was just started for it).
public struct AnsweredMessages: Equatable, Sendable {
    public static let capacity = 200
    private var order: [String] = []
    private var seen: Set<String> = []

    public init() {}

    public func contains(_ id: String) -> Bool { seen.contains(id) }

    public mutating func insert(_ id: String) {
        guard seen.insert(id).inserted else { return }
        order.append(id)
        if order.count > Self.capacity { seen.remove(order.removeFirst()) }
    }

    /// Notes what `events` close: a `buttons_cleared`, or an `edit` whose message lost its
    /// buttons, resolved its question or decided its approval.
    public mutating func note(_ events: [JSON]) {
        for event in events {
            switch event["type"].string {
            case "buttons_cleared":
                if let id = event["id"].string { insert(id) }
            case "edit":
                let message = event["message"]
                guard let id = message["id"].string else { continue }
                let buttons = message["buttons"].array ?? []
                if buttons.allSatisfy({ ($0.array ?? []).isEmpty })
                    || message["question"]["resolved"].bool == true
                    || !message["approval"]["decision"].isNull
                {
                    insert(id)
                }
            default: break
            }
        }
    }
}
