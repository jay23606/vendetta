import Foundation

/// How a chat shows its messages.
public struct RowsOptions: Hashable, Sendable {
    /// How many of the newest rows the window holds.
    public var rows: Int
    public var showThinking: Bool
    public var showToolCalls: Bool
    /// A running turn's code changes draw as diff cards where their tool lines were.
    public var showLiveDiffs: Bool
    /// The chat's agent is running a turn.
    public var running: Bool
    /// How much of the agent's work shows: Reply, Normal (tool calls fold into runs) or All.
    public var mode: ViewMode
    /// The reader's time zone, whose calendar days the rows' days follow.
    public var zone: String

    public init(
        rows: Int, showThinking: Bool, showToolCalls: Bool, showLiveDiffs: Bool = true,
        running: Bool = false, mode: ViewMode = .all, zone: String = TimeZone.current.identifier
    ) {
        self.rows = rows
        self.showThinking = showThinking
        self.showToolCalls = showToolCalls
        self.showLiveDiffs = showLiveDiffs
        self.running = running
        self.mode = mode
        self.zone = zone
    }

    func kit(dayStarts: [Int64] = []) -> KitRowsOptions {
        KitRowsOptions(
            rows: UInt32(clamping: rows), showThinking: showThinking, showToolCalls: showToolCalls,
            showLiveDiffs: showLiveDiffs, running: running, mode: mode, dayStarts: dayStarts)
    }

    /// Where `zone`'s days start, in ms, from the day of `messages`' oldest to
    /// past their newest: the calendar's days, whatever their length.
    func dayStarts(_ messages: [Message]) -> [Int64] {
        guard let oldest = messages.lazy.map(\.ts).min(), let newest = messages.lazy.map(\.ts).max() else { return [] }
        return DayStarts.shared.covering(oldest, newest, zone: zone)
    }
}

/// Where a zone's calendar days start, in ms, worked out once and widened as
/// older or newer messages ask, so a chat's rows ask the calendar for no day
/// they asked for before.
final class DayStarts: @unchecked Sendable {
    static let shared = DayStarts()
    private let lock = NSLock()
    private var zone = ""
    private var starts: [Int64] = []

    /// The starts of the days from `oldest`'s to the one after `newest`'s.
    func covering(_ oldest: Int64, _ newest: Int64, zone: String) -> [Int64] {
        lock.withLock {
            var calendar = Calendar.current
            calendar.timeZone = TimeZone(identifier: zone) ?? .current
            let date = { (ms: Int64) in Date(timeIntervalSince1970: TimeInterval(ms) / 1000) }
            let ms = { (date: Date) in Int64((date.timeIntervalSince1970 * 1000).rounded()) }
            if zone != self.zone || starts.isEmpty {
                self.zone = zone
                starts = [ms(calendar.startOfDay(for: date(oldest)))]
            }
            // Each day's own start, stepped to from inside the next or previous day: a day
            // whose clock jumps at midnight starts at 01:00, and the days around it at 00:00.
            let hour: Int64 = 3_600_000
            var earlier: [Int64] = []
            var first = starts[0]
            while first > oldest {
                first = ms(calendar.startOfDay(for: date(first - 12 * hour)))
                earlier.append(first)
            }
            if !earlier.isEmpty { starts = earlier.reversed() + starts }
            while let last = starts.last, last <= newest {
                starts.append(ms(calendar.startOfDay(for: date(last + 36 * hour))))
            }
            let from = max(0, starts.partitioningIndex { $0 > oldest } - 1)
            let to = min(starts.count, starts.partitioningIndex { $0 > newest } + 1)
            return Array(starts[from..<to])
        }
    }
}

extension Array {
    /// The first index whose element is `past`, those before it all not: a
    /// binary search over elements ordered so.
    fileprivate func partitioningIndex(where past: (Element) -> Bool) -> Int {
        var low = 0, high = count
        while low < high {
            let mid = (low + high) / 2
            if past(self[mid]) { high = mid } else { low = mid + 1 }
        }
        return low
    }
}

