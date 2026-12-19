#if canImport(SwiftUI) && canImport(UIKit)
import SwiftUI
import UIKit

// The Live Activity's presentations. Each has one focal value, the count
// that needs the owner or the agent's timer, led by the activity's tint;
// everything else is a short title, one secondary line, and a thin bar.
// Numbers and timers use tabular digits, text drops whole words before it
// truncates, and colours are the app's quiet tones: needs you is ask, working
// is live, anything else the tone the agent chose.

/// The activity's shape and weight in one place, so the restyle changes these only.
public enum LiveStyle {
    public static let radius: CGFloat = 8
    public static let ringTrack = 0.18
    public static let buttonFill = 0.10
    public static let primaryFill = 0.20
}

/// The app's tones (Quiet.swift), light and dark; the island is always dark.
public enum LiveTone {
    static func pair(_ tone: String?) -> (UInt32, UInt32) {
        // The minimal style's desaturated state tones (Quiet.swift's): light, dark.
        switch tone {
        case "ask": (0xa8904c, 0xc4ab6a)
        case "alarm": (0xad6b5b, 0xc58676)
        case "ok", "live": (0x5a9271, 0x6fae86)
        case "muted": (0x86868b, 0x76767a)
        default: (0x6286ab, 0x86a6c6)
        }
    }

    public static func color(_ tone: String?) -> Color {
        let (light, dark) = pair(tone)
        return Color(UIColor { $0.userInterfaceStyle == .dark ? UIColor(rgb: dark) : UIColor(rgb: light) })
    }

    public static func island(_ tone: String?) -> Color { Color(UIColor(rgb: pair(tone).1)) }
}

extension UIColor {
    fileprivate convenience init(rgb: UInt32) {
        self.init(
            red: CGFloat((rgb >> 16) & 0xff) / 255, green: CGFloat((rgb >> 8) & 0xff) / 255,
            blue: CGFloat(rgb & 0xff) / 255, alpha: 1)
    }
}

/// What a presentation shows, decided once for all of them.
public struct LivePresentation {
    public enum Focus {
        case count(Int, label: String)
        case timer(LiveContent.Timer, label: String?)
        case fraction(Int, of: Int, label: String?)
        case glyph
    }

    public let focus: Focus
    public let title: String
    public let secondary: String?
    /// What made an agent activity, as a small line over its title.
    public let source: String?
    public let progress: LiveContent.Progress?
    public let symbol: String
    public let tone: String?
    /// The status activity's fleet, and the questions and approvals it answers.
    public let fleet: LiveFleet?
    public let asks: [LiveContent.Ask]
    /// A failure to answer, shown until the next push.
    public let failure: String?
    /// The status activity's projects as one line of text, shown when no ask waits.
    public let projectLine: String?
    /// The status activity's provider usage, under the rows.
    public let usage: [LiveContent.Usage]
    /// The provider critically low on usage, when nothing needs the owner:
    /// the compact island and minimal show it instead of the count.
    public let critical: LiveContent.Usage?

    public init(kind: LiveKind, content: LiveContent) {
        title = content.title
        source = kind == .agent ? content.source.flatMap { $0.trimmingCharacters(in: .whitespaces).isEmpty ? nil : $0 } : nil
        progress = content.progress
        fleet = kind == .status ? LiveFleet(content.summary) : nil
        asks = kind == .status ? Array((content.asks ?? []).prefix(2)) : []
        failure = kind == .status ? content.failure : nil
        projectLine = kind == .status ? LiveFleet.projectLine(content.projects, more: content.more) : nil
        usage = kind == .status ? content.usage ?? [] : []
        let lowest = usage.filter(\.critical).min { $0.left < $1.left }
        critical = (content.summary?.needs ?? 0) > 0 ? nil : lowest
        let symbolOK = content.icon.map { UIImage(systemName: $0) != nil } ?? false
        switch kind {
        case .status:
            let summary = content.summary ?? .init(needs: 0, working: 0)
            secondary = nil
            if summary.needs > 0 {
                focus = .count(summary.needs, label: "needs you")
                tone = (summary.approvals ?? 0) > 0 && (summary.approvals ?? 0) == summary.needs ? "alarm" : "ask"
                symbol = symbolOK ? content.icon! : "exclamationmark.bubble.fill"
            } else if summary.working > 0 {
                focus = .count(summary.working, label: "working")
                tone = "live"
                symbol = "circle.dotted"
            } else if let ready = summary.ready, ready > 0 {
                focus = .count(ready, label: "ready")
                tone = "accent"
                symbol = "checkmark.circle"
            } else {
                focus = .glyph
                tone = "muted"
                symbol = "checkmark"
            }
        case .agent, .command:
            tone = content.tone ?? content.status?.tone
            symbol = symbolOK ? content.icon! : "sparkles"
            if let timer = content.timer {
                focus = .timer(timer, label: content.status?.text)
            } else if let progress = content.progress {
                focus = .fraction(progress.value, of: progress.total, label: content.status?.text)
            } else {
                focus = .glyph
            }
            let counters = (content.counters ?? []).map { "\($0.label) \($0.value)" }
            secondary = content.subtitle ?? Self.join(counters)
        }
    }

