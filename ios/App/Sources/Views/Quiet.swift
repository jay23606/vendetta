import VendettaKit
import SwiftUI
import UIKit

/// The app's tokens, the same colours as the web client's (`web/src/styles/tokens.css`).
/// Grounds step up from the screen to what is raised on it to fills; hairlines part them.
/// Colour means something: an agent's state, who wrote a message, what a tool call does, a change's lines.
/// Text tokens: `ink2` and `muted` meet 4.5:1 on paper and paper2 in both modes, `faint` 3:1.
enum Quiet {
    // MARK: Surfaces and ink

    /// The screen.
    static let paper = Color(uiColor: paperUI)
    static let paperUI = dynamicUI(0xffffff, 0x111214)
    /// Raised on it: cards, the message box, inset blocks.
    static let paper2 = Color(uiColor: paper2UI)
    static let paper2UI = dynamicUI(0xf5f6f8, 0x191b1e)
    /// Fills: a pressed row, a selected tab, a bar's track, code.
    static let paper3 = Color(uiColor: paper3UI)
    static let paper3UI = dynamicUI(0xeaecef, 0x26292d)
    /// Titles, what an agent says, values.
    static let ink = Color(uiColor: inkUI)
    static let inkUI = dynamicUI(0x15171b, 0xf3f4f6)
    /// Second lines, thinking, quotes, controls at rest.
    static let ink2 = Color(uiColor: ink2UI)
    static let ink2UI = dynamicUI(0x555b66, 0xa4a9b1)
    /// Times, counts and section labels.
    static let muted = Color(uiColor: mutedUI)
    static let mutedUI = dynamicUI(0x686f79, 0x868c95)
    /// What may be missed: a placeholder, a separator's dot.
    static let faint = Color(uiColor: faintUI)
    static let faintUI = dynamicUI(0x7b828c, 0x747a83)
    /// Hairlines.
    static let rule = Color(uiColor: ruleUI)
    static let ruleUI = dynamicUI(0x10141c, 0xffffff, alpha: (0.10, 0.085))
    /// A card's or a control's edge, and pending steps.
    static let rule2 = Color(uiColor: rule2UI)
    static let rule2UI = dynamicUI(0x10141c, 0xffffff, alpha: (0.16, 0.15))

    /// Bars carry no rule under or over them: the navigation bar and the tab bar separate by spacing alone.
    @MainActor static func flattenBars() {
        let bar = UINavigationBarAppearance()
        bar.configureWithDefaultBackground()
        bar.shadowColor = .clear
        let scrolled = UINavigationBarAppearance()
        scrolled.configureWithTransparentBackground()
        scrolled.shadowColor = .clear
        UINavigationBar.appearance().standardAppearance = bar
        UINavigationBar.appearance().compactAppearance = bar
        UINavigationBar.appearance().scrollEdgeAppearance = scrolled
        UINavigationBar.appearance().compactScrollEdgeAppearance = scrolled
        let tabs = UITabBarAppearance()
        tabs.configureWithDefaultBackground()
        tabs.shadowColor = .clear
        UITabBar.appearance().standardAppearance = tabs
        UITabBar.appearance().scrollEdgeAppearance = tabs
    }

    // MARK: State tones: a fill or a glyph takes the tone, words its ink

    static let live = Color(uiColor: liveUI)
    static let liveUI = dynamicUI(0x16955c, 0x3ecf8e)
    static let ready = Color(uiColor: readyUI)
    static let readyUI = dynamicUI(0x2f74e6, 0x5b9eff)
    static let ask = Color(uiColor: askUI)
    static let askUI = dynamicUI(0xd18a00, 0xf2b63c)
    static let alarm = Color(uiColor: alarmUI)
    static let alarmUI = dynamicUI(0xdc3f35, 0xff6a61)
    /// At its provider's usage limit: orange, apart from approval's red and a question's amber.
    static let limit = Color(uiColor: limitUI)
    static let limitUI = dynamicUI(0xcc5f12, 0xff9950)
    static let liveInk = Color(uiColor: liveInkUI)
    static let liveInkUI = dynamicUI(0x0f7a49, 0x3ecf8e)
    static let readyInk = Color(uiColor: readyInkUI)
    static let readyInkUI = dynamicUI(0x1f62d0, 0x5b9eff)
    static let askInk = Color(uiColor: askInkUI)
    static let askInkUI = dynamicUI(0x8f5e00, 0xf2b63c)
    static let alarmInk = Color(uiColor: alarmInkUI)
    static let alarmInkUI = dynamicUI(0xc9352b, 0xff6a61)
    static let limitInk = Color(uiColor: limitInkUI)
    static let limitInkUI = dynamicUI(0xb04e0a, 0xff9950)
    /// A sign cut into a filled tone.
    static let onTone = Color(uiColor: dynamicUI(0xffffff, 0x0b0c0e))

    // MARK: A chat's own colours

    /// What the owner wrote and links: always blue, so it is never read as a state.
    static let mine = Color(uiColor: mineUI)
    static let mineUI = dynamicUI(0x2f74e6, 0x5b9eff)
    /// The owner's card and its edge.
    static let ownerUI = dynamicUI(0xecf2fd, 0x1b2737)
    static let owner = Color(uiColor: ownerUI)
    static let ownerEdgeUI = dynamicUI(0x2f74e6, 0x5b9eff, alpha: (0.24, 0.34))
    static let ownerEdge = Color(uiColor: ownerEdgeUI)
    /// Inline code, set apart from the words around it.
    static let codeInkUI = dynamicUI(0x0c6b79, 0x7fd6e2)
    static let codeInk = Color(uiColor: codeInkUI)
    /// What a tool call does, by its icon: reads and searches, edits, the web, other agents, thinking.
    /// A command and anything else stay `ink2`: amber belongs to what needs the owner.
    static let kindReadUI = dynamicUI(0x2f74e6, 0x6aa8ff)
    static let kindEditUI = dynamicUI(0x16955c, 0x4fd39a)
    static let kindWebUI = dynamicUI(0x0d8594, 0x5cc9d9)
    static let kindAgentUI = dynamicUI(0xc2417c, 0xff8fbe)
    static let thinkingUI = dynamicUI(0x7a52dd, 0xb69cff)
    static let thinking = Color(uiColor: thinkingUI)

    static func kindUI(_ kind: ToolKind) -> UIColor {
        switch kind {
        case .read, .search: kindReadUI
        case .edit: kindEditUI
        case .web: kindWebUI
        case .agent: kindAgentUI
        case .terminal, .todo, .other: ink2UI
        }
    }

    /// Added and removed lines: their counts, and the grounds of the lines.
    static let addUI = liveInkUI
    static let removeUI = alarmInkUI
    static let add = Color(uiColor: addUI)
    static let remove = Color(uiColor: removeUI)
    static let diffAdd = Color(uiColor: diffAddUI)
    static let diffRemove = Color(uiColor: diffRemoveUI)
    static let diffAddUI = dynamicUI(0x16955c, 0x3ecf8e, alpha: (0.11, 0.13))
    static let diffRemoveUI = dynamicUI(0xdc3f35, 0xff6a61, alpha: (0.09, 0.13))

