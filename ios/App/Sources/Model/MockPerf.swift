import Foundation
import VendettaKit

#if DEBUG

// MARK: A heavy world for measuring chats: many agents, thousands of messages each

/// Many busy agents, each chat thousands of messages long (`MUX_PERF_AGENTS=N`), as
/// the owner's phone holds them after weeks of use. Off without it: other scenarios
/// keep the world they had.
///
/// - `MUX_PERF_MESSAGES` (2000): each chat's messages, older ones read by `older` pages.
/// - `MUX_PERF_HELD` (20): how many of each chat's newest a snapshot carries, as a
///   phone holding more of its history than the server's 20 would have them.
/// - `MUX_PERF_STREAMS` (0): how many agents stream a turn at once, from the first,
///   one `progress` event each every `MUX_PERF_STREAM_MS` (150), a final reply every
///   `MUX_PERF_TURN` (12) responses.
/// - `MUX_PERF_MISSED` (30): messages each streaming chat gets while the app is away,
///   sent with the next connection's snapshot or after its `welcome`.
enum MockPerf {
    private static let env = ProcessInfo.processInfo.environment
    static let agents = Int(env["MUX_PERF_AGENTS"] ?? "") ?? 0
    static let total = Int(env["MUX_PERF_MESSAGES"] ?? "") ?? 2000
    static let held = max(1, Int(env["MUX_PERF_HELD"] ?? "") ?? 20)
    static let streams = min(agents, Int(env["MUX_PERF_STREAMS"] ?? "") ?? 0)
    static let streamMs = Double(env["MUX_PERF_STREAM_MS"] ?? "") ?? 150
    static let turn = max(1, Int(env["MUX_PERF_TURN"] ?? "") ?? 12)
    static let missed = Int(env["MUX_PERF_MISSED"] ?? "") ?? 30

    static func topic(_ index: Int) -> String { "t-perf-\(index)" }
    static func index(_ topic: String) -> Int? {
        topic.hasPrefix("t-perf-") ? Int(topic.dropFirst(7)) : nil
    }

    /// Messages added after the world was made, by chat: the turns streamed and those missed.
    nonisolated(unsafe) private static var added: [Int: [JSON]] = [:]
    /// Connections made: each after the first misses `missed` messages per streaming chat.
    nonisolated(unsafe) private static var connections = 0
    nonisolated(unsafe) private static var started = false

    static func groups() -> [JSON] {
        agents > 0 ? [["id": "g-perf", "name": "perf"]] : []
    }

    static func title(_ index: Int) -> String { "Perf agent \(index + 1): \(titles[index % titles.count])" }

    static func topics() -> [JSON] {
        for chat in 0..<streams where MockSocket.plans[topic(chat)] == nil { MockSocket.plans[topic(chat)] = MockSocket.runningPlan }
        return (0..<agents).map { index in
            MockSocket.topic(topic(index), title(index), index < max(streams, agents / 2) ? "running" : "idle", group: "g-perf")
        }
    }

    /// Each chat's newest `held` messages, as the snapshot carries them.
    static func snapshotMessages() -> [JSON] {
        (0..<agents).flatMap { chat in
            let extra = added[chat] ?? []
            let fromWorld = max(0, held - extra.count)
            return (max(0, total - fromWorld)..<total).map { message(chat, $0) } + extra.suffix(held)
        }
    }

    /// As the server's `older`: up to `limit` messages before `before`, oldest first, and whether more are held.
    static func older(_ topic: String, before: UInt64, limit: Int) -> (messages: [JSON], more: Bool)? {
        guard let chat = index(topic), chat < agents else { return nil }
        let extra = (added[chat] ?? []).filter { (UInt64($0["id"].string ?? "") ?? 0) < before }
        // The world's messages are ordered by ID, as by time: those before `before` end at `end`.
        var end = total
        while end > 0, id(chat, end - 1) >= before { end -= 1 }
        let fromExtra = Array(extra.suffix(limit))
        let room = limit - fromExtra.count
        let start = max(0, end - room)
        return ((start..<end).map { message(chat, $0) } + fromExtra, start > 0)
    }

    /// The `n`th message of chat `chat`, oldest first, 30 s apart, ending at the mock's base.
    static func id(_ chat: Int, _ n: Int) -> UInt64 { UInt64(ts(n)) * 1000 + UInt64(chat) }
    static func ts(_ n: Int) -> Double { MockSocket.base - Double(total - n) * 30_000 }

