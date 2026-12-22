#if canImport(SwiftUI) && canImport(UIKit)
import SwiftUI
import UIKit

// The Live Activity's presentations. Type is 17/600 for the headline, 15 for
// rows, 13 for details; numbers and timers use tabular digits; text gives up
// whole words before it truncates. The status activity leads with who needs
// the owner, then what each asks, then how much of each plan is used; an
// agent that waits alone leads with its own name.

/// The activity's shapes and distances in one place.
public enum LiveStyle {
    static let radius: CGFloat = 10
    static let buttonFill = 0.12
    static let primaryFill = 0.24
    static let margin: CGFloat = 16
    static let vertical: CGFloat = 12
    static let gap: CGFloat = 7
    static let icon: CGFloat = 18
    static let rowIcon: CGFloat = 15
    /// iOS clips a lock-screen activity at 160 pt.
    static let lockHeight: CGFloat = 160 - 2 * vertical
    /// What the expanded island has left beneath the camera.
    static let islandHeight: CGFloat = 100
}

/// What a presentation shows, decided once for all of them.
public struct LivePresentation {
    /// An agent activity's focal value.
    enum Focus {
        case timer(LiveContent.Timer, label: String?)
        case fraction(Int, of: Int, label: String?)
        case glyph
    }

    let focus: Focus
    let title: String
    let secondary: String?
    /// What made an agent activity, as a small line over its title.
    let source: String?
    let progress: LiveContent.Progress?
    let symbol: String
    public let tone: String?
    /// The status activity's fleet, and the questions and approvals it answers.
    let fleet: LiveFleet?
    let asks: [LiveContent.Ask]
    /// A failure to answer, shown until the next push.
    let failure: String?
    /// The status activity's plans.
    let usage: [LiveContent.Usage]
    /// The fullest plan from 95% used, when nothing needs the owner: the
    /// compact island and minimal show it instead of the count.
    let critical: LiveContent.Usage?

    public init(kind: LiveKind, content: LiveContent) {
        title = content.title
        let status = kind == .status
        let fleet = status ? LiveFleet(content.summary) : nil
        self.fleet = fleet
        source = kind == .agent ? content.source.flatMap { $0.trimmingCharacters(in: .whitespaces).isEmpty ? nil : $0 } : nil
        progress = content.progress
        asks = status ? Array((content.asks ?? []).prefix(2)) : []
        failure = status ? content.failure : nil
        usage = status ? content.usage ?? [] : []
        critical = fleet?.needs == 0 ? usage.filter(\.critical).max { $0.used < $1.used } : nil
        symbol = content.icon.flatMap { UIImage(systemName: $0) == nil ? nil : $0 } ?? "sparkles"
        tone = fleet?.state.tone ?? content.tone ?? content.status?.tone
        if let timer = content.timer {
            focus = .timer(timer, label: content.status?.text)
        } else if let progress = content.progress {
            focus = .fraction(progress.value, of: progress.total, label: content.status?.text)
        } else {
            focus = .glyph
        }
        let counters = (content.counters ?? []).map { "\($0.label) \($0.value)" }.joined(separator: " · ")
        secondary = content.subtitle ?? (counters.isEmpty ? nil : counters)
    }

    /// The one that needs the owner, when no other does.
    var single: LiveContent.Ask? { fleet?.needs == 1 && asks.count == 1 ? asks[0] : nil }

    /// The status activity with nothing running.
    public var isQuiet: Bool { fleet?.state == .quiet }

    /// Whether the bar shows sets: few enough to count.
    var segmented: Bool { (progress?.total ?? 0) <= 12 }
}

/// What builds an answer's button: the widget's draws an App Intent's, the
/// app's gallery a plain label. `Open` is a link either way.
public struct LiveAnswerButton {
    public var make: (LiveContent.Ask, LiveContent.Option, _ primary: Bool, _ island: Bool) -> AnyView
    public init(_ make: @escaping (LiveContent.Ask, LiveContent.Option, Bool, Bool) -> AnyView) { self.make = make }
}