    static func tone(_ state: AgentState) -> Color {
        switch state {
        case .running, .teamWorking: live
        case .idle: ready
        case .question: ask
        case .approval: alarm
        case .limited: limit
        case .starting, .unknown, .exited: muted
        }
    }

    /// The tone as words take it.
    static func toneInk(_ state: AgentState) -> Color {
        switch state {
        case .running, .teamWorking: liveInk
        case .idle: readyInk
        case .question: askInk
        case .approval: alarmInk
        case .limited: limitInk
        case .starting, .unknown, .exited: muted
        }
    }

    // MARK: Type: text styles, so every one follows Dynamic Type

    enum Fonts {
        static let title = Font.title.weight(.bold)
        static let heading = Font.headline
        static let section = Font.footnote.weight(.semibold)
        static let rowTitle = Font.callout.weight(.medium)
        /// A row that needs the owner, or holds something unread.
        static let rowTitleUnread = Font.callout.weight(.semibold)
        static let rowSecondary = Font.subheadline
        /// Names about a thing: host, project, model, branch.
        static let meta = Font.footnote
        /// A key and value table's label and its value.
        static let label = Font.subheadline
        static let value = Font.subheadline
        /// Digits of one width for figures, times and counts; the code font is for code, commands and paths.
        static let figure = Font.subheadline.monospacedDigit()
        static let time = Font.footnote.monospacedDigit()
        static let count = Font.footnote.weight(.semibold).monospacedDigit()
        static let code = Font.system(.footnote, design: .monospaced)
        static let chip = Font.footnote.weight(.medium)
        /// A card's kicker: `Question`, `atlas-api · opus`, in the card's tone.
        static let kicker = Font.caption.weight(.semibold)
    }

    // MARK: Spacing and rows, in points

    enum Metrics {
        static let gutter: CGFloat = 20
        /// The margin at both sides of every screen that is not a chat.
        static let side: CGFloat = 16
        /// A list row's leading icon, its state or what it is, and where its words start after it.
        static let icon: CGFloat = 18
        static let iconGap: CGFloat = 12
        /// The room above a section's label.
        static let labelAbove: CGFloat = 14
        static let rowPad: CGFloat = 10
        static let lineGap: CGFloat = 3
        /// A row's leading mark: a monochrome circle with the state at its corner.
        static let mark: CGFloat = 40
        static let markNested: CGFloat = 32
        static let markGap: CGFloat = 12
        static let row1: CGFloat = 48
        static let row2: CGFloat = 68
        static let dockHeight: CGFloat = 54
        static let taskRow: CGFloat = 44
        static let sectionAbove: CGFloat = 24
        static let sectionBelow: CGFloat = 8
        static let hairline: CGFloat = 1
        static let ruledRow: CGFloat = 36
        static let stepPitch: CGFloat = 36
        static let stepMarker: CGFloat = 16
        static let insetPad: CGFloat = 12
        /// The small switch beside a title.
        static let controlRadius: CGFloat = 6
        static let insetRadius: CGFloat = 8
        static let chipRadius: CGFloat = 6
    }

    // MARK: Motion

    /// Expanding in place, cross-fades, and list changes: 150 ms ease-out, none with Reduce Motion.
    static func motion(_ reduceMotion: Bool) -> Animation? {
        reduceMotion ? nil : .easeOut(duration: 0.15)
    }

    private static func dynamicUI(_ light: UInt32, _ dark: UInt32, alpha: (light: CGFloat, dark: CGFloat) = (1, 1)) -> UIColor {
        UIColor {
            $0.userInterfaceStyle == .dark
                ? UIColor(rgb: dark).withAlphaComponent(alpha.dark) : UIColor(rgb: light).withAlphaComponent(alpha.light)
        }
    }
}

extension UIColor {
    fileprivate convenience init(rgb: UInt32) {
        self.init(
            red: CGFloat((rgb >> 16) & 0xff) / 255, green: CGFloat((rgb >> 8) & 0xff) / 255,
            blue: CGFloat(rgb & 0xff) / 255, alpha: 1)
    }
}

extension Animation {
    /// `Quiet.motion` where no view's environment is at hand, as in `withAnimation`.
    @MainActor static var quietMotion: Animation? {
        Quiet.motion(UIAccessibility.isReduceMotionEnabled)
    }
}

extension AgentState {
    /// The state's colour, the same as the terminal chooser's and the web client's.
    var tone: Color { Quiet.tone(self) }
}

// MARK: - State glyph

/// An agent's state, the web client's `StateGlyph`: one circle, its tone and its sign. A check is
/// ready, `?` asks, `!` needs approval, a clock waits for its usage limit. At work an arc turns, about
/// a dot when it is the manager's team that works; a starting agent's turns in grey, and one that is
/// gone leaves the circle. A new state cross-fades in.
struct StateGlyph: View {
    var state: AgentState
    var size: CGFloat = 16
    /// Monochrome counts tint only the states that need the owner.
    var tinted = true
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let size = size * min(scale, 2)
        ZStack {
            shape(size).id(state).transition(.opacity)
        }
        .frame(width: size, height: size)
        .animation(Quiet.motion(reduceMotion), value: state)
        .accessibilityElement()
        .accessibilityLabel(state.label)
    }

    private var color: Color { tinted || state.asks ? state.tone : Quiet.muted }

    @ViewBuilder private func shape(_ size: CGFloat) -> some View {
        switch state {
        case .idle, .question, .approval, .limited:
            Circle().fill(color)
            GlyphSign(state: state)
                .stroke(Quiet.onTone, style: StrokeStyle(lineWidth: size * 1.6 / 16, lineCap: .round, lineJoin: .round))
        case .running, .starting, .teamWorking:
            Circle().inset(by: size * 1.4 / 16).stroke(color.opacity(0.28), lineWidth: size * 2.4 / 16)
            GlyphArc(size: size, color: color)
            if state == .teamWorking {
                Circle().fill(color).frame(width: size * 5.2 / 16, height: size * 5.2 / 16)
            }
        case .unknown, .exited:
            Circle().inset(by: size * 1.4 / 16).stroke(color.opacity(0.7), lineWidth: size * 1.8 / 16)
        }
    }
}

/// The arc that turns while an agent works; it rests with Reduce Motion.
private struct GlyphArc: View {
    let size: CGFloat
    let color: Color
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var turning = false

    var body: some View {
        Circle().inset(by: size * 1.4 / 16)
            .trim(from: 0, to: 0.25)
            .stroke(color, style: StrokeStyle(lineWidth: size * 2.4 / 16, lineCap: .round))
            .rotationEffect(.degrees(turning ? 270 : -90))
            .animation(reduceMotion ? nil : .linear(duration: 1.1).repeatForever(autoreverses: false), value: turning)
            .onAppear { turning = !reduceMotion }
            .onChange(of: reduceMotion) { _, reduce in turning = !reduce }
    }
}

/// A state's sign on its disc, on a 16-unit square.
private struct GlyphSign: Shape {
    let state: AgentState