    static func message(_ chat: Int, _ n: Int) -> JSON {
        var value: [String: JSON] = [
            "id": .string(String(id(chat, n))), "topic": .string(topic(chat)), "from": "agent", "ts": .number(ts(n)),
            "kind": "text", "format": "plain", "text": "",
        ]
        switch n % 12 {
        case 0:
            value["from"] = "owner"
            value["text"] = .string("Pick up issue #\(n) next: see https://github.com/example/vendetta/issues/\(n) and tell @Release lead when it lands.")
        case 1, 5:
            value["format"] = "progress"
            value["responses"] = .array(responses(n, count: n % 12 == 1 ? 17 : 6))
            value["thinking"] = [0]
        case 2:
            value["format"] = "markdown"
            value["text"] = .string(expandableReply(n))
        case 3:
            value["from"] = "owner"
            value["format"] = "markdown"
            value["text"] = .string(teamUpdate(n))
            value["origin"] = ["kind": "agent", "name": "Manage Team Agents and Their Changes", "topic": .string(topic((chat + 1) % max(1, agents)))]
        case 4:
            value["format"] = "markdown"
            value["text"] = .string(tableReply(n))
        case 6:
            value["format"] = "progress_card"
            value["text"] = "Progress 0/5"
            value["progress"] = MockSocket.leadCreated
        case 7:
            value["format"] = "progress_update"
            value["text"] = "Progress 2/5 · ✓ Tests for expired tokens · ▶ Migrate stored sessions"
            value["progress_update"] = [
                "plan": "p-7f3a", "done": 2, "total": 5,
                "changes": [
                    ["kind": "done", "item": ["id": "2", "text": "Tests for expired tokens", "status": "done"]],
                    ["kind": "started", "item": ["id": "6", "text": "Migrate stored sessions", "status": "active"]],
                ],
            ]
        case 8:
            value["from"] = "owner"
            if n > 0 { value["reply_to"] = .string(String(id(chat, n - 1))) }
            value["text"] = .string("Looks good for step \(n). Run the checks once more before merging.")
        case 9:
            value["format"] = "markdown"
            value["text"] = .string(MockSocket.turnReply(n))
        case 10:
            value["format"] = "markdown"
            value["text"] = .string("**Merged** `issue-\(n)` into `main`; [the run](https://ci.example.com/runs/\(n)) is green. Next: `crates/kit/src/rows.rs`.")
        default:
            value["text"] = .string("Checked the logs for run \(n): nothing new since the last report.")
        }
        return .object(value)
    }

    /// A long Markdown reply that triggers the `"Show more"` / `"Show less"` excerpt toggle.
    static func expandableReply(_ n: Int) -> String {
        let base = MockSocket.longReply(n)
        guard MockSocket.longItems > 0, base.count <= 1_450 else { return base }
        return base + "\n\n" + String(repeating: "Detailed verification log line for step \(n) covering layout, cache invalidation, and frame timing.\n", count: 8)
    }

    /// A clamped team-update card (`OriginCard`) with `"Show more"`.
    static func teamUpdate(_ n: Int) -> String {
        """
        Update #\(n) on `ios-chat-perf`: fixed off-screen prepared cells missing measurement passes and aligned row revisions \
        with `RowHeightCache` so re-opened chats and scrolled-up windows preserve exact row heights without jumping or redrawing \
        neighbors across layout invalidations or ProMotion scroll momentum.
        """
    }

    /// A report with a multi-column Markdown table for table sizing and clip checks.
    static func tableReply(_ n: Int) -> String {
        """
        Summary table #\(n) across chat row checks:

        | Area | Status | Rows | Notes |
        |---|---|---|---|
        | Folded in-between group | Checked | 17 | Cached by row revision |
        | Multi-column markdown table | Checked | 24 | Wrapped to cell width |
        | Expandable reply card | Checked | 12 | Re-measured on toggle |
        | Progress card and updates | Checked | 5 | Tracks phase item state |
        """
    }

    static func responses(_ n: Int, count: Int) -> [JSON] {
        (0..<count).map { step in
            switch step % 3 {
            case 0: .string("Thinking about step \(step) of issue \(n): the lease timer re-arms before the previous attempt released it, so a slow run overlaps the next one.")
            case 1: .string("Reading the code for issue \(n).\n\n⏺ Read(crates/kit/src/rows.rs)\n⏺ Bash(cargo test -p vendetta-kit rows -- --nocapture)")
            default: .string("Step \(step): the **retry** helper now waits for the lease; see [the diff](https://example.com/diff/\(n)/\(step)) and `retry.rs`.")
            }
        }
    }