private struct LiveAnswerButtonKey: EnvironmentKey {
    static let defaultValue = LiveAnswerButton { ask, option, primary, island in
        AnyView(LiveAnswerLabel(option.label, primary: primary, locked: ask.approval && primary, island: island))
    }
}

extension EnvironmentValues {
    public var liveAnswerButton: LiveAnswerButton {
        get { self[LiveAnswerButtonKey.self] }
        set { self[LiveAnswerButtonKey.self] = newValue }
    }
}

/// An answer's label: a faint fill, the first one step stronger; an approval's
/// Allow carries Face ID's sign.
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
        let ink = LiveTone.text(island: island)
        HStack(spacing: 5) {
            if locked { Image(systemName: "faceid").font(.footnote.weight(.semibold)) }
            LiveLine(title)
        }
        .font(.subheadline.weight(.semibold))
        .foregroundStyle(ink)
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity, minHeight: island ? 26 : 30)
        .background(
            ink.opacity(primary ? LiveStyle.primaryFill : LiveStyle.buttonFill),
            in: RoundedRectangle(cornerRadius: LiveStyle.radius, style: .continuous))
        .accessibilityIdentifier("live-answer-\(title)")
    }
}

/// Offers its content no more than `height`, so a `ViewThatFits` inside picks
/// what a surface of that height has room for.
struct LiveCap: Layout {
    let height: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        // The surface may offer less while it measures; the limit alone decides.
        subviews.first?.sizeThatFits(.init(width: proposal.width, height: height)) ?? .zero
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: .init(width: bounds.width, height: height))
    }
}

/// "3 need you" beside its state icon.
struct LiveHeadline: View {
    let fleet: LiveFleet
    let island: Bool

    var body: some View {
        HStack(spacing: island ? 7 : 8) {
            LiveStateIcon(state: fleet.state, size: LiveStyle.icon, island: island)
            // In the island it stays beside the camera, a little smaller where that is narrow.
            Text(fleet.headline).font(island ? .callout.weight(.semibold) : .headline).monospacedDigit().lineLimit(1)
                .minimumScaleFactor(island ? 0.8 : 1)
                .foregroundStyle(LiveTone.text(island: island))
        }
        .fixedSize(horizontal: !island, vertical: true)
        .accessibilityElement(children: .combine)
    }
}

/// "12 working" in grey, at the end of the headline's line.
struct LiveAside: View {
    let fleet: LiveFleet
    let island: Bool

    var body: some View {
        if let aside = fleet.aside {
            Text(aside).font(.footnote).monospacedDigit().lineLimit(1).fixedSize()
                .foregroundStyle(LiveTone.faint(island: island))
        }
    }
}

/// The status activity under its headline: what waits, then the plans. It
/// shows as much as the surface has room for, a plan from 80% used first.
struct LiveStatusBody: View {
    let presentation: LivePresentation
    let island: Bool

    private var asks: [LiveContent.Ask] { presentation.asks }
    private var high: Bool { presentation.usage.contains(where: \.high) }

    var body: some View {
        if let ask = presentation.single {
            LiveSingle(ask: ask, presentation: presentation, island: island)
        } else if asks.isEmpty {
            stack {
                if !presentation.usage.isEmpty { LiveUsageRows(usage: presentation.usage, island: island) }
            }
        } else {
            ViewThatFits(in: .vertical) {
                if asks.count == 1 {
                    if asks[0].approval, !asks[0].answers.isEmpty {
                        waiting(.whole, usage: true)
                        waiting(.whole, usage: false)
                    }
                    waiting(.cut(2), usage: true)
                    if high { waiting(.cut(1), usage: true) }
                    waiting(.cut(2), usage: false)
                    waiting(.cut(1), usage: false)
                } else {
                    // The island answers in place; the lock screen's rows open their chats.
                    if island { answered }
                    rows(usage: true)
                    rows(usage: false)
                }
                waiting(.cut(1), usage: false)
            }
        }
    }