    func path(in rect: CGRect) -> Path {
        var path = Path()
        let unit = min(rect.width, rect.height) / 16
        func at(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: rect.minX + x * unit, y: rect.minY + y * unit) }
        switch state {
        case .idle:
            path.move(to: at(4.9, 8.2))
            path.addLine(to: at(7, 10.3))
            path.addLine(to: at(11.1, 5.9))
        case .question:
            path.move(to: at(6.1, 6.2))
            path.addArc(center: at(8, 6.1), radius: 1.95 * unit, startAngle: .degrees(178), endAngle: .degrees(60), clockwise: false)
            path.addQuadCurve(to: at(8, 9.25), control: at(8, 8.5))
            dot(&path, at(8, 11.6))
        case .approval:
            path.move(to: at(8, 4.2))
            path.addLine(to: at(8, 8.6))
            dot(&path, at(8, 11.4))
        case .limited:
            path.move(to: at(8, 4.6))
            path.addLine(to: at(8, 8))
            path.addLine(to: at(10.2, 9.5))
        case .running, .starting, .teamWorking, .unknown, .exited:
            break
        }
        return path
    }

    /// The sign's stop: a stroke of no length, which its round caps make a dot.
    private func dot(_ path: inout Path, _ point: CGPoint) {
        path.move(to: point)
        path.addLine(to: CGPoint(x: point.x + 0.01, y: point.y))
    }
}

/// The running dot's breath, the only motion that never stops; still with Reduce Motion.
struct QuietPulse: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var dim = false

    func body(content: Content) -> some View {
        content
            .opacity(dim ? 0.7 : 1)
            .animation(reduceMotion ? nil : .easeInOut(duration: 0.9).repeatForever(autoreverses: true), value: dim)
            .onAppear { dim = !reduceMotion }
            .onChange(of: reduceMotion) { _, reduce in dim = !reduce }
    }
}

// MARK: - Section label

/// How many agents of a project are in a state, for a section label's counts.
struct StateCount: Hashable {
    var state: AgentState
    var count: Int

    /// How many of `states` are in each state, in the kit's order (what needs the owner first),
    /// none for a state none is in.
    static func of(_ states: [AgentState]) -> [StateCount] {
        AgentState.counted.map { state in StateCount(state: state, count: states.filter { $0 == state }.count) }
            .filter { $0.count > 0 }
    }
}

/// Numbers beside their glyphs, both in the state's tone; exited and unknown stay grey.
struct GlyphCounts: View {
    var counts: [StateCount]

    var body: some View {
        HStack(spacing: 8) {
            ForEach(counts.filter { $0.count > 0 }, id: \.self) { item in
                HStack(spacing: 3) {
                    Text("\(item.count)")
                        .contentTransition(.numericText())
                        .fixedSize()
                    StateGlyph(state: item.state, size: 12)
                }
                .foregroundStyle(Quiet.toneInk(item.state))
            }
        }
        .font(Quiet.Fonts.count)
        .monospacedDigit()
        .lineLimit(1)
        .fixedSize()
    }
}

/// A quiet section heading: room above, a small semibold label, its counts and
/// menu at the trailing edge, and a hairline beneath. Folding stays with the caller.
struct SectionLabel<Trailing: View>: View {
    var title: String
    var counts: [StateCount] = []
    /// The room above it: less for a screen's first section, right under its bar.
    var above = Quiet.Metrics.sectionAbove
    @ViewBuilder var trailing: Trailing

    var body: some View {
        VStack(alignment: .leading, spacing: Quiet.Metrics.sectionBelow) {
            HStack(alignment: .center, spacing: 8) {
                Text(title)
                    .font(Quiet.Fonts.section)
                    .foregroundStyle(Quiet.muted)
                    .lineLimit(1)
                    .textCase(nil)
                    .layoutPriority(1)
                if !counts.isEmpty { GlyphCounts(counts: counts) }
                Spacer(minLength: 4)
                trailing
            }
            Hairline()
        }
        .padding(.top, above)
    }
}

extension SectionLabel where Trailing == EmptyView {
    init(title: String, counts: [StateCount] = []) {
        self.init(title: title, counts: counts) { EmptyView() }
    }
}

/// The `···` a section label's menu shows, with a full-size hit area.
struct SectionMenuLabel: View {
    var body: some View {
        Image(systemName: "ellipsis")
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(Quiet.muted)
            .frame(minWidth: 44, minHeight: 28)
            .contentShape(Rectangle())
            .accessibilityLabel("More")
    }
}

/// A one-pixel-weight rule across the available width.
struct Hairline: View {
    var color: Color = Quiet.rule

    var body: some View {
        Rectangle().fill(color).frame(height: Quiet.Metrics.hairline).accessibilityHidden(true)
    }
}

/// A list section's name and count, in grey: "Needs you 3". `open` draws its fold; folding stays with the caller.
struct ListLabel<Trailing: View>: View {
    var title: String
    var count: Int?
    var open: Bool?
    @ViewBuilder var trailing: Trailing

    init(_ title: String, count: Int? = nil, open: Bool? = nil, @ViewBuilder trailing: () -> Trailing) {
        self.title = title
        self.count = count
        self.open = open
        self.trailing = trailing()
    }

    var body: some View {
        HStack(spacing: 6) {
            Text(title).font(Quiet.Fonts.section).foregroundStyle(Quiet.muted).lineLimit(1).layoutPriority(1)
            if let count { Text("\(count)").font(Quiet.Fonts.time).foregroundStyle(Quiet.faint) }
            if let open {
                Image(systemName: "chevron.down")
                    .font(.system(size: 9, weight: .bold))
                    .foregroundStyle(Quiet.faint)
                    .rotationEffect(.degrees(open ? 0 : -90))
                    .accessibilityHidden(true)
            }
            Spacer(minLength: 4)
            trailing
        }
        .textCase(nil)
        .frame(minHeight: 28)
        .contentShape(Rectangle())
    }
}

extension ListLabel where Trailing == EmptyView {
    init(_ title: String, count: Int? = nil, open: Bool? = nil) {
        self.init(title, count: count, open: open) { EmptyView() }
    }
}

extension Section where Parent == ListLabel<EmptyView>, Content: View, Footer == EmptyView {
    /// A form's section under the app's own label.
    init(label: String, @ViewBuilder content: () -> Content) {
        self.init(content: content, header: { ListLabel(label) })
    }
}

/// A row that opens or sets something: an outline icon in the state column, its name, its value at the end.
struct IconRow<Trailing: View>: View {
    var title: String
    var symbol: String
    var rule: Bool
    @ViewBuilder var trailing: Trailing
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    init(_ title: String, symbol: String, rule: Bool = true, @ViewBuilder trailing: () -> Trailing) {
        self.title = title
        self.symbol = symbol
        self.rule = rule
        self.trailing = trailing()
    }