    private static func join(_ parts: [String?]) -> String? {
        let parts = parts.compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// Whether the bar shows sets: few enough to count.
    var segmented: Bool { (progress?.total ?? 0) <= 12 }
}

extension LivePalette {
    /// The colour in either appearance; a project without one is muted.
    public static func color(_ color: Int?) -> Color {
        guard let color else { return LiveTone.color("muted") }
        return Color(UIColor { trait in
            let shown = Self.rgb(color, dark: trait.userInterfaceStyle == .dark)
            return UIColor(red: CGFloat(shown.r) / 255, green: CGFloat(shown.g) / 255, blue: CGFloat(shown.b) / 255, alpha: 1)
        })
    }

    /// The island is always dark.
    public static func island(_ color: Int?) -> Color {
        guard let color else { return LiveTone.island("muted") }
        let shown = Self.rgb(color, dark: true)
        return Color(red: Double(shown.r) / 255, green: Double(shown.g) / 255, blue: Double(shown.b) / 255)
    }

}

/// The ring: one segment per agent in its state colour (an approval, a
/// question, working, ready), a gap between them; past 24 agents the
/// segments merge into one arc per state. An empty fleet is a quiet track.
public struct LiveRing: View {
    let fleet: LiveFleet
    let size: CGFloat
    let island: Bool

    public init(_ fleet: LiveFleet, size: CGFloat, island: Bool = false) {
        self.fleet = fleet
        self.size = size
        self.island = island
    }

    private var width: CGFloat { max(2.5, size * 0.11) }

    public var body: some View {
        ZStack {
            if fleet.total == 0 {
                Circle().stroke(island ? Color.white.opacity(0.25) : Color.primary.opacity(LiveStyle.ringTrack), lineWidth: width)
            } else {
                ForEach(Array(arcs.enumerated()), id: \.offset) { _, arc in
                    Circle()
                        .trim(from: arc.from, to: arc.to)
                        .stroke(island ? LiveTone.island(arc.tone) : LiveTone.color(arc.tone),
                                style: StrokeStyle(lineWidth: width, lineCap: .butt))
                        .rotationEffect(.degrees(-90))
                }
            }
        }
        .padding(width / 2)
        .frame(width: size, height: size)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(fleet.headline)
    }

    /// The arcs as fractions of the circle: one per agent, or one per state.
    var arcs: [(tone: String, from: CGFloat, to: CGFloat)] {
        let total = max(fleet.total, 1)
        let each = fleet.total <= 24
        let gap: CGFloat = each ? (fleet.total == 1 ? 0 : 0.035) : 0.02
        var out: [(String, CGFloat, CGFloat)] = []
        var at = 0
        for segment in fleet.segments {
            if each {
                for _ in 0..<segment.count {
                    out.append((segment.tone, CGFloat(at) / CGFloat(total) + gap / 2, CGFloat(at + 1) / CGFloat(total) - gap / 2))
                    at += 1
                }
            } else {
                out.append((segment.tone, CGFloat(at) / CGFloat(total) + gap / 2, CGFloat(at + segment.count) / CGFloat(total) - gap / 2))
                at += segment.count
            }
        }
        return out
    }
}

/// What builds an answer's button: the widget's draws an App Intent's, the
/// app's gallery a plain label. `Open` is a link either way.
public struct LiveAnswerButton {
    public var make: (LiveContent.Ask, LiveContent.Option, _ primary: Bool, _ island: Bool) -> AnyView
    public init(_ make: @escaping (LiveContent.Ask, LiveContent.Option, Bool, Bool) -> AnyView) { self.make = make }
}

private struct LiveAnswerButtonKey: EnvironmentKey {
    static let defaultValue = LiveAnswerButton { ask, option, primary, island in
        AnyView(LiveAnswerLabel(option.label, primary: primary, locked: ask.approval, island: island))
    }
}

extension EnvironmentValues {
    public var liveAnswerButton: LiveAnswerButton {
        get { self[LiveAnswerButtonKey.self] }
        set { self[LiveAnswerButtonKey.self] = newValue }
    }
}

/// An answer's label: a faint fill, the first one step stronger, never inverted; an approval's
/// Allow carries a lock, since Face ID gates it.
public struct LiveAnswerLabel: View {
    let title: String
    let primary: Bool
    let locked: Bool
    let island: Bool