    private func stack(@ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: island ? 5 : LiveStyle.gap) {
            if let failure = presentation.failure { LiveFailure(text: failure, island: island) }
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder private func strip(_ shown: Bool) -> some View {
        if shown, !presentation.usage.isEmpty { LiveUsageStrip(usage: presentation.usage, island: island) }
    }

    /// The longest wait with its answers.
    private func waiting(_ words: LiveAskWords, usage: Bool) -> some View {
        stack {
            VStack(alignment: .leading, spacing: 6) {
                LiveAskRow(ask: asks[0], words: words, island: island)
                LiveAnswers(ask: asks[0], options: words.answers(asks[0]), island: island)
            }
            strip(usage)
        }
    }

    private func rows(usage: Bool) -> some View {
        stack {
            ForEach(Array(asks.enumerated()), id: \.offset) { _, ask in LiveAskRow(ask: ask, words: .cut(1), island: island) }
            strip(usage)
        }
    }

    /// The first with its answers, the second on one line with its own.
    private var answered: some View {
        stack {
            ViewThatFits(in: .horizontal) {
                if asks[0].approval, !asks[0].answers.isEmpty { first(.whole) }
                first(.cut(1))
            }
            // Clear of the island's rounded corner.
            LiveAskLine(ask: asks[1], island: island).padding(.trailing, 5)
        }
    }

    private func first(_ words: LiveAskWords) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            LiveAskRow(ask: asks[0], words: words, island: island)
            if asks[0].options?.isEmpty == false { LiveAnswers(ask: asks[0], options: words.answers(asks[0]), island: island) }
        }
    }
}

/// What went wrong with an answer.
struct LiveFailure: View {
    let text: String
    let island: Bool

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill").font(.footnote).frame(width: LiveStyle.icon)
            LiveLine(text).font(.footnote.weight(.semibold))
        }
        .foregroundStyle(LiveTone.ink("alarm", island: island))
        .accessibilityIdentifier("live-failure")
    }
}

/// The one agent that waits: its name, what it asks, its answers, and the plans with who works at the line's end.
/// In the island its icon, host and wait stand beside the camera, so its name has the whole line.
struct LiveSingle: View {
    let ask: LiveContent.Ask
    let presentation: LivePresentation
    let island: Bool

    private var high: Bool { presentation.usage.contains(where: \.high) }

    var body: some View {
        ViewThatFits(in: .vertical) {
            if ask.approval, !ask.answers.isEmpty {
                card(.whole, foot: true)
                card(.whole, small: true, foot: true)
                card(.whole, foot: false)
                card(.whole, small: true, foot: false)
            }
            card(.cut(2), foot: true)
            if high || presentation.failure != nil { card(.cut(1), foot: true) }
            card(.cut(2), foot: false)
            card(.cut(1), foot: false)
        }
    }