    var body: some View {
        let icon = Quiet.Metrics.icon * min(scale, 2)
        HStack(spacing: Quiet.Metrics.iconGap) {
            Image(systemName: symbol)
                .font(.system(size: 16 * min(scale, 2)))
                .foregroundStyle(Quiet.ink2)
                .frame(width: icon)
                .accessibilityHidden(true)
            Text(title).font(Quiet.Fonts.rowTitle).foregroundStyle(Quiet.ink)
            Spacer(minLength: 8)
            trailing
        }
        .frame(minHeight: 48)
        .rowRule(rule, leading: icon + Quiet.Metrics.iconGap)
        .contentShape(Rectangle())
    }
}

/// The chevron at the end of a row that opens a screen.
struct RowChevron: View {
    var body: some View {
        Image(systemName: "chevron.right")
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(Quiet.faint)
            .accessibilityHidden(true)
    }
}

/// A size between the text styles, growing with the reader's text size as `style` does.
private struct SizedFont: ViewModifier {
    @ScaledMetric private var size: CGFloat
    var weight: Font.Weight

    init(size: CGFloat, weight: Font.Weight, style: Font.TextStyle) {
        _size = ScaledMetric(wrappedValue: size, relativeTo: style)
        self.weight = weight
    }

    func body(content: Content) -> some View { content.font(.system(size: size, weight: weight)) }
}

extension View {
    /// A row's middle line, 14 pt: what it asks, its last words, a thing's detail.
    func secondLine(_ ink: Color = Quiet.ink2, weight: Font.Weight = .regular) -> some View {
        secondFont(weight).foregroundStyle(ink)
    }

    /// The middle line's size alone, for words that bring their own ink.
    func secondFont(_ weight: Font.Weight = .regular) -> some View {
        modifier(SizedFont(size: 14, weight: weight, style: .subheadline))
    }

    /// A form on the app's page, its controls in ink. Its rows take `quietFormRows`.
    func quietForm() -> some View {
        scrollContentBackground(.hidden).background(Quiet.paper).tint(Quiet.ink)
    }

    /// The raised ground of a form's rows.
    func quietFormRows() -> some View {
        listRowBackground(Quiet.paper2).listRowSeparatorTint(Quiet.rule)
    }

    /// A screen's own title, 30 pt.
    func screenTitle() -> some View {
        modifier(SizedFont(size: 30, weight: .bold, style: .title)).foregroundStyle(Quiet.ink)
    }

    /// A list's own separator run on to the screen's edge, as `rowRule`'s does.
    func rowSeparatorToEdge() -> some View {
        alignmentGuide(.listRowSeparatorTrailing) { $0.width + Quiet.Metrics.side }
    }

    /// The hairline under a list row, from where its words start to the screen's edge.
    func rowRule(_ shown: Bool = true, leading: CGFloat = Quiet.Metrics.icon + Quiet.Metrics.iconGap) -> some View {
        overlay(alignment: .bottom) {
            if shown { Hairline().padding(.leading, leading).padding(.trailing, -Quiet.Metrics.side) }
        }
    }
}

/// A round button on a screen's own header, in the system's glass where it has it.
struct RoundButton: View {
    var label: String
    var symbol: String
    var action: () -> Void

    init(_ label: String, symbol: String, action: @escaping () -> Void) {
        self.label = label
        self.symbol = symbol
        self.action = action
    }

    var body: some View {
        Button {
            Haptics.select()
            action()
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 18, weight: .medium))
                .foregroundStyle(Quiet.ink)
                .frame(width: 44, height: 44)
                .modifier(RoundGlass())
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

private struct RoundGlass: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 26, *) {
            content.glassEffect(.regular.interactive(), in: Circle())
        } else {
            content.background(Quiet.paper2, in: Circle()).overlay(Circle().strokeBorder(Quiet.rule2, lineWidth: 1))
        }
    }
}

// MARK: - Meta line and chips

/// Names about a thing in one muted line: `atlas-api · opus · main`. Empty parts drop out.
struct MetaLine: View {
    var parts: [String?]

    init(_ parts: [String?]) { self.parts = parts }
    init(_ parts: String?...) { self.parts = parts }

    var text: String {
        parts.compactMap { $0?.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    var body: some View {
        Text(text)
            .font(Quiet.Fonts.meta)
            .foregroundStyle(Quiet.muted)
            .lineLimit(1)
            .truncationMode(.tail)
    }
}

/// A property shown, not a button: its icon and words, no outline or fill, so
/// it never reads as one. Interactive chips use `Chip`.
struct TagLabel: View {
    var text: String
    var symbol: String? = nil
    /// A provider whose mark leads the label.
    var provider: String? = nil

    init(_ text: String, symbol: String? = nil, provider: String? = nil) {
        self.text = text
        self.symbol = symbol
        self.provider = provider
    }

    var body: some View {
        HStack(spacing: 4) {
            if let symbol { Image(systemName: symbol).imageScale(.small) }
            if let provider { ProviderIcon(provider: provider).accessibilityHidden(true) }
            Text(text).lineLimit(1)
        }
        .font(Quiet.Fonts.chip)
        .foregroundStyle(Quiet.ink2)
        .fixedSize()
        .accessibilityElement(children: .combine)
    }
}

/// A small property chip on a control: outlined; filled only
/// when active.
struct Chip: View {
    var text: String
    var symbol: String? = nil
    var active = false
    /// A provider whose mark leads the chip.
    var provider: String? = nil

    init(_ text: String, symbol: String? = nil, active: Bool = false, provider: String? = nil) {
        self.text = text
        self.symbol = symbol
        self.active = active
        self.provider = provider
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Quiet.Metrics.chipRadius, style: .continuous)
        HStack(spacing: 4) {
            if let symbol { Image(systemName: symbol).imageScale(.small) }
            if let provider { ProviderIcon(provider: provider).accessibilityHidden(true) }
            Text(text).lineLimit(1)
        }
        .font(Quiet.Fonts.chip)
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .foregroundStyle(active ? Quiet.ink : Quiet.ink2)
        .background(active ? Quiet.paper3 : Color.clear, in: shape)
        .overlay(shape.strokeBorder(active ? Color.clear : Quiet.rule2, lineWidth: 1))
        .fixedSize()
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(active ? .isSelected : [])
    }
}

// MARK: - Key and value tables

/// One key and value: the label in muted sans at the leading edge, the value
/// in ink at the trailing edge, a hairline beneath. `mono` sets a figure, code,
/// or path in mono. Stacked at accessibility text sizes.
struct RuledRow<Value: View>: View {
    var label: String
    var mono = false
    var divider = true
    @ViewBuilder var value: Value
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(spacing: 0) {
            Group {
                if typeSize.isAccessibilitySize {
                    VStack(alignment: .leading, spacing: 2) {
                        labelText
                        styled(value)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    HStack(alignment: .center, spacing: 12) {
                        labelText
                        Spacer(minLength: 8)
                        styled(value)
                            .multilineTextAlignment(.trailing)
                            .layoutPriority(1)
                    }
                }
            }
            .padding(.vertical, 8)
            .frame(minHeight: Quiet.Metrics.ruledRow)
            if divider { Hairline() }
        }
        .accessibilityElement(children: .combine)
    }

