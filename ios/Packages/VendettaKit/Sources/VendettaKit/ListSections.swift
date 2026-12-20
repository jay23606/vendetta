import Foundation

// The chat list in sections, Snooze's choices and a row's right column, as the
// kit decides them (crates/kit/src/list_state.rs, snooze.rs, chat_row.rs). The
// apps draw what these return and never sort.

public enum SectionKind: String, Codable, Equatable, Sendable {
    case needsYou = "needs_you"
    case review, working, snoozed, settled, project
}

/// What the sections read of a chat this device holds.
public struct StateChat: Codable, Equatable, Sendable {
    public var topic: String
    public var state: WireTopicState?
    /// Its final reply or another message waits unread.
    public var unread: Bool
    /// Since when a question or approval waits, else since its last activity.
    public var sinceMs: Int64?
    public var snoozedUntilMs: Int64?
    public var settled: Bool
    /// Its project's group, which names its project in By state.
    public var group: String?
    /// Muted: By state leaves it out unless an approval waits.
    public var muted: Bool

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        topic = try values.decode(String.self, forKey: .topic)
        state = try values.decodeIfPresent(WireTopicState.self, forKey: .state)
        unread = try values.decodeIfPresent(Bool.self, forKey: .unread) ?? false
        sinceMs = try values.decodeIfPresent(Int64.self, forKey: .sinceMs)
        snoozedUntilMs = try values.decodeIfPresent(Int64.self, forKey: .snoozedUntilMs)
        settled = try values.decodeIfPresent(Bool.self, forKey: .settled) ?? false
        group = try values.decodeIfPresent(String.self, forKey: .group)
        muted = try values.decodeIfPresent(Bool.self, forKey: .muted) ?? false
    }

    public init(
        topic: String, state: WireTopicState? = nil, unread: Bool = false, sinceMs: Int64? = nil, snoozedUntilMs: Int64? = nil,
        settled: Bool = false, group: String? = nil, muted: Bool = false
    ) {
        self.topic = topic
        self.state = state
        self.unread = unread
        self.sinceMs = sinceMs
        self.snoozedUntilMs = snoozedUntilMs
        self.settled = settled
        self.group = group
        self.muted = muted
    }
}

public struct SectionRow: Codable, Equatable, Sendable {
    public var topic: String
    public var depth: UInt32
    public var band: WireListBand
    public var managedBy: String?
    public var elsewhere: Bool?
    /// Its project's group; none for a chat in no project.
    public var project: String?
    /// Its project's name: By state writes it in faint text at the start of the row's second line.
    public var projectName: String?
}

public struct ListSectionOut: Codable, Equatable, Sendable {
    /// The project's ID (By project), else the kind's name.
    public var id: String
    public var kind: SectionKind
    public var title: String
    /// Shown folded, with `count`, until opened: Snoozed and Settled.
    public var folded: Bool
    /// The chats it holds; `rows.count`.
    public var count: Int
    /// By project: its most urgent state, what a collapsed project's header draws.
    public var mark: WireTopicState?
    public var rows: [SectionRow]
}

public struct Sections: Codable, Equatable, Sendable {
    /// The Master's chat, above every section.
    public var master: String?
    public var sections: [ListSectionOut]
}

public enum ListView: String, Sendable {
    case state, project
}

public struct SnoozeOption: Codable, Equatable, Sendable {
    /// `hour`, `tonight`, `tomorrow` or `custom`.
    public var id: String
    public var title: String
    /// When it comes back; none for `custom`, which the app asks for.
    public var untilMs: Int64?
}

/// A row's right column: how long it waited, then its changes or pull request.
public struct RowRight: Codable, Equatable, Sendable {
    /// "now", "5m", "2h", "3d".
    public var waited: String?
    /// `+14 −2`, or `#412` when it has a pull request.
    public var git: String?
    /// The pull request's state, for its colour: merged and closed are quiet.
    public var pull: WirePullState?

    public init(waited: String? = nil, git: String? = nil, pull: WirePullState? = nil) {
        self.waited = waited
        self.git = git
        self.pull = pull
    }
}

public enum ListSections {
    private struct SectionsInput: Encodable {
        var view: String
        var list: JSON
        var chats: [StateChat]
        var nowMs: Int64
    }

    private struct SnoozeAsk: Encodable {
        var nowMs: Int64
        var offsetMin: Int32
    }

    private struct RightInput: Encodable {
        var sinceMs: Int64?
        var nowMs: Int64
        var git: WireTopicGit?
    }

    private static func call<T: Encodable>(_ input: T, _ run: (String) -> String) -> Data? {
        guard let data = try? JSONEncoder().encode(input), let text = String(data: data, encoding: .utf8) else { return nil }
        return run(text).data(using: .utf8)
    }

    /// The list by state or by project; `list` is the server's, after `listView`.
    public static func sections(_ view: ListView, list: KitChatList, chats: [StateChat], nowMs: Int64) -> Sections {
        let input = SectionsInput(view: view.rawValue, list: list.wireJSON, chats: chats, nowMs: nowMs)
        guard let data = call(input, { listSections(json: $0) }), let out = try? JSONDecoder().decode(Sections.self, from: data) else {
            return Sections(master: nil, sections: [])
        }
        return out
    }

    /// What Snooze offers at `nowMs` to an owner `offsetMin` minutes east of UTC.
    public static func snoozeChoices(nowMs: Int64, offsetMin: Int32) -> [SnoozeOption] {
        guard let data = call(SnoozeAsk(nowMs: nowMs, offsetMin: offsetMin), { VendettaKit.snoozeChoices(json: $0) }) else { return [] }
        return (try? JSONDecoder().decode([SnoozeOption].self, from: data)) ?? []
    }

    public static func rowRight(sinceMs: Int64?, nowMs: Int64, git: WireTopicGit?) -> RowRight {
        let input = RightInput(sinceMs: sinceMs, nowMs: nowMs, git: git)
        guard let data = call(input, { VendettaKit.rowRight(json: $0) }), let out = try? JSONDecoder().decode(RowRight.self, from: data) else {
            return RowRight()
        }
        return out
    }
}

extension KitChatList {
    /// The list as the snapshot, `welcome`, and the `list` event carry it.
    var wireJSON: JSON {
        var list: [String: JSON] = [
            "sections": .array(sections.map { section in
                [
                    "id": .string(section.id), "title": .string(section.title),
                    "rows": .array(section.rows.map { row in
                        var object: [String: JSON] = [
                            "topic": .string(row.topic), "depth": .number(Double(row.depth)), "band": .string("\(row.band)"),
                        ]
                        if let managedBy = row.managedBy { object["managed_by"] = .string(managedBy) }
                        if row.elsewhere { object["elsewhere"] = true }
                        return .object(object)
                    }),
                ]
            }),
        ]
        if let master { list["master"] = .string(master) }
        return .object(list)
    }
}
