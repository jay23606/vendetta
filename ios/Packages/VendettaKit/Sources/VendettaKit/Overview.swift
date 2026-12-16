import Foundation

/// The overview's times as the plugin pages show them, as the shared kit
/// words them: how long ago, when a run comes up, and when a task is due.
/// Named zones stay here: the kit takes their offsets.
public enum Overview {
    static func ms(_ date: Date) -> Int64 { Int64((date.timeIntervalSince1970 * 1000).rounded(.down)) }
    static func offset(_ zone: TimeZone, at ms: Int64) -> Int64 {
        Int64(zone.secondsFromGMT(for: Date(timeIntervalSince1970: TimeInterval(ms) / 1000))) * 1000
    }

    /// How long ago, briefly; nothing when the time is unknown.
    public static func ago(_ ms: Int64, now: Date = Date()) -> String {
        wordsAgo(ms: ms, nowMs: Int64(now.timeIntervalSince1970 * 1000))
    }

    /// A coming time: the hour today, else its day too, and how soon.
    public static func when(_ ms: Int64, now: Date = Date(), zone: TimeZone = .current) -> String {
        let nowMs = Self.ms(now)
        return overviewWhen(ms: ms, nowMs: nowMs, offsetMs: offset(zone, at: ms), nowOffsetMs: offset(zone, at: nowMs))
    }

    /// When a task of today is due: overdue, since its passed start, a time,
    /// or the whole day.
    public static func due(_ task: WireOverviewTask, zone: TimeZone = .current, now: Date = Date()) -> String {
        let nowMs = ms(now)
        return overviewTaskDue(
            overdue: task.overdue, deadline: task.deadline, allDay: task.all_day, dueMs: task.due_ms, nowMs: nowMs,
            offsetMs: offset(zone, at: task.due_ms ?? nowMs), nowOffsetMs: offset(zone, at: nowMs))
    }
}