    private func styled(_ value: Value) -> some View {
        value
            .font(mono ? Quiet.Fonts.figure : Quiet.Fonts.value)
            .monospacedDigit()
            .foregroundStyle(Quiet.ink)
    }

    private var labelText: some View {
        Text(label)
            .font(Quiet.Fonts.label)
            .foregroundStyle(Quiet.muted)
            .lineLimit(1)
    }
}

extension RuledRow where Value == Text {
    init(_ label: String, _ value: String, mono: Bool = false, divider: Bool = true) {
        self.label = label
        self.mono = mono
        self.divider = divider
        self.value = Text(value)
    }
}

/// Key and value rows stacked with no boxes around them.
struct RuledTable<Content: View>: View {
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
    }
}

/// A usage limit as a thin bar, with when it resets where that is known.
struct LimitBar: View {
    /// How much is used, from 0 to 1.
    var fraction: Double
    var resets: String? = nil

    var body: some View {
        let used = min(max(fraction, 0), 1)
        VStack(alignment: .trailing, spacing: 4) {
            Capsule()
                .fill(Quiet.rule)
                .frame(height: 3)
                .overlay(alignment: .leading) {
                    GeometryReader { geometry in
                        Capsule().fill(fill(used)).frame(width: geometry.size.width * used)
                    }
                }
            if let resets {
                Text(resets).font(Quiet.Fonts.meta).monospacedDigit().foregroundStyle(Quiet.muted)
            }
        }
        .accessibilityElement()
        .accessibilityLabel("\(Int((used * 100).rounded()))% used\(resets.map { ", \($0)" } ?? "")")
    }

    private func fill(_ used: Double) -> Color {
        used >= 0.95 ? Quiet.alarm : used >= 0.8 ? Quiet.ask : Quiet.ink
    }
}

extension Quiet {
    /// The room a time of day takes in a list's leading column: more where the clock says AM and PM.
    static let timeColumn: CGFloat =
        DateFormatter.dateFormat(fromTemplate: "j", options: 0, locale: .current)?.contains("a") == true ? 62 : 38
}

// MARK: - Status, unread, inset

/// A state's glyph and words in its tone, with no fill behind them: `◆ Asks: …`.
struct TintedStatus: View {
    var state: AgentState
    var text: String
    var lineLimit = 1
    /// Off where a mark beside it already shows the state.
    var glyph = true