/// A manager's run of routine team updates, folded in one row under its first card.
public struct RoutineRun: Equatable, Sendable, Identifiable {
    /// The shown message it stands in for, the run's first card: its expanded state is keyed by it.
    public var id: String
    public var updates: Int
    /// "1 routine team update" or "N routine team updates".
    public var title: String
    /// Every message of the run, in order.
    public var messages: [Message]

    /// What an expanded run draws: its messages as a chat draws them, none folded again.
    public func rows(_ options: RowsOptions = RowsOptions(rows: 1000, showThinking: true, showToolCalls: true, running: false)) -> ChatRows {
        var state = ChatState()
        state.upsert(contentsOf: messages.map { message in
            var open = message
            open.routine = nil
            return open
        })
        return state.rows(messages.first?.topic, options)
    }
}

/// What a chat draws of its messages, as the kit works it out (`rows::chat_rows`).
public struct ChatRows: Equatable, Sendable {
    /// Where the window starts among the chat's messages.
    public var start: Int
    /// Earlier messages exist: "Show earlier" shows.
    public var earlier: Bool
    /// The messages shown, in order.
    public var shown: [Message]
    public var rows: [ChatRow]
    /// The running turn's status and plan, for the working bar.
    public var status: Message?
    /// Question threads by the shown message each stands in for.
    public var threads: [String: QuestionThread]
    /// Routine team update runs by the shown message each stands in for.
    public var routine: [String: RoutineRun]
    /// The shown messages an "Interrupted" mark goes under.
    public var interrupted: Set<String>
    /// What each shown message's row shows, by its ID, as the kit decides it (`row_look`).
    public var looks: [String: MessageLook]
    /// Each row starts a day, the row before it ending on another.
    public var days: [Bool]

    init(kit: KitChatRows) {
        start = Int(kit.start)
        earlier = kit.earlier
        let shown = Pack.messages(kit.shown)
        self.shown = shown
        looks = Dictionary(zip(shown.map(\.id), kit.looks), uniquingKeysWith: { first, _ in first })
        days = kit.rows.map(\.day)
        rows = kit.rows.map { row in
            .message(shown[Int(row.messages[0])])
        }
        status = kit.status.flatMap { Pack.messages($0).first }
        var threads: [String: QuestionThread] = [:]
        for thread in kit.threads {
            let ending: QuestionThread.Ending =
                switch thread.ending {
                case "answered": .answered
                case "cancelled": .cancelled
                default: .resolved
                }
            let menus = Pack.messages(thread.menus)
            threads[thread.id] = QuestionThread(
                menus: menus, replies: Pack.messages(thread.replies), ending: ending,
                receipt: thread.receipt.flatMap { Pack.messages($0).first },
                asked: thread.asked.map { (menu: Int($0.menu), replies: $0.replies) }, titles: thread.titles,
                note: thread.note, receiptLine: thread.receiptLine)
        }
        self.threads = threads
        routine = Dictionary(
            kit.routine.map {
                ($0.id, RoutineRun(id: $0.id, updates: Int($0.updates), title: $0.title, messages: Pack.messages($0.messages)))
            }, uniquingKeysWith: { first, _ in first })
        interrupted = Set(kit.interrupted)
    }
}

extension ChatState {
    /// What a chat draws of its messages: the window of its newest
    /// `options.rows` rows, each running turn's responses on their own,
    /// albums, question threads, the running turn's status, and where "Interrupted" marks go.
    public func rows(_ topic: String?, _ options: RowsOptions) -> ChatRows {
        let starts = options.dayStarts(messages[Self.key(topic)] ?? [])
        return ChatRows(kit: engine.engine.rows(topic: topic, options: options.kit(dayStarts: starts)))
    }

    /// How many rows a chat's messages from `index` on draw, as the window counts them.
    public func rowCount(_ topic: String?, from index: Int, _ options: RowsOptions) -> Int {
        Int(engine.engine.rowCount(topic: topic, from: UInt32(clamping: max(0, index)), options: options.kit()))
    }
}