    private func card(_ words: LiveAskWords, small: Bool = false, foot: Bool) -> some View {
        VStack(alignment: .leading, spacing: island ? 5 : 9) {
            LiveLink(url: ask.link) {
                VStack(alignment: .leading, spacing: 1) {
                    head
                    if let text = ask.text {
                        LiveAskText(text: text, words: words, small: small)
                            .foregroundStyle(LiveTone.text(island: island))
                            .padding(.leading, island ? 0 : LiveStyle.icon + 8)
                    }
                }
            }
            .accessibilityElement(children: .combine)
            LiveAnswers(ask: ask, options: words.answers(ask), island: island)
            if foot { self.foot }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var title: some View {
        LiveLine(ask.agent).font(.headline).foregroundStyle(LiveTone.text(island: island))
    }

    @ViewBuilder private var head: some View {
        if island {
            title.frame(maxWidth: .infinity, alignment: .leading)
        } else {
            HStack(spacing: 8) {
                LiveAskIcon(ask: ask, size: LiveStyle.icon, island: false)
                HStack(alignment: .firstTextBaseline, spacing: 0) {
                    // The name shortens; the host and the time never do.
                    title.layoutPriority(1)
                    if let host = ask.host { LiveHost(host: host, island: false).padding(.leading, 7) }
                    Spacer(minLength: 10)
                    if let since = ask.since { LiveWait(since: since, island: false) }
                }
            }
            .frame(height: 22)
        }
    }

    @ViewBuilder private var foot: some View {
        if let failure = presentation.failure {
            LiveFailure(text: failure, island: island)
        } else if !presentation.usage.isEmpty {
            LiveUsageStrip(usage: presentation.usage, aside: presentation.fleet?.aside, island: island)
        } else if let fleet = presentation.fleet {
            LiveAside(fleet: fleet, island: island)
        }
    }
}

/// An ask's state icon, named for VoiceOver.
struct LiveAskIcon: View {
    let ask: LiveContent.Ask
    let size: CGFloat
    let island: Bool

    var body: some View {
        LiveStateIcon(state: ask.approval ? .approval : .question, size: size, island: island)
            .accessibilityElement(children: .ignore).accessibilityLabel(ask.approval ? "Approval" : "Question")
            .frame(width: LiveStyle.icon)
    }
}

/// The machine an agent runs on, never cut.
struct LiveHost: View {
    let host: String
    let island: Bool

    var body: some View {
        Text(host).font(.footnote).lineLimit(1).foregroundStyle(LiveTone.faint(island: island)).fixedSize()
    }
}

/// What an ask says, as much of it as `words` draws.
struct LiveAskText: View {
    let text: String
    let words: LiveAskWords
    /// At 13 pt, else 15.
    var small = true

    var body: some View {
        Group {
            switch words {
            case .whole: Text(text).fixedSize(horizontal: false, vertical: true).multilineTextAlignment(.leading)
            case .cut(let lines): LiveText(text, lines: lines, height: small ? 18 : 20)
            }
        }
        .font(small ? .footnote : .subheadline)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// How much of what an ask says is drawn: all of it, or cut at some lines.
enum LiveAskWords {
    case whole, cut(Int)

    /// What it offers under these words: an approval's Allow only where all it allows can be read.
    func answers(_ ask: LiveContent.Ask) -> [LiveContent.Option] {
        if case .cut = self, ask.approval { return [] }
        return ask.answers
    }
}

/// Who asks, where, and for how long; beneath, what. It opens its own chat.
struct LiveAskRow: View {
    let ask: LiveContent.Ask
    let words: LiveAskWords
    let island: Bool

    var body: some View {
        LiveLink(url: ask.link) {
            HStack(alignment: .top, spacing: 8) {
                LiveAskIcon(ask: ask, size: LiveStyle.rowIcon, island: island).frame(height: 20)
                VStack(alignment: .leading, spacing: 0) {
                    HStack(alignment: .firstTextBaseline, spacing: 10) {
                        ViewThatFits(in: .horizontal) {
                            if let host = ask.host {
                                HStack(alignment: .firstTextBaseline, spacing: 7) {
                                    title(Text(ask.agent)).fixedSize()
                                    LiveHost(host: host, island: island)
                                }
                            }
                            title(LiveLine(ask.agent))
                        }
                        // What it asks decides whether the row fits, never its name, which shortens.
                        .frame(minWidth: 0, idealWidth: 0, maxWidth: .infinity, alignment: .leading)
                        if let since = ask.since { LiveWait(since: since, island: island) }
                    }
                    if let text = ask.text {
                        LiveAskText(text: text, words: words).foregroundStyle(LiveTone.faint(island: island))
                    }
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    private func title(_ text: some View) -> some View {
        text.font(.subheadline.weight(.semibold)).lineLimit(1).foregroundStyle(LiveTone.text(island: island))
    }
}

/// A later wait on one line, its answer at the end: an approval's Allow where all it allows stands before it, else Open.
struct LiveAskLine: View {
    let ask: LiveContent.Ask
    let island: Bool
    @Environment(\.liveAnswerButton) private var button

    var body: some View {
        if ask.approval, let text = ask.text, let allow = ask.answers.first {
            ViewThatFits(in: .horizontal) {
                line(text, allow: allow)
                line()
            }
        } else {
            line()
        }
    }

    private func line(_ text: String? = nil, allow: LiveContent.Option? = nil) -> some View {
        HStack(spacing: 8) {
            LiveLink(url: ask.link) {
                HStack(spacing: 8) {
                    LiveAskIcon(ask: ask, size: LiveStyle.rowIcon, island: island)
                    LiveLine(ask.agent).font(.subheadline.weight(.semibold))
                        .foregroundStyle(LiveTone.text(island: island))
                        // Beside what it asks the name shortens first.
                        .frame(minWidth: 72, idealWidth: 72, maxWidth: .infinity, alignment: .leading)
                    if let text {
                        Text(text).font(.footnote).lineLimit(1).foregroundStyle(LiveTone.faint(island: island)).fixedSize()
                    }
                }
            }
            if let allow {
                button.make(ask, allow, true, island).fixedSize(horizontal: true, vertical: false)
            } else if let url = ask.link {
                Link(destination: url) { LiveAnswerLabel("Open", primary: false, island: island) }
                    .fixedSize(horizontal: true, vertical: false)
            }
        }
    }
}

/// An ask's answers, the first one stronger, and Open.
struct LiveAnswers: View {
    let ask: LiveContent.Ask
    let options: [LiveContent.Option]
    let island: Bool
    @Environment(\.liveAnswerButton) private var button

    var body: some View {
        let options = Array(options.prefix(2))
        HStack(spacing: 8) {
            ForEach(Array(options.enumerated()), id: \.offset) { index, option in
                button.make(ask, option, index == 0, island)
            }
            if let url = ask.link {
                Link(destination: url) { LiveAnswerLabel("Open", primary: options.isEmpty, island: island) }
                    .fixedSize(horizontal: !options.isEmpty, vertical: false)
            }
        }
    }
}

/// Its content as a link, or as it is without one.
struct LiveLink<Content: View>: View {
    let url: URL?
    @ViewBuilder let content: Content

    var body: some View {
        if let url { Link(destination: url) { content } } else { content }
    }
}

/// Since when an ask waits: a time of day, as a running "15:02" would read as one.
struct LiveWait: View {
    let since: Int64
    let island: Bool

    var body: some View {
        Text(LiveSince.words(since)).font(.footnote).monospacedDigit().lineLimit(1).fixedSize()
            .foregroundStyle(LiveTone.faint(island: island))
    }
}

/// How full a plan is: a bar on a visible track.
struct LiveMeter: View {
    let usage: LiveContent.Usage
    let island: Bool

    var body: some View {
        GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule().fill(LiveTone.track(island: island))
                Capsule().fill(LiveTone.color(usage.tone, island: island))
                    .frame(width: usage.used <= 0 ? 0 : max(6, proxy.size.width * min(Double(usage.used) / 100, 1)))
            }
        }
        .frame(height: 6)
        .accessibilityHidden(true)
    }
}

/// "72%", used, in the bar's colour once it is amber or red.
struct LivePercent: View {
    let usage: LiveContent.Usage
    let island: Bool

    var body: some View {
        Text("\(usage.used)%").monospacedDigit().fontWeight(.semibold).fixedSize()
            .foregroundStyle(usage.tone == "bar" ? LiveTone.text(island: island) : LiveTone.ink(usage.tone, island: island))
            .accessibilityLabel("\(usage.used)% used")
    }
}

/// A row per plan: "Claude week", its bar, "72%", and when it resets, in
/// columns that line up.
struct LiveUsageRows: View {
    let usage: [LiveContent.Usage]
    let island: Bool

    var body: some View {
        Grid(alignment: .leading, horizontalSpacing: 10, verticalSpacing: 5) {
            ForEach(Array(usage.enumerated()), id: \.offset) { _, plan in
                GridRow {
                    Text("\(plan.name) \(plan.window)").foregroundStyle(LiveTone.text(island: island)).fixedSize()
                    LiveMeter(usage: plan, island: island)
                    LivePercent(usage: plan, island: island).gridColumnAlignment(.trailing)
                    reset(plan).font(.footnote).foregroundStyle(LiveTone.faint(island: island)).fixedSize().gridColumnAlignment(.trailing)
                }
                .lineLimit(1)
                .accessibilityElement(children: .combine)
            }
        }
        .font(.subheadline)
    }

    /// "14:20", or more than 20 hours away "Wed 16:00"; nothing where it had passed as this was drawn.
    private func reset(_ plan: LiveContent.Usage) -> Text {
        let now = Date()
        guard let at = plan.resets.map({ Date(timeIntervalSince1970: Double($0) / 1000) }), at > now else { return Text("") }
        let time = Date.FormatStyle.dateTime.hour().minute()
        return Text(at, format: at.timeIntervalSince(now) > 20 * 3600 ? time.weekday(.abbreviated) : time).monospacedDigit()
    }
}

/// The plans on one line, each its name, a short bar, and its percent. Short
/// of width `aside` at its end goes, then the bars, then the emptier plans.
struct LiveUsageStrip: View {
    let usage: [LiveContent.Usage]
    var aside: String? = nil
    let island: Bool

    var body: some View {
        ViewThatFits(in: .horizontal) {
            if let aside {
                HStack(spacing: 0) {
                    line(usage, bars: true, named: false)
                    Spacer(minLength: 14)
                    Text(aside).monospacedDigit().foregroundStyle(LiveTone.faint(island: island)).fixedSize()
                }
            }
            ForEach((1...usage.count).reversed(), id: \.self) { count in
                line(kept(count), bars: true)
                line(kept(count), bars: false)
            }
        }
        .font(.footnote)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// The `count` plans to keep, those from 80% used first, in their own order.
    private func kept(_ count: Int) -> [LiveContent.Usage] {
        let first = usage.indices.sorted { (usage[$0].high ? 0 : 1, $0) < (usage[$1].high ? 0 : 1, $1) }.prefix(count)
        return first.sorted().map { usage[$0] }
    }

    /// Without `named`, a plan's name stands once before its windows.
    private func line(_ plans: [LiveContent.Usage], bars: Bool, named: Bool = true) -> some View {
        HStack(spacing: 14) {
            ForEach(Array(plans.enumerated()), id: \.offset) { index, plan in
                let again = !named && index > 0 && plans[index - 1].name == plan.name
                HStack(spacing: 6) {
                    Text(again ? plan.window : "\(plan.name) \(plan.window)")
                        .foregroundStyle(LiveTone.faint(island: island)).fixedSize()
                        .accessibilityLabel("\(plan.name) \(plan.window)")
                    if bars { LiveMeter(usage: plan, island: island).frame(width: 34) }
                    LivePercent(usage: plan, island: island)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .lineLimit(1)
    }
}

/// One line that drops whole words, with an ellipsis, before it would cut one.
public struct LiveLine: View {
    let text: String
    public init(_ text: String) { self.text = text }

    public var body: some View {
        ViewThatFits(in: .horizontal) {
            ForEach(LiveWords.candidates(text), id: \.self) { Text($0).lineLimit(1).fixedSize(horizontal: true, vertical: false) }
            Text(text).lineLimit(1)
        }
    }
}

/// The same over at most `lines` lines, each `height` tall.
struct LiveText: View {
    let text: String
    let lines: Int
    let height: CGFloat
    init(_ text: String, lines: Int, height: CGFloat) {
        self.text = text
        self.lines = lines
        self.height = height
    }

    var body: some View {
        if lines == 1 {
            LiveLine(text)
        } else {
            LiveCap(height: height * CGFloat(lines) + 1) {
                ViewThatFits(in: .vertical) {
                    ForEach(LiveWords.candidates(text), id: \.self) { Text($0).fixedSize(horizontal: false, vertical: true) }
                    Text(text).lineLimit(lines)
                }
            }
            // A link centres its words otherwise.
            .multilineTextAlignment(.leading)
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
            let gone = now.timeIntervalSince(Self.date(starts))
            frame(gone >= 9.5 * 3600 ? "00:00:00" : gone >= 3000 ? "0:00:00" : "00:00") {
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

/// An agent activity's focal value: a large clock or fraction, its short label beneath.
struct LiveFocus: View {
    let presentation: LivePresentation
    let size: CGFloat
    let island: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            switch presentation.focus {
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
                    .font(.system(size: size * 0.7, weight: .semibold))
                    .frame(height: size * 1.15)
            }
            if let label {
                Text(label).font(.footnote.weight(.semibold)).lineLimit(1)
            }
        }
        .foregroundStyle(LiveTone.ink(presentation.tone, island: island))
        .fixedSize()
    }

    private var label: String? {
        switch presentation.focus {
        case .timer(_, let label), .fraction(_, _, let label): label
        case .glyph: nil
        }
    }
}

/// An agent activity's words: what made it, its title, and one second line.
struct LiveAgentWords: View {
    let presentation: LivePresentation
    let island: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            if let source = presentation.source {
                LiveLine(source).font(.footnote).foregroundStyle(LiveTone.faint(island: island))
            }
            LiveLine(presentation.title).font(.headline).foregroundStyle(LiveTone.text(island: island))
            if let secondary = presentation.secondary {
                LiveLine(secondary).font(.subheadline).foregroundStyle(LiveTone.faint(island: island))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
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
            .frame(height: 6)
        } else {
            GeometryReader { proxy in
                ZStack(alignment: .leading) {
                    Capsule().fill(track)
                    Capsule().fill(tint).frame(width: proxy.size.width * progress.fraction)
                }
            }
            .frame(height: 6)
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
        Group {
            if let fleet = presentation.fleet { status(fleet) } else { agent }
        }
        .padding(.horizontal, LiveStyle.margin)
        .padding(.vertical, LiveStyle.vertical)
        // iOS clips the activity at 160 pt: its text stops growing at the default size.
        .dynamicTypeSize(...DynamicTypeSize.large)
    }

    private func status(_ fleet: LiveFleet) -> some View {
        VStack(alignment: .leading, spacing: LiveStyle.gap) {
            let single = presentation.single != nil
            if !single {
                HStack(spacing: 8) {
                    LiveHeadline(fleet: fleet, island: false)
                    Spacer(minLength: 0)
                    LiveAside(fleet: fleet, island: false)
                }
                .frame(height: 22)
            }
            LiveCap(height: LiveStyle.lockHeight - (single ? 0 : 22 + LiveStyle.gap)) {
                LiveStatusBody(presentation: presentation, island: false)
            }
        }
    }

    private var agent: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .center, spacing: 14) {
                LiveFocus(presentation: presentation, size: 38, island: false)
                LiveAgentWords(presentation: presentation, island: false)
            }
            if let progress = presentation.progress {
                LiveBar(
                    progress: progress, segmented: presentation.segmented,
                    tint: LiveTone.color(presentation.tone), track: LiveTone.track(island: false))
            }
        }
    }
}

// The Dynamic Island, always dark: white text, the dark tones.

/// Expanded, leading: the status's headline beside the camera, the host of the one that waits, or the focal value.
public struct LiveExpandedLeading: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        Group {
            if let ask = presentation.single {
                HStack(spacing: 7) {
                    LiveAskIcon(ask: ask, size: LiveStyle.icon, island: true)
                    if let host = ask.host { LiveHost(host: host, island: true) }
                }
                .frame(height: 22)
                .accessibilityElement(children: .combine)
            } else if let fleet = presentation.fleet {
                LiveHeadline(fleet: fleet, island: true)
            } else {
                LiveFocus(presentation: presentation, size: 34, island: true)
            }
        }
        .padding(.leading, 6)
        .dynamicTypeSize(...DynamicTypeSize.large)
    }
}

/// Expanded, trailing: "12 working", since when the one waits, or the activity's glyph.
public struct LiveExpandedTrailing: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        Group {
            if let ask = presentation.single {
                if let since = ask.since { LiveWait(since: since, island: true).frame(height: 22) }
            } else if let fleet = presentation.fleet {
                LiveAside(fleet: fleet, island: true).frame(height: 22)
            } else if case .glyph = presentation.focus {
                // A glyph already leading is not repeated.
                EmptyView()
            } else {
                Image(systemName: presentation.symbol)
                    .font(.headline)
                    .foregroundStyle(LiveTone.color(presentation.tone, island: true))
            }
        }
        .padding(.trailing, 6)
        .dynamicTypeSize(...DynamicTypeSize.large)
    }
}

/// Expanded, center: an agent activity's title and its second line.
public struct LiveExpandedCenter: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        if presentation.fleet == nil {
            LiveAgentWords(presentation: presentation, island: true).dynamicTypeSize(...DynamicTypeSize.large)
        }
    }
}

/// Expanded, bottom: the bar, when there is progress, or what waits and the plans.
public struct LiveExpandedBottom: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        Group {
            if presentation.fleet != nil {
                LiveCap(height: LiveStyle.islandHeight) { LiveStatusBody(presentation: presentation, island: true) }
            } else if let progress = presentation.progress {
                LiveBar(
                    progress: progress, segmented: presentation.segmented,
                    tint: LiveTone.color(presentation.tone, island: true), track: LiveTone.track(island: true)
                )
                // Clear of the island's rounded corners.
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
            }
        }
        .padding(.horizontal, 6)
        .dynamicTypeSize(...DynamicTypeSize.large)
    }
}

/// A plan nearly used up, with nothing needing the owner: a gauge, or the
/// clock once it is out.
struct LiveCriticalIcon: View {
    let usage: LiveContent.Usage
    let size: CGFloat