    public init(_ title: String, primary: Bool, locked: Bool = false, island: Bool = false) {
        self.title = title
        self.primary = primary
        self.locked = locked
        self.island = island
    }

    public var body: some View {
        let ink = island ? Color.white : Color.primary
        HStack(spacing: 4) {
            if locked { Image(systemName: "faceid").font(.caption.weight(.semibold)) }
            Text(title).lineLimit(1)
        }
        .font(.subheadline.weight(.semibold))
        .foregroundStyle(ink)
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity, minHeight: 26)
        .background(
            ink.opacity(primary ? LiveStyle.primaryFill : LiveStyle.buttonFill),
            in: RoundedRectangle(cornerRadius: LiveStyle.radius, style: .continuous))
        .accessibilityIdentifier("live-answer-\(title)")
    }
}

/// The fleet's headline beside its ring on one line: "2 need you", then "3 working · 2 ready · across 2 machines", which drops whole words when the width is short.
struct LiveFleetHeader: View {
    let presentation: LivePresentation
    let island: Bool
    var ring: CGFloat = 36

    var body: some View {
        if let fleet = presentation.fleet {
            HStack(spacing: 10) {
                LiveRing(fleet, size: ring, island: island)
                LiveFleetText(fleet: fleet, island: island)
                Spacer(minLength: 0)
            }
        }
    }
}

/// "2 need you", then "3 working · 2 ready · across 2 machines" on the same
/// line; short of width, the machines go first, then the rest.
struct LiveFleetText: View {
    let fleet: LiveFleet
    let island: Bool

    var body: some View {
        HStack(spacing: 8) {
            Text(fleet.headline)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(island ? Color.white : Color.primary)
                .fixedSize()
            ViewThatFits(in: .horizontal) {
                sub(fleet.subline(machines: true))
                sub(fleet.subline(machines: false))
            }
        }
    }

    @ViewBuilder private func sub(_ text: String?) -> some View {
        if let text {
            Text(text).font(.caption).lineLimit(1).fixedSize(horizontal: true, vertical: false)
                .foregroundStyle(island ? Color.white.opacity(0.6) : Color.secondary)
        } else {
            EmptyView()
        }
    }
}