    /// A new connection: past the first, each streaming chat missed `missed` messages
    /// while the app was away, as a phone back from the background has.
    static func connected() -> [JSON] {
        guard agents > 0 else { return [] }
        connections += 1
        guard connections > 1, missed > 0 else { return [] }
        let now = (Date().timeIntervalSince1970 * 1000).rounded()
        var all: [JSON] = []
        for chat in 0..<max(1, streams) {
            for k in 0..<missed {
                let ts = now - Double(missed - k) * 50
                guard case .object(var value) = message(chat, k) else { continue }
                value["id"] = .string(String(UInt64(ts) * 1000 + UInt64(chat)))
                value["ts"] = .number(ts)
                added[chat, default: []].append(.object(value))
                all.append(.object(value))
            }
        }
        return all
    }

    /// The streaming agents' turns, as the router sends them: each response a `progress`
    /// event on the turn's message and a `topic` with its tool call, then a final reply.
    @MainActor static func start() {
        guard streams > 0, !started else { return }
        started = true
        Task { @MainActor in
            var turns: [Int: (id: String, ts: JSON, responses: [JSON], rev: Double)] = [:]
            // Each chat's topic as the mock makes it, once: making one costs the mock milliseconds.
            var running: [Int: JSON] = [:]
            var tick = 0
            while true {
                try? await Task.sleep(nanoseconds: UInt64(streamMs / Double(streams) * 1e6))
                guard let socket = MockSocket.live else { continue }
                let chat = tick % streams
                tick += 1
                let clock = (Date().timeIntervalSince1970 * 1000).rounded() * 1000
                var current = turns[chat] ?? (socket.next(), socket.now(), [], clock)
                let response = responses(tick, count: 3)[tick % 3]
                current.responses.append(response)
                let rev = max(clock, current.rev + 7)
                let message: JSON = [
                    "id": .string(current.id), "topic": .string(topic(chat)), "from": "agent", "ts": current.ts,
                    "kind": "text", "format": "progress", "text": "", "responses": .array(current.responses),
                    "same": .array(current.responses.indices.map { .string("\(current.id)-\($0)") }), "rev": .number(rev),
                    "thinking": [0],
                ]
                MockSocket.copies[current.id] = message
                if current.responses.count == 1 {
                    send(socket, ["type": "message", "message": message])
                    added[chat, default: []].append(message)
                } else {
                    send(socket, [
                        "type": "progress", "topic": .string(topic(chat)), "id": .string(current.id), "base": .number(current.rev),
                        "rev": .number(rev), "from": .number(Double(current.responses.count - 1)), "responses": [response],
                        "same": [.string("\(current.id)-\(current.responses.count - 1)")], "edited": socket.now(),
                        "thinking": [0],
                    ])
                }
                current.rev = rev
                let made = running[chat] ?? MockSocket.topic(topic(chat), title(chat), "running", group: "g-perf")
                running[chat] = made
                if case .object(var running) = made {
                    running["tools"] = [["name": "Bash", "detail": .string("cargo test step \(tick)")]]
                    // As the server: the chat as read so far, not as the world began.
                    let id = topic(chat)
                    let upto = MockSocket.reads.reversed().lazy.compactMap { frame -> JSON? in
                        if frame["topic"].string == id { return frame["upto"] }
                        return frame["reads"].array?.last { $0["topic"].string == id }?["upto"]
                    }.first
                    if let upto { running["read"] = upto }
                    send(socket, ["type": "topic", "topic": .object(running)])
                }
                if current.responses.count >= turn {
                    // The turn ends with its reply.
                    let reply: JSON = [
                        "id": .string(socket.next()), "topic": .string(topic(chat)), "from": "agent", "ts": socket.now(),
                        "kind": "text", "format": "markdown", "text": .string(MockSocket.turnReply(tick)),
                    ]
                    send(socket, ["type": "message", "message": reply])
                    added[chat, default: []].append(reply)
                    turns[chat] = nil
                } else {
                    turns[chat] = current
                }
            }
        }
    }

    /// An event as the server sends it, numbered; none of the mock's own work on it
    /// (the list, the dashboard, the overview), which the measurement would count as the app's.
    private static func send(_ socket: MockSocket, _ frame: [String: JSON]) {
        var frame = frame
        socket.seq += 1
        frame["seq"] = .number(Double(socket.seq))
        socket.push(.object(frame))
    }

    private static let titles = [
        "Fix flaky scheduler tests", "Wire release notes", "Audit the voice limit", "Refactor the chat rows",
        "Speed up the listing", "Review team changes", "Ship the phone build", "Trim the snapshot",
    ]
}

#endif
