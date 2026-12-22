import Foundation

/// A state as its icon draws it.
public enum LiveState: Equatable, Sendable {
    case question, approval, working, limited, quiet
}

/// The status activity's fleet as every presentation words it: "3 need you"
/// beside "12 working", else "12 working", else "Nothing running".
public struct LiveFleet: Equatable, Sendable {
    public let needs: Int
    public let working: Int
    public let approvals: Int
    /// Those of `needs` only out of usage.
    public let limited: Int

    public init(_ summary: LiveContent.Summary?) {
        needs = max(summary?.needs ?? 0, 0)
        working = max(summary?.working ?? 0, 0)
        approvals = min(max(summary?.approvals ?? 0, 0), needs)
        limited = min(max(summary?.limited ?? 0, 0), needs - approvals)
    }

    /// The headline's icon: an approval outranks a question, and both one that is only out of usage.
    public var state: LiveState {
        if approvals > 0 { return .approval }
        if needs > limited { return .question }
        if needs > 0 { return .limited }
        return working > 0 ? .working : .quiet
    }

    public var headline: String {
        if needs > 0 { return needs == 1 ? "1 needs you" : "\(needs) need you" }
        return working > 0 ? "\(working) working" : "Nothing running"
    }

    /// What goes on beside those that wait.
    public var aside: String? { needs > 0 && working > 0 ? "\(working) working" : nil }

    /// The number beside the icon in the island; none when nothing runs.
    public var count: Int? { needs > 0 ? needs : working > 0 ? working : nil }
}

/// Since when an agent waits: "since 09:26" by the phone's own clock, "since Mon" where that wasn't today,
/// "since 12 Dec" where the weekday would mean another week's.
public enum LiveSince {
    public static func words(_ ms: Int64, now: Date = Date(), locale: Locale = .autoupdatingCurrent, zone: TimeZone = .autoupdatingCurrent) -> String {
        let at = Date(timeIntervalSince1970: Double(ms) / 1000)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        let days = calendar.dateComponents([.day], from: calendar.startOfDay(for: at), to: calendar.startOfDay(for: now)).day ?? 0
        let style = Date.FormatStyle(locale: locale, calendar: calendar, timeZone: zone)
        return "since " + at.formatted(days <= 0 ? style.hour().minute() : days < 7 ? style.weekday(.abbreviated) : style.day().month(.abbreviated))
    }
}

/// Text shortened at a word: the text, then without its last word, the one
/// before it, and so on, each ending in "…". A break is a space, or after a
/// hyphen, underscore, or slash, as in project names.
public enum LiveWords {
    public static func candidates(_ text: String) -> [String] {
        var breaks: [String.Index] = []
        for index in text.indices where index != text.startIndex {
            if text[index] == " " || "-_/".contains(text[text.index(before: index)]) { breaks.append(index) }
        }
        var out = [text]
        for end in breaks.reversed() {
            var kept = String(text[..<end])
            while let last = kept.last, " ·/-_—,:…".contains(last) { kept.removeLast() }
            if !kept.isEmpty, !out.contains(kept + "…") { out.append(kept + "…") }
        }
        return out
    }
}

/// How much of what an ask says is drawn: all of it, or cut at some lines.
enum LiveAskWords: Hashable {
    case whole, cut(Int), none

    /// What it offers under these words: an approval's Allow only where all it allows can be read, and nothing
    /// under none of them.
    func answers(_ ask: LiveContent.Ask) -> [LiveContent.Option] {
        switch self {
        case .whole: ask.answers
        case .cut: ask.approval ? [] : ask.answers
        case .none: []
        }
    }
}

/// One way to draw the only agent that waits.
struct LiveSingleLayout: Hashable {
    let words: LiveAskWords
    /// The words at 13 pt, else 15.
    var small = false
    /// The last line: what went wrong with an answer, else the plans and who works.
    let foot: Bool

    /// The ways to try, the fullest first. What went wrong stays in every one; the words go before it.
    static func all(_ ask: LiveContent.Ask, failed: Bool, high: Bool) -> [Self] {
        let whole: [Self] = !ask.approval || ask.answers.isEmpty ? [] : (failed ? [true] : [true, false]).flatMap { foot in
            [false, true].map { .init(words: .whole, small: $0, foot: foot) }
        }
        if failed { return whole + [.cut(2), .cut(1), .none].map { .init(words: $0, foot: true) } }
        return whole + [.init(words: .cut(2), foot: true)] + (high ? [.init(words: .cut(1), foot: true)] : [])
            + [.cut(2), .cut(1)].map { .init(words: $0, foot: false) }
    }
}