/// What the status shows when nothing waits: its projects as one line of
/// text, then usage.
struct LiveQuietLines: View {
    let presentation: LivePresentation
    let island: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let line = presentation.projectLine {
                LiveLine(line).font(.footnote)
                    .foregroundStyle(island ? Color.white.opacity(0.6) : Color.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            if !presentation.usage.isEmpty {
                LiveUsageLine(usage: presentation.usage, island: island)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

/// The status activity's questions and approvals: the first as a card with
/// its answers and Open, the second as one line with its Allow; a failure
/// to answer shows above them.
struct LiveAsks: View {
    let presentation: LivePresentation
    let island: Bool
    @Environment(\.liveAnswerButton) private var button

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let failure = presentation.failure {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill").font(.caption)
                    LiveLine(failure).font(.footnote.weight(.semibold))
                }
                .foregroundStyle(island ? LiveTone.island("alarm") : LiveTone.color("alarm"))
                .accessibilityIdentifier("live-failure")
            }
            // With a failure on top, one ask keeps the card under the lock screen's limit.
            ForEach(Array(presentation.asks.prefix(presentation.failure == nil ? 2 : 1).enumerated()), id: \.offset) { index, ask in
                if index == 0 { card(ask) } else { line(ask) }
            }
        }
    }

    private func tone(_ ask: LiveContent.Ask) -> Color {
        island ? LiveTone.island(ask.approval ? "alarm" : "ask") : LiveTone.color(ask.approval ? "alarm" : "ask")
    }

    private var faint: Color { island ? .white.opacity(0.6) : .secondary }

    private func wait(_ ask: LiveContent.Ask) -> some View {
        Group {
            if let since = ask.since { LiveClock(.init(starts: since), alignment: .trailing) }
        }
        .font(.caption.monospacedDigit())
        .foregroundStyle(faint)
    }

    /// The longest wait: who asks and for how long, what, then the answers and Open.
    private func card(_ ask: LiveContent.Ask) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 7) {
                LiveAskMark(approval: ask.approval).foregroundStyle(tone(ask))
                LiveLine(ask.agent).font(.subheadline.weight(.semibold))
                    .foregroundStyle(island ? Color.white : Color.primary)
                Spacer(minLength: 6)
                wait(ask)
            }
            if let text = ask.text {
                LiveLine(text).font(.footnote).foregroundStyle(faint)
            }
            HStack(spacing: 8) {
                ForEach(Array((ask.options ?? []).prefix(2).enumerated()), id: \.offset) { index, option in
                    // The first answer is the filled one.
                    button.make(ask, option, index == 0, island)
                }
                open(ask, primary: (ask.options ?? []).isEmpty)
            }
        }
    }

    /// A later wait, one line: the agent and what, with its Allow.
    private func line(_ ask: LiveContent.Ask) -> some View {
        HStack(spacing: 7) {
            LiveAskMark(approval: ask.approval).foregroundStyle(tone(ask))
            Group {
                let label = LiveLine(ask.text.map { "\(ask.agent) · \($0)" } ?? ask.agent)
                    .font(.footnote.weight(.medium))
                    .foregroundStyle(island ? Color.white : Color.primary)
                // Its own chat, not the first ask's the whole activity opens.
                if let url = ask.link { Link(destination: url) { label } } else { label }
            }
            Spacer(minLength: 6)
            if let option = ask.options?.first {
                button.make(ask, option, true, island).frame(width: 96)
            } else {
                open(ask, primary: false).frame(width: 64)
            }
        }
    }

    @ViewBuilder private func open(_ ask: LiveContent.Ask, primary: Bool) -> some View {
        if let url = ask.link {
            Link(destination: url) {
                LiveAnswerLabel("Open", primary: primary, island: island).fixedSize(horizontal: true, vertical: false)
            }
        }
    }
}

/// An ask's state mark, as the app's glyphs draw it: a diamond asks, a triangle
/// needs approval. Takes the colour of its foreground style.
struct LiveAskMark: View {
    let approval: Bool

    var body: some View {
        Group {
            if approval {
                LiveTriangle().frame(width: 9, height: 9)
            } else {
                Rectangle().frame(width: 7, height: 7).rotationEffect(.degrees(45))
            }
        }
        .frame(width: 10, height: 10)
    }
}

private struct LiveTriangle: Shape {
    func path(in rect: CGRect) -> Path {
        Path { path in
            path.move(to: CGPoint(x: rect.midX, y: rect.minY + rect.height * 0.04))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.minY + rect.height * 0.94))
            path.addLine(to: CGPoint(x: rect.minX, y: rect.minY + rect.height * 0.94))
            path.closeSubpath()
        }
    }
}

/// The status activity's usage, a row per window: one provider's weekly then
/// 5-hour window, or several providers' weekly ones. Each row is the provider
/// (named once), a thin bar of what is left, the percent left, and the window
/// with its reset, in columns that line up. Quiet unless under 20% left, then
/// in the attention tone. A reset far off shortens to its day when its time
/// does not fit.
struct LiveUsageLine: View {
    let usage: [LiveContent.Usage]
    let island: Bool