    var body: some View {
        HStack(alignment: .center, spacing: 6) {
            if glyph { StateGlyph(state: state, size: 14) }
            Text(text)
                .font(Quiet.Fonts.rowSecondary)
                .foregroundStyle(Quiet.toneInk(state))
                .lineLimit(lineLimit)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Unread: a small dot before the title, in ink, grey for a muted chat.
struct UnreadDot: View {
    var muted = false

    var body: some View {
        Circle()
            .fill(muted ? Quiet.muted : Quiet.ink)
            .frame(width: 7, height: 7)
            .accessibilityHidden(true)
    }
}

/// How many are unread, as the kit words it (only from two): a small filled
/// count in ink mono, so it reads as unread messages rather than a total.
struct UnreadCount: View {
    var count: String?
    /// A muted chat's messages wait unannounced: grey figures.
    var muted = false

    var body: some View {
        if let count {
            Text(count)
                .font(Quiet.Fonts.count)
                .monospacedDigit()
                .foregroundStyle(muted ? Quiet.muted : Quiet.ink)
                .contentTransition(.numericText())
                .padding(.horizontal, 6)
                .padding(.vertical, 1)
                .background(Quiet.paper3, in: RoundedRectangle(cornerRadius: Quiet.Metrics.chipRadius, style: .continuous))
                .fixedSize()
                .accessibilityLabel("\(count) unread")
        }
    }
}

extension View {
    /// Set apart on the inset surface: a row's question, the owner's prompt.
    func quietInset() -> some View {
        padding(Quiet.Metrics.insetPad)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Quiet.paper2, in: RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous))
    }
}

/// A figure set large and light in tabular numerals, with a small label; muted once finished.
struct BigNumerals: View {
    var text: String
    var label: String? = nil
    var finished = false
    @ScaledMetric(relativeTo: .largeTitle) private var size: CGFloat = 48

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(text)
                .font(.system(size: size, weight: .light))
                .monospacedDigit()
                .foregroundStyle(finished ? Quiet.muted : Quiet.ink)
                .lineLimit(1)
                .minimumScaleFactor(0.5)
                .contentTransition(.numericText())
            if let label {
                Text(label).font(Quiet.Fonts.rowSecondary).foregroundStyle(finished ? Quiet.muted : Quiet.ink2)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

// MARK: - Step timeline

/// One step of a timeline.
struct QuietStep: Hashable {
    enum Status: Hashable { case done, current, pending, blocked, abandoned }
    var text: String
    var status: Status
}

extension QuietStep.Status {
    init(_ status: WirePlanStatus) {
        switch status {
        case .done: self = .done
        case .active: self = .current
        case .pending: self = .pending
        case .blocked: self = .blocked
        case .abandoned: self = .abandoned
        }
    }
}

/// A step's mark: a check disc when done, a turning arc when current,
/// hollow while pending, marked when blocked or abandoned.
struct StepMarker: View {
    var status: QuietStep.Status

    var body: some View {
        GeometryReader { geometry in
            let size = geometry.size.width
            ZStack {
                switch status {
                case .done:
                    Circle().fill(Quiet.ink2)
                    Image(systemName: "checkmark")
                        .font(.system(size: size * 0.5, weight: .bold))
                        .foregroundStyle(Quiet.paper)
                case .current:
                    Spinner(color: Quiet.live, lineWidth: 1.5)
                case .pending:
                    Circle().strokeBorder(Quiet.rule2, lineWidth: 1.5)
                case .blocked:
                    Circle().strokeBorder(Quiet.alarm, lineWidth: 1.5)
                    Text("!").font(.system(size: size * 0.6, weight: .bold)).foregroundStyle(Quiet.alarm)
                case .abandoned:
                    Circle().strokeBorder(Quiet.muted, lineWidth: 1.5)
                    Rectangle().fill(Quiet.muted).frame(width: size * 0.4, height: 1.5)
                }
            }
            .frame(width: size, height: size)
        }
        .accessibilityHidden(true)
    }
}

// MARK: - Rows

/// A row's leading mark: a monochrome symbol (provider, Master, project) or
/// the chat's picture in a neutral circle, with the state's glyph at its corner;
/// a manager's team badge takes that corner, and the state the top one.
struct RowMark: View {
    var state: AgentState?
    var symbol: String? = nil
    var picture: ChatPicture? = nil
    var size: CGFloat = Quiet.Metrics.mark
    var dimmed = false
    /// With no symbol or picture, the state's glyph alone, centred in the
    /// mark's column, with no circle behind it.
    var bare = false
    /// A project's or manager's colour: the circle takes its tile tint and
    /// the symbol its full colour. Nil keeps the neutral circle.
    var tint: Color? = nil
    var tile: Color? = nil
    /// A manager's team badge at the bottom corner, in this colour.
    var team: Color? = nil
    /// What VoiceOver reads for it; nil hides it, as the row says the rest.
    var label: String? = nil
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    var body: some View {
        let size = size * min(scale, 1.6)
        Group {
            if bare && symbol == nil && picture == nil && team == nil {
                Group {
                    if let state { StateGlyph(state: state, size: size * 0.35) }
                }
                .frame(width: size, height: size)
                .opacity(dimmed ? 0.7 : 1)
            } else {
                circled(size)
            }
        }
        .modifier(MarkLabel(label: label))
    }

    private func circled(_ size: CGFloat) -> some View {
        let filled = symbol != nil || picture != nil
        return ZStack(alignment: .bottomTrailing) {
            Circle()
                .fill(tile ?? Quiet.paper2)
                .overlay {
                    switch picture {
                    case .emoji(let emoji):
                        Text(emoji).font(.system(size: size * 0.5))
                    case .image(let id), .generated(let id):
                        PictureImage(id: id) { mark(size) }.clipShape(Circle())
                    case nil:
                        mark(size)
                    }
                }
                .frame(width: size, height: size)
                .opacity(dimmed ? 0.7 : 1)
            if let team {
                Image(systemName: "person.2.fill")
                    .font(.system(size: size * 0.17, weight: .bold))
                    .foregroundStyle(Quiet.paper)
                    .frame(width: size * 0.42, height: size * 0.42)
                    .background(Circle().fill(team))
                    .overlay(Circle().stroke(Quiet.paper, lineWidth: max(1.5, size * 0.05)))
                    .offset(x: size * 0.08, y: size * 0.08)
            } else if let state, filled {
                corner(state, size)
                    .offset(x: size * 0.08, y: size * 0.08)
            }
        }
        .overlay(alignment: .topTrailing) {
            if team != nil, let state, filled {
                corner(state, size)
                    .offset(x: size * 0.08, y: -size * 0.08)
            }
        }
    }

    /// The state's glyph at a corner of the circle.
    private func corner(_ state: AgentState, _ size: CGFloat) -> some View {
        StateGlyph(state: state, size: size * 0.32)
            .padding(size * 0.05)
            // A capsule: round behind a dot, and around the team glyph's width.
            .background(Capsule().fill(Quiet.paper))
    }

    @ViewBuilder private func mark(_ size: CGFloat) -> some View {
        if let symbol {
            Image(systemName: symbol)
                .font(.system(size: size * 0.4, weight: .medium))
                .foregroundStyle(tint ?? Quiet.ink2)
        } else if let state {
            StateGlyph(state: state, size: size * 0.35)
        }
    }
}

/// A mark VoiceOver reads by its label, or skips without one.
private struct MarkLabel: ViewModifier {
    var label: String?

    func body(content: Content) -> some View {
        if let label {
            content.accessibilityElement(children: .ignore).accessibilityLabel(label)
        } else {
            content.accessibilityHidden(true)
        }
    }
}

/// An agent's avatar, the same in its row and its chat's header: its picture (the owner's,
/// else the one Vendetta drew), else the Master's crown, else its state; a manager's on its
/// colour's tile, with the team badge at the bottom corner, green while its team works.
/// With `badges`, as a row draws it (`AvatarBadgesView`): its state as a ring, its harness
/// as a chip, and no team badge.
struct AgentMark: View {
    @Environment(AppModel.self) private var model
    var topic: Topic
    var state: AgentState?
    var symbol: String? = nil
    /// The picture to draw when its chat has none, such as its conversation's own.
    var picture: ChatPicture? = nil
    var size: CGFloat = Quiet.Metrics.mark
    var dimmed = false
    /// With nothing but its state to draw, that glyph alone, with no circle.
    var bare = true
    var badges: AvatarBadges? = nil
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    /// Whether it draws more than a bare state glyph: the header shows it only then.
    static func drawn(_ topic: Topic, symbol: String?) -> Bool {
        topic.manager || topic.picture != nil || symbol != nil
    }

    var body: some View {
        let picture = topic.picture ?? picture
        let manager = topic.manager
        let teamWorking = manager && state == .teamWorking
        let color = manager ? model.managerColor(topic) : nil
        if let badges {
            // The ring says the state: the middle keeps it only with nothing else to draw.
            RowMark(
                state: picture != nil || symbol != nil ? nil : state,
                symbol: symbol, picture: picture, size: size, dimmed: dimmed || badges.muted, bare: false,
                tile: color.map(Quiet.tile), label: manager ? "Manager" : nil)
                .overlay { AvatarBadgesView(badges: badges, state: state, size: size * min(scale, 1.6)) }
        } else {
            RowMark(
                // The badge's green says its team works; a picture's corner says nothing more.
                state: teamWorking && (picture != nil || symbol != nil) ? nil : state,
                symbol: symbol, picture: picture, size: size, dimmed: dimmed, bare: bare,
                tile: color.map(Quiet.tile),
                team: manager ? (teamWorking ? AgentState.teamWorking.tone : color.map(Quiet.project) ?? Quiet.muted) : nil,
                label: manager ? (teamWorking ? "Manager, team working" : "Manager") : nil)
        }
    }
}

/// How a row's avatar shows its status; the one place that decides it: its state as a ring
/// around it in the state's colour, and its harness as a small logo chip at the bottom
/// trailing corner.
struct AvatarBadgesView: View {
    var badges: AvatarBadges
    var state: AgentState?
    /// The avatar's side, scaled.
    var size: CGFloat

    var body: some View {
        let side = size * 0.42
        let line = max(2, size * 0.065)
        ZStack(alignment: .bottomTrailing) {
            if let state, state != .unknown {
                Circle()
                    .strokeBorder(state.tone, lineWidth: line)
                    .padding(-line - 1)
            }
            if !badges.provider.isEmpty {
                ProviderIcon(provider: badges.provider, size: side * 0.68)
                    .frame(width: side, height: side)
                    .background(Circle().fill(Quiet.paper))
                    .overlay(Circle().stroke(Quiet.rule2, lineWidth: 0.5))
                    .offset(x: size * 0.12, y: size * 0.12)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// What a row's avatar carries besides its picture: its harness's logo, and whether its
/// chat is muted, which dims the picture.
struct AvatarBadges: Equatable {
    /// The harness's logo; empty for none.
    var provider: String
    var muted = false
}

// MARK: - Floating menu

/// One thing a screen's floating menu offers: a place or an action.
struct DockItem: Identifiable, Hashable {
    var id: String
    var symbol: String
    var label: String
    /// The button's accessibility identifier, where a screen keeps an older one; else `menu-<id>`.
    var identifier: String? = nil
    /// A count beside it, such as agents needing the owner; 0 shows none.
    var badge = 0
    /// The count is only how many, not something asking: grey, not amber.
    var plainBadge = false
    /// A plugin's short figure in the badge's place, such as the busiest host's CPU; its badge then counts for nothing.
    var status: UiStatus? = nil
}

/// A place's status: its figure in mono, in its tone, a dot of that tone before it when it asks.
struct DockStatus: View {
    var status: UiStatus

    var body: some View {
        let tone = status.tone == "muted" ? Quiet.muted : (UiTone.color(status.tone) ?? Quiet.ink2)
        HStack(spacing: 5) {
            if status.dot { Circle().fill(tone).frame(width: 6, height: 6) }
            Text(status.text)
                .font(Quiet.Fonts.count).monospacedDigit()
                .foregroundStyle(tone)
                .contentTransition(.numericText())
                .animation(.dashboardMove, value: status.text)
        }
        .fixedSize()
    }
}

/// A count: amber where it asks for the owner, grey where it only counts.
struct DockBadge: View {
    var count: Int
    var plain = false

    var body: some View {
        Text("\(count)")
            .font(Quiet.Fonts.count.weight(.semibold)).monospacedDigit()
            .foregroundStyle(plain ? Quiet.ink2 : Quiet.paper)
            .padding(.horizontal, 4)
            .frame(minWidth: 16, minHeight: 16)
            .background(plain ? Quiet.paper3 : Quiet.ask, in: Capsule())
            .contentTransition(.numericText())
            .animation(.dashboardMove, value: count)
    }
}

/// A screen's options behind one round button at the bottom trailing corner:
/// pressed, they come out above it, each with its icon and name, the first
/// nearest the button; a tap outside or on the button again puts them away.
/// Closed, the button carries what the options count for the owner. The
/// screen keeps room at its bottom for the button.
struct FloatingMenu: ViewModifier {
    var items: [DockItem]
    /// The option that is the screen being shown, on a lighter ground.
    var selected: String? = nil
    /// Hidden while something else takes the bottom, such as choosing chats.
    var shown = true
    /// The button's accessibility identifier, one per screen, since a pushed screen's sits over the home screen's.
    var identifier = "menu"
    var select: (DockItem) -> Void
    @State private var open = false
    @ScaledMetric(relativeTo: .body) private var height = Quiet.Metrics.dockHeight

    func body(content: Content) -> some View {
        content
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if shown { Color.clear.frame(height: height + 6).allowsHitTesting(false) }
            }
            .overlay {
                if shown && !items.isEmpty {
                    ZStack(alignment: .bottomTrailing) {
                        if open {
                            Color.black.opacity(0.2)
                                .ignoresSafeArea()
                                .contentShape(Rectangle())
                                .onTapGesture { toggle(false) }
                                .accessibilityLabel("Close the menu")
                                .accessibilityAddTraits(.isButton)
                                .transition(.opacity)
                        }
                        VStack(alignment: .trailing, spacing: 10) {
                            if open {
                                ViewThatFits(in: .vertical) {
                                    options
                                    ScrollView { options }.scrollBounceBehavior(.basedOnSize).fixedSize(horizontal: true, vertical: false)
                                }
                                .transition(.move(edge: .bottom).combined(with: .opacity))
                            }
                            button
                        }
                        .padding(.trailing, Quiet.Metrics.gutter)
                        .padding(.bottom, 6)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
                }
            }
            .onChange(of: shown) { _, now in if !now { open = false } }
            .onDisappear { open = false }
    }

    private var options: some View {
        VStack(alignment: .trailing, spacing: 8) {
            ForEach(items.reversed()) { item in option(item) }
        }
        .padding(.top, 8)
    }

    private func option(_ item: DockItem) -> some View {
        Button {
            Haptics.select()
            toggle(false)
            select(item)
        } label: {
            HStack(spacing: 10) {
                if let status = item.status {
                    DockStatus(status: status)
                } else if item.badge > 0 {
                    DockBadge(count: item.badge, plain: item.plainBadge)
                }
                Text(item.label)
                    .font(Quiet.Fonts.rowTitle)
                    .foregroundStyle(Quiet.ink)
                    .lineLimit(1)
                QuietDockIcon(symbol: item.symbol).frame(width: 28)
            }
            .padding(.leading, 18)
            .padding(.trailing, 13)
            .frame(minHeight: height - 8)
            .background(item.id == selected ? Quiet.paper3 : Quiet.paper2, in: Capsule())
            .overlay(Capsule().stroke(Quiet.rule2, lineWidth: Quiet.Metrics.hairline))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(item.label)
        .accessibilityValue(item.status?.text ?? (item.badge > 0 ? "\(item.badge)" : ""))
        .accessibilityIdentifier(item.identifier ?? "menu-\(item.id)")
        .accessibilityAddTraits(item.id == selected ? .isSelected : [])
    }

    private var button: some View {
        // Closed, the counts that ask for the owner, else the plain ones; a place showing a status counts for none.
        let asking = items.filter { !$0.plainBadge && $0.status == nil }.map(\.badge).reduce(0, +)
        let counted = items.filter(\.plainBadge).map(\.badge).reduce(0, +)
        return Button {
            Haptics.select()
            toggle(!open)
        } label: {
            QuietDockIcon(symbol: "plus")
                .rotationEffect(.degrees(open ? 45 : 0))
                .frame(width: height, height: height)
                .background(open ? Quiet.paper3 : Quiet.paper2, in: Circle())
                .overlay(Circle().stroke(Quiet.rule2, lineWidth: Quiet.Metrics.hairline))
                .overlay(alignment: .topTrailing) {
                    if !open && asking > 0 {
                        DockBadge(count: asking).offset(x: 2, y: -2)
                    } else if !open && counted > 0 {
                        DockBadge(count: counted, plain: true).offset(x: 2, y: -2)
                    }
                }
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(open ? "Close the menu" : "Menu")
        .accessibilityValue(!open && asking > 0 ? "\(asking)" : "")
        .accessibilityIdentifier(identifier)
        .accessibilityAddTraits(open ? .isSelected : [])
    }

    private func toggle(_ to: Bool) {
        withAnimation(.quietMotion) { open = to }
    }
}

/// An icon in the floating menu, the size every bar button draws.
struct QuietDockIcon: View {
    var symbol: String

    var body: some View {
        Image(systemName: symbol)
            .font(.system(size: 19, weight: .medium))
            .foregroundStyle(Quiet.ink)
    }
}

// MARK: - Colour that means a project or a manager

extension Quiet {
    /// A board colour index (0 to 11) as the board draws it, in either mode.
    static func projectUI(_ index: UInt32) -> UIColor {
        UIColor { trait in
            let rgb = ProjectColor.rgb(index, dark: trait.userInterfaceStyle == .dark)
            return UIColor(rgb: UInt32(rgb.r) << 16 | UInt32(rgb.g) << 8 | UInt32(rgb.b))
        }
    }

    static func project(_ index: UInt32) -> Color {
        Color(uiColor: projectUI(index))
    }

    /// The ground of a project's or manager's tile: its colour at 8% over the
    /// page by day and 16% at night, the most that keeps every one of the 12
    /// glyphs at 3:1 on it (`COLOR-DECISIONS.md`).
    static func tile(_ index: UInt32) -> Color {
        Color(UIColor { trait in
            let dark = trait.userInterfaceStyle == .dark
            let rgb = ProjectColor.rgb(index, dark: dark)
            return UIColor(
                red: CGFloat(rgb.r) / 255, green: CGFloat(rgb.g) / 255, blue: CGFloat(rgb.b) / 255,
                alpha: dark ? 0.16 : 0.08)
        })
    }
}

/// A manager's own colour, the same on every device and on the web, as the
/// shared kit picks it (`crates/kit/src/colors.rs`).
enum ManagerColor {
    /// The board colour a manager's chat id picks, apart from its project's.
    static func index(key: String, projectColor: UInt32?) -> UInt32 {
        let picked = Picked(key: key, project: projectColor)
        if let known = lock.withLock({ known[picked] }) { return known }
        let index = VendettaKit.managerColor(chat: key, project: projectColor)
        lock.withLock {
            if known.count >= 1000 { known.removeAll() }
            known[picked] = index
        }
        return index
    }

    private struct Picked: Hashable {
        var key: String
        var project: UInt32?
    }

    /// Each manager's colour as asked: every manager's avatar asks as it draws.
    private static let lock = NSLock()
    nonisolated(unsafe) private static var known: [Picked: UInt32] = [:]
}

/// A project's mark beside its name: a short bar in its colour, grey while
/// the board has not given it one.
struct ProjectBar: View {
    var color: UInt32?
    var height: CGFloat = 14
    @ScaledMetric(relativeTo: .subheadline) private var scale: CGFloat = 1

    var body: some View {
        RoundedRectangle(cornerRadius: 1.5, style: .continuous)
            .fill(color.map(Quiet.project) ?? Quiet.rule2)
            .frame(width: 3, height: height * min(scale, 1.6))
            .accessibilityHidden(true)
    }
}

/// A project's Color submenu for its menus: the 12 board colours as named
/// swatches, the current one's checked; a pick applies at once.
struct ProjectColorMenu: View {
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var scheme
    var project: String
    /// Another person's shared project: their person name, which `canvas_color` takes.
    var person: String? = nil

    var body: some View {
        Menu {
            let current = model.projectColors[person.map { "\(project)@\($0)" } ?? project]
            ForEach(ProjectColor.all, id: \.self) { color in
                Button {
                    Task { await model.setProjectColor(project, person: person, color: color) }
                } label: {
                    Label {
                        Text(ProjectColor.name(color))
                    } icon: {
                        Image(uiImage: Self.swatch(color, dark: scheme == .dark, checked: current == color))
                            .renderingMode(.original)
                    }
                }
                .accessibilityAddTraits(current == color ? .isSelected : [])
                .accessibilityIdentifier("project-color-\(color)")
            }
        } label: {
            Label("Color", systemImage: "paintpalette")
        }
        .accessibilityIdentifier("project-color")
    }

    /// A round swatch of the colour as the board draws it in this mode, kept
    /// in its own colour in a menu; the project's current one has a check.
    static func swatch(_ color: UInt32, dark: Bool, checked: Bool = false) -> UIImage {
        UIGraphicsImageRenderer(size: CGSize(width: 26, height: 26)).image { context in
            let tint = ProjectColor.rgb(color, dark: dark)
            UIColor(red: CGFloat(tint.r) / 255, green: CGFloat(tint.g) / 255, blue: CGFloat(tint.b) / 255, alpha: 1).setFill()
            context.cgContext.fillEllipse(in: CGRect(x: 1, y: 1, width: 24, height: 24))
            if checked {
                let mark = UIBezierPath()
                mark.move(to: CGPoint(x: 7.5, y: 13.5))
                mark.addLine(to: CGPoint(x: 11.5, y: 17.5))
                mark.addLine(to: CGPoint(x: 18.5, y: 9))
                mark.lineWidth = 2.5
                mark.lineCapStyle = .round
                mark.lineJoinStyle = .round
                (dark ? UIColor.black : UIColor.white).setStroke()
                mark.stroke()
            }
        }.withRenderingMode(.alwaysOriginal)
    }
}

/// A harness as its declared logo, the dark one in dark mode when it has one,
/// fetched and cached by `HarnessLogos`; the generic agent icon for an id no
/// harness has, one without a logo, or while its logo loads. Its name is what
/// VoiceOver reads.
struct ProviderIcon: View {
    var provider: String
    /// The mark's side; by default about a caption's cap height, following the reader's text size.
    var size: CGFloat? = nil
    @ScaledMetric(relativeTo: .footnote) private var standard: CGFloat = 11
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var scheme

    /// The symbol every harness without a logo shows.
    static let generic = "cpu"

    /// A harness as a menu or picker item: its logo and its name.
    @ViewBuilder
    /// `detail`, a line under its name: why it cannot be picked.
    static func item(_ provider: String, in model: AppModel, title: String? = nil, detail: String? = nil) -> some View {
        let title = title ?? model.harnessName(provider)
        if let image = model.logos.menuImage(model.harnesses.harness(provider)) {
            Label { MenuItemText(title: title, detail: detail) } icon: { Image(uiImage: image) }
        } else {
            Label { MenuItemText(title: title, detail: detail) } icon: { Image(systemName: generic) }
        }
    }

    var body: some View {
        if !provider.isEmpty {
            let side = size ?? standard
            Group {
                if let image = model.logos.image(model.harnesses.harness(provider), dark: scheme == .dark) {
                    Image(uiImage: image)
                        .renderingMode(.original)
                        .resizable()
                        .interpolation(.high)
                        .scaledToFit()
                } else {
                    Image(systemName: Self.generic).resizable().scaledToFit()
                }
            }
            .frame(width: side, height: side)
            .task(id: HarnessLogos.blob(model.harnesses.harness(provider), dark: scheme == .dark)) {
                if let blob = HarnessLogos.blob(model.harnesses.harness(provider), dark: scheme == .dark) { model.logos.want(blob) }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(model.harnessName(provider))
            .accessibilityAddTraits(.isImage)
        }
    }
}

/// A row's project and provider where rows from several projects mix: the
/// project's bar, its name, and the provider's icon, then any other parts.
struct ProjectMeta: View {
    var project: String
    var color: UInt32?
    var provider: String = ""
    var extra: [String] = []

    var body: some View {
        HStack(alignment: .center, spacing: 5) {
            if !project.isEmpty {
                ProjectBar(color: color, height: 12)
                Text(project).lineLimit(1)
            }
            ProviderIcon(provider: provider)
            let rest = extra.filter { !$0.isEmpty }.joined(separator: " · ")
            if !rest.isEmpty { Text("· " + rest).lineLimit(1) }
        }
        .font(Quiet.Fonts.meta)
        .foregroundStyle(Quiet.muted)
        .accessibilityElement(children: .combine)
    }
}

/// A menu item's name, and under it, when given, a line on why it cannot be
/// picked: a menu shows a second text as the item's subtitle.
struct MenuItemText: View {
    var title: String
    var detail: String?

    var body: some View {
        Text(title)
        if let detail { Text(detail) }
    }
}

extension AgentState {
    /// Waiting on the owner (an approval or a question), read without crossing into the kit, as a row draws it.
    var asks: Bool { self == .approval || self == .question }
}