    var body: some View {
        if usage.used >= 100 {
            LiveStateIcon(state: .limited, size: size, island: true)
        } else {
            Image(systemName: "gauge.with.dots.needle.100percent")
                .font(.system(size: size * 0.9, weight: .semibold))
                .foregroundStyle(LiveTone.color(usage.tone, island: true))
        }
    }

    static func tone(_ usage: LiveContent.Usage) -> String { usage.used >= 100 ? LiveState.limited.tone : usage.tone }
}

/// Compact, leading: the fleet's state, else the glyph in the activity's tint.
public struct LiveCompactLeading: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        if let critical = presentation.critical {
            LiveCriticalIcon(usage: critical, size: 19)
        } else if let fleet = presentation.fleet {
            // The count beside it says the headline; alone, the state does.
            LiveStateIcon(state: fleet.state, size: 19, island: true)
                .accessibilityElement(children: .ignore).accessibilityLabel(fleet.headline).accessibilityHidden(fleet.count != nil)
        } else {
            Image(systemName: presentation.symbol)
                .font(.callout.weight(.semibold))
                .foregroundStyle(LiveTone.color(presentation.tone, island: true))
        }
    }
}

/// Compact, trailing: the count, clock, or fraction; with a plan nearly used
/// up and nothing needing the owner, its percent used.
public struct LiveCompactTrailing: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        Group {
            if let critical = presentation.critical {
                Text("\(critical.used)%").foregroundStyle(LiveTone.color(LiveCriticalIcon.tone(critical), island: true))
            } else if let fleet = presentation.fleet {
                if let count = fleet.count { Text("\(count)").accessibilityLabel(fleet.headline) }
            } else {
                switch presentation.focus {
                case .timer(let timer, _): LiveClock(timer, alignment: .trailing)
                case .fraction(let value, let total, _): Text("\(value)/\(total)")
                case .glyph: EmptyView()
                }
            }
        }
        .font(.callout.weight(.semibold).monospacedDigit())
        .foregroundStyle(LiveTone.color(presentation.tone, island: true))
    }
}

/// Minimal, beside another app's activity: the state with its count, else a
/// plan nearly used up, else the glyph.
public struct LiveMinimal: View {
    let presentation: LivePresentation
    public init(kind: LiveKind, content: LiveContent) {
        presentation = LivePresentation(kind: kind, content: content)
    }
    public var body: some View {
        if let critical = presentation.critical {
            LiveCriticalIcon(usage: critical, size: 19)
        } else if let fleet = presentation.fleet {
            HStack(spacing: 2) {
                LiveStateIcon(state: fleet.state, size: fleet.count == nil ? 19 : 12, island: true)
                if let count = fleet.count {
                    Text("\(count)").font(.system(size: 13, weight: .bold)).monospacedDigit().fixedSize()
                        .foregroundStyle(LiveTone.color(presentation.tone, island: true))
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(fleet.headline)
        } else {
            Image(systemName: presentation.symbol).font(.footnote.weight(.semibold))
                .foregroundStyle(LiveTone.color(presentation.tone, island: true))
        }
    }
}
#endif