    var body: some View {
        Grid(alignment: .leading, horizontalSpacing: 6, verticalSpacing: 2) {
            ForEach(Array(usage.enumerated()), id: \.offset) { index, shown in
                GridRow {
                    Text(index == 0 || usage[index - 1].name != shown.name ? shown.name : "")
                        .foregroundStyle(faint)
                    bar(shown)
                    Text("\(shown.left)% left")
                        .monospacedDigit()
                        .fontWeight(shown.low ? .semibold : .regular)
                        .foregroundStyle(shown.low ? tint(shown) : (island ? Color.white : Color.primary))
                    ViewThatFits(in: .horizontal) {
                        window(shown, time: true)
                        window(shown, time: false)
                        Text("· \(shown.window)")
                    }
                    .foregroundStyle(faint)
                }
                .lineLimit(1)
            }
        }
        .font(.footnote)
    }

    private var faint: Color { island ? .white.opacity(0.6) : .secondary }

    private func tint(_ usage: LiveContent.Usage) -> Color {
        if usage.low { return island ? LiveTone.island("ask") : LiveTone.color("ask") }
        return island ? .white.opacity(0.45) : Color.primary.opacity(0.4)
    }

    private func bar(_ usage: LiveContent.Usage) -> some View {
        GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule().fill(island ? Color.white.opacity(0.16) : Color.primary.opacity(0.12))
                Capsule().fill(tint(usage))
                    .frame(width: proxy.size.width * min(max(Double(usage.left) / 100, 0), 1))
            }
        }
        .frame(width: 28, height: 3)
    }

    /// "· 5h resets 14:20", or past a day away "· wk resets Tue 09:00", else "· wk resets Tue".
    private func window(_ usage: LiveContent.Usage, time: Bool) -> Text {
        let now = Date()
        guard let at = usage.resets.map({ Date(timeIntervalSince1970: Double($0) / 1000) }), at > now else {
            return Text("· \(usage.window)")
        }
        let far = at.timeIntervalSince(now) > 20 * 3600
        let format: Date.FormatStyle = !far
            ? .dateTime.hour().minute()
            : time ? .dateTime.weekday(.abbreviated).hour().minute() : .dateTime.weekday(.abbreviated)
        return Text("· \(usage.window) resets \(at, format: format)").monospacedDigit()
    }
}

/// One line that drops whole words, with an ellipsis, before it would cut one.
public struct LiveLine: View {
    let text: String
    public init(_ text: String) { self.text = text }

    /// The text, then shorter at each word break, newest break first: a
    /// space, or after a hyphen, underscore, or slash, as in project names.
    private var candidates: [String] {
        var breaks: [String.Index] = []
        for index in text.indices where index != text.startIndex {
            let before = text[text.index(before: index)]
            if text[index] == " " || "-_/".contains(before) { breaks.append(index) }
        }
        var out = [text]
        for end in breaks.reversed() where out.count < 12 {
            var kept = String(text[..<end])
            while let last = kept.last, " ·/-_—,:".contains(last) { kept.removeLast() }
            if !kept.isEmpty, !out.contains(kept + "…") { out.append(kept + "…") }
        }
        return out
    }

    public var body: some View {
        ViewThatFits(in: .horizontal) {
            ForEach(candidates, id: \.self) { Text($0).lineLimit(1).fixedSize(horizontal: true, vertical: false) }
            Text(text).lineLimit(1)
        }
    }
}

/// A countdown to `ends` or a count-up from `starts`, run by the system, in a
/// frame as wide as its longest reading so it never shifts while it ticks.
public struct LiveClock: View {
    let timer: LiveContent.Timer
    let alignment: Alignment
    public init(_ timer: LiveContent.Timer, alignment: Alignment = .leading) {
        self.timer = timer
        self.alignment = alignment
    }

    private static func date(_ ms: Int64) -> Date { Date(timeIntervalSince1970: Double(ms) / 1000) }

    public var body: some View {
        let now = Date()
        if let ends = timer.ends {
            let end = Self.date(ends)
            let left = end.timeIntervalSince(now)
            if left <= 0 {
                Text("0:00").monospacedDigit().opacity(0.45)
            } else {
                frame(left >= 3600 ? "0:00:00" : left >= 600 ? "00:00" : "0:00") {
                    Text(timerInterval: now...end, countsDown: true)
                }
            }
        } else if let starts = timer.starts {
            frame(now.timeIntervalSince(Self.date(starts)) >= 3000 ? "0:00:00" : "00:00") {
                Text(Self.date(starts), style: .timer)
            }
        }
    }

