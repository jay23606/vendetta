import Foundation

/// The status activity's fleet as every presentation words and draws it: a
/// ring with one segment per agent in its state colour, "2 need you", and
/// "3 working · 2 ready · across 2 machines".
public struct LiveFleet: Equatable, Sendable {
    /// A run of agents in one state; `tone` is the state's colour: `alarm`
    /// (an approval waits), `ask` (a question), `live` (working), `accent` (ready).
    public struct Segment: Equatable, Sendable {
        public var tone: String
        public var count: Int
    }

    public let needs: Int
    public let working: Int
    public let ready: Int
    public let machines: Int
    /// In the ring's order: approvals, questions, working, ready.
    public let segments: [Segment]

    public init(_ summary: LiveContent.Summary?) {
        let summary = summary ?? .init(needs: 0, working: 0)
        needs = max(summary.needs, 0)
        working = max(summary.working, 0)
        ready = max(summary.ready ?? 0, 0)
        machines = max(summary.machines ?? 0, 0)
        let approvals = min(max(summary.approvals ?? 0, 0), needs)
        segments = [
            Segment(tone: "alarm", count: approvals), Segment(tone: "ask", count: needs - approvals),
            Segment(tone: "live", count: working), Segment(tone: "accent", count: ready),
        ].filter { $0.count > 0 }
    }

    /// Agents in the ring.
    public var total: Int { segments.reduce(0) { $0 + $1.count } }

    /// "2 need you", "1 needs you", else what is going on.
    public var headline: String {
        if needs > 0 { return needs == 1 ? "1 needs you" : "\(needs) need you" }
        if working > 0 { return "\(working) working" }
        if ready > 0 { return "\(ready) ready" }
        return "All quiet"
    }

    /// The rest of the fleet: "3 working · 2 ready · across 2 machines"; with
    /// nothing needing the owner the headline already says what leads.
    public var subline: String? { subline(machines: true) }

    /// The same, with or without the machines, for a line that is short of width.
    public func subline(machines withMachines: Bool) -> String? {
        var parts: [String] = []
        // The headline names the first of these that is not zero.
        if needs > 0, working > 0 { parts.append("\(working) working") }
        if ready > 0, needs > 0 || working > 0 { parts.append("\(ready) ready") }
        if withMachines, machines > 1, total > 0 { parts.append("across \(machines) machines") }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// "atlas-api 2 · infra 1 · shop 1 · +2 more": plain text, no marks.
    public static func projectLine(_ projects: [LiveContent.ProjectCount]?, more: Int?) -> String? {
        var parts = (projects ?? []).filter { $0.count > 0 }.map { "\($0.name) \($0.count)" }
        if let more, more > 0, !parts.isEmpty { parts.append("+\(more) more") }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// The count the compact island shows beside the ring.
    public var count: Int { needs > 0 ? needs : working > 0 ? working : ready }
}