    private func frame(_ widest: String, @ViewBuilder _ clock: () -> Text) -> some View {
        Text(widest).monospacedDigit().hidden()
            .overlay(alignment: alignment) {
                clock().monospacedDigit().lineLimit(1).multilineTextAlignment(alignment == .trailing ? .trailing : .leading)
            }
    }
}

/// The focal value: a large number or clock, its short label beneath.
struct LiveFocus: View {
    let presentation: LivePresentation
    let size: CGFloat
    let tint: Color

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            switch presentation.focus {
            case .count(let count, _):
                Text("\(count)").font(.system(size: size, weight: .semibold)).monospacedDigit()
            case .timer(let timer, _):
                LiveClock(timer).font(.system(size: size, weight: .semibold))
            case .fraction(let value, let total, _):
                HStack(alignment: .firstTextBaseline, spacing: 1) {
                    Text("\(value)").font(.system(size: size, weight: .semibold))
                    Text("/\(total)").font(.system(size: size * 0.5, weight: .semibold))
                }
                .monospacedDigit()
            case .glyph:
                Image(systemName: presentation.symbol)
                    .font(.system(size: size * 0.62, weight: .semibold))
                    .frame(height: size * 1.15)
            }
            if let label {
                Text(label).font(.caption.weight(.semibold)).lineLimit(1)
            }
        }
        .foregroundStyle(tint)
        .fixedSize()
    }

    private var label: String? {
        switch presentation.focus {
        case .count(_, let label): label
        case .timer(_, let label), .fraction(_, _, let label): label
        case .glyph: nil
        }
    }
}

/// Progress as a thin bar: one segment per set when there are few.
struct LiveBar: View {
    let progress: LiveContent.Progress
    let segmented: Bool
    let tint: Color
    let track: Color

    var body: some View {
        if segmented {
            HStack(spacing: 3) {
                ForEach(0..<max(progress.total, 1), id: \.self) { index in
                    Capsule().fill(index < progress.value ? tint : track)
                }
            }
            .frame(height: 4)
        } else {
            GeometryReader { proxy in
                ZStack(alignment: .leading) {
                    Capsule().fill(track)
                    Capsule().fill(tint).frame(width: proxy.size.width * progress.fraction)
                }
            }
            .frame(height: 4)
        }
    }
}

/// The lock screen's and the notification banner's presentation.
public struct LiveLockScreenView: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }

    public var body: some View {
        if presentation.fleet != nil { fleet } else { agent }
    }

    /// The status activity: the fleet's ring and counts, the longest waits
    /// with their answers, then usage.
    private var fleet: some View {
        VStack(alignment: .leading, spacing: 6) {
            LiveFleetHeader(presentation: presentation, island: false, ring: 22)
            if !presentation.asks.isEmpty || presentation.failure != nil {
                LiveAsks(presentation: presentation, island: false)
            }
            // The answers come first: projects and usage wait for room.
            if presentation.asks.isEmpty { LiveQuietLines(presentation: presentation, island: false) }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        // A lock-screen activity is clipped at about 160 pt: its text stops growing at the default size.
        .dynamicTypeSize(...DynamicTypeSize.large)
    }

    private var agent: some View {
        let tint = LiveTone.color(presentation.tone)
        return VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .center, spacing: 14) {
                LiveFocus(presentation: presentation, size: 40, tint: tint)
                VStack(alignment: .leading, spacing: 2) {
                    if let source = presentation.source {
                        LiveLine(source).font(.caption.weight(.medium)).foregroundStyle(.secondary)
                    }
                    LiveLine(presentation.title).font(.headline)
                    if let secondary = presentation.secondary {
                        LiveLine(secondary).font(.subheadline).foregroundStyle(.secondary)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            if let progress = presentation.progress {
                LiveBar(progress: progress, segmented: presentation.segmented, tint: tint, track: Color.primary.opacity(0.12))
            }
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 16)
    }
}

// The Dynamic Island, always dark: white text, the dark tones.

/// Expanded, leading: the focal value.
public struct LiveExpandedLeading: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        if let fleet = presentation.fleet {
            LiveRing(fleet, size: 22, island: true).padding(.leading, 6)
        } else {
            LiveFocus(presentation: presentation, size: 34, tint: LiveTone.island(presentation.tone))
                .padding(.leading, 6)
        }
    }
}

/// Expanded, trailing: the activity's glyph.
public struct LiveExpandedTrailing: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        // A glyph already leading is not repeated; the fleet's ring leads.
        if case .glyph = presentation.focus {
            EmptyView()
        } else if presentation.fleet != nil {
            EmptyView()
        } else {
            Image(systemName: presentation.symbol)
                .font(.title3.weight(.semibold))
                .foregroundStyle(LiveTone.island(presentation.tone))
                .padding(.trailing, 6)
        }
    }
}

/// Expanded, center: the status's headline and counts, else the title and the secondary line.
public struct LiveExpandedCenter: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        Group {
            if let fleet = presentation.fleet {
                LiveFleetText(fleet: fleet, island: true)
            } else {
                VStack(alignment: .leading, spacing: 2) {
                    if let source = presentation.source {
                        LiveLine(source).font(.caption.weight(.medium)).foregroundStyle(.white.opacity(0.6))
                    }
                    LiveLine(presentation.title).font(.headline).foregroundStyle(.white)
                    if let secondary = presentation.secondary {
                        LiveLine(secondary).font(.subheadline).foregroundStyle(.white.opacity(0.6))
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Expanded, bottom: the bar, when there is progress, and the status's questions, approvals, and usage.
public struct LiveExpandedBottom: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let progress = presentation.progress {
                LiveBar(
                    progress: progress, segmented: presentation.segmented,
                    tint: LiveTone.island(presentation.tone), track: .white.opacity(0.16)
                )
            }
            if !presentation.asks.isEmpty || presentation.failure != nil {
                LiveAsks(presentation: presentation, island: true)
            }
            if presentation.asks.isEmpty { LiveQuietLines(presentation: presentation, island: true) }
        }
        .padding(.horizontal, 6)
        .padding(.top, presentation.progress == nil && presentation.usage.isEmpty && presentation.asks.isEmpty && presentation.projectLine == nil ? 0 : 6)
        .dynamicTypeSize(...DynamicTypeSize.large)
    }
}

/// The symbol for usage critically low.
let liveUsageSymbol = "gauge.with.dots.needle.0percent"

/// Compact, leading: the fleet's ring, else the glyph in the activity's tint.
public struct LiveCompactLeading: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        if presentation.critical != nil {
            Image(systemName: liveUsageSymbol)
                .font(.callout.weight(.semibold))
                .foregroundStyle(LiveTone.island("ask"))
        } else if let fleet = presentation.fleet {
            LiveRing(fleet, size: 22, island: true)
        } else {
            Image(systemName: presentation.symbol)
                .font(.callout.weight(.semibold))
                .foregroundStyle(LiveTone.island(presentation.tone))
        }
    }
}

/// Compact, trailing: the focal number or clock; with usage critically low
/// and nothing needing the owner, the percent left instead.
public struct LiveCompactTrailing: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        Group {
            if let critical = presentation.critical {
                Text("\(critical.left)%").monospacedDigit()
            } else {
                focus
            }
        }
        .font(.callout.weight(.semibold))
        .foregroundStyle(LiveTone.island(presentation.critical != nil ? "ask" : presentation.tone))
    }

    @ViewBuilder private var focus: some View {
        Group {
            switch presentation.focus {
            case .count(let count, _): Text("\(count)").monospacedDigit()
            case .timer(let timer, _): LiveClock(timer, alignment: .trailing)
            case .fraction(let value, let total, _): Text("\(value)/\(total)").monospacedDigit()
            case .glyph: EmptyView()
            }
        }
    }
}

/// Minimal, beside another app's activity: the count that needs the owner,
/// else usage critically low, else the fleet's ring or the glyph.
public struct LiveMinimal: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        let tint = LiveTone.island(presentation.tone)
        if case .count(let count, _) = presentation.focus, presentation.tone == "ask" || presentation.tone == "alarm" {
            Text("\(count)").font(.callout.weight(.bold)).monospacedDigit().foregroundStyle(tint)
        } else if presentation.critical != nil {
            Image(systemName: liveUsageSymbol).font(.footnote.weight(.semibold)).foregroundStyle(LiveTone.island("ask"))
        } else if let fleet = presentation.fleet {
            LiveRing(fleet, size: 22, island: true)
        } else {
            Image(systemName: presentation.symbol).font(.footnote.weight(.semibold)).foregroundStyle(tint)
        }
    }
}
#endif
