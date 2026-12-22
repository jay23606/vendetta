import SwiftUI
import UIKit
import VendettaKit

/// A chat's row. Line 1: its state, its title, then what is unread and how long ago. A middle line only
/// where it earns its place: what waits on the owner, or a finished chat's last words not read yet. The last
/// line says where it runs, in words, then its team or subagents and its changes. A settled, snoozed or
/// ended chat is line 1 alone. While a row is dragged, every row is its state and title.
struct TopicRow: View, Equatable {
    static func == (lhs: TopicRow, rhs: TopicRow) -> Bool {
        lhs.topic == rhs.topic && lhs.title == rhs.title && lhs.depth == rhs.depth && lhs.inProject == rhs.inProject
            && lhs.folded == rhs.folded && lhs.rule == rhs.rule
    }
    @Environment(AppModel.self) private var model
    @Environment(\.rowSize) private var size
    var topic: Topic
    var title: String
    /// How deep beneath a top-level chat: a member is indented under its manager.
    var depth = 0
    /// Under its project's heading, which says the project.
    var inProject = false
    /// A manager whose team shows beneath it: whether it is folded away.
    var folded: Bool? = nil
    /// The hairline under it: none under a section's last row.
    var rule = true
    /// The rows pad themselves (`RowSize.pad`); the list adds the side margins.
    static let insets = EdgeInsets(top: 0, leading: Quiet.Metrics.side, bottom: 0, trailing: Quiet.Metrics.side)
    /// A member's state sits under its manager's title.
    static func indent(depth: Int) -> CGFloat {
        depth == 0 ? 0 : Quiet.Metrics.icon + Quiet.Metrics.iconGap + 22 * CGFloat(min(depth, 4) - 1)
    }

    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1
    /// The times line up in a column of their own.
    @ScaledMetric(relativeTo: .footnote) private var timeWidth: CGFloat = 30

    /// Where a row's words start, past its icon.
    private var words: CGFloat { Quiet.Metrics.icon * min(scale, 2) + Quiet.Metrics.iconGap }

    var body: some View {
        // Its chat's feed holds what it shows, worked out when it changed: the row
        // redraws when its own look changes, not when any chat's does.
        let feed = model.feed(topic.id)
        let look = feed.look
        let shrunk = model.rowDrag?.shown == true
        VStack(alignment: .leading, spacing: size.lineGap) {
            first(feed, look, shrunk: shrunk)
            if !shrunk {
                Group {
                    if topic.master {
                        if let said = said(feed) { Text(said).secondLine().lineLimit(1) }
                    } else if !resting(look) {
                        if let ask = feed.words.ask {
                            Text(ask).secondLine(Quiet.ink).lineLimit(1)
                        } else if look.unread, look.state == .idle || look.state == .unknown, let said = said(feed) {
                            Text(said).secondLine().lineLimit(1)
                        }
                        last(feed)
                    }
                }
                .padding(.leading, words)
            }
        }
        .padding(.vertical, size.pad(shrunk: shrunk))
        .frame(maxWidth: .infinity, minHeight: shrunk ? 0 : size.minHeight, alignment: .leading)
        .rowRule(rule, leading: words)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityValue(spoken(feed, look))
    }

    /// Settled, snoozed or ended: nothing more to say than its name.
    private func resting(_ look: RowLook) -> Bool {
        look.state == .exited || topic.settled != nil || (topic.snoozedUntilMs ?? 0) > Int64(Date().timeIntervalSince1970 * 1000)
    }

    /// Its last words; nil while the line would only name its state.
    private func said(_ feed: ChatFeed) -> String? {
        let words = feed.lines.subtitle
        return words.isEmpty || words == feed.look.state.label ? nil : words
    }

    private func first(_ feed: ChatFeed, _ look: RowLook, shrunk: Bool) -> some View {
        HStack(spacing: Quiet.Metrics.iconGap) {
            if topic.master {
                Image(systemName: "crown")
                    .font(.system(size: 15 * min(scale, 2), weight: .medium))
                    .foregroundStyle(Quiet.ink2)
                    .frame(width: Quiet.Metrics.icon * min(scale, 2))
            } else {
                StateGlyph(state: look.state, size: Quiet.Metrics.icon)
            }
            HStack(spacing: 6) {
                if let picture = topic.picture { OwnPicture(picture: picture, size: 20) }
                Text(title)
                    .font(look.unread || look.state.waits ? Quiet.Fonts.rowTitleUnread : Quiet.Fonts.rowTitle)
                    .foregroundStyle(Quiet.ink)
                    .lineLimit(1)
                    .truncationMode(.tail)
                if topic.master, look.state != .idle, look.state != .exited { StateGlyph(state: look.state, size: 14) }
                if topic.muted {
                    Image(systemName: "bell.slash.fill")
                        .font(.system(size: 11 * min(scale, 2)))
                        .foregroundStyle(Quiet.faint)
                        .accessibilityLabel("Muted")
                        .accessibilityIdentifier("muted-\(topic.id)")
                }
                if !shrunk { busy(look.mark) }
                Spacer(minLength: 4)
                if !shrunk {
                    if look.unread {
                        Text(look.count ?? "1")
                            .font(Quiet.Fonts.count)
                            .foregroundStyle(topic.muted ? Quiet.muted : Quiet.readyInk)
                            .contentTransition(.numericText())
                            .fixedSize()
                            .accessibilityHidden(true)
                    }
                    if let waited = feed.right.waited {
                        Text(waited).font(Quiet.Fonts.time).foregroundStyle(Quiet.muted).lineLimit(1).fixedSize()
                            .frame(minWidth: timeWidth, alignment: .trailing)
                    }
                }
            }
        }
    }

    /// Where it runs, whole for its host; at the end who works with it, then what it changed.
    private func last(_ feed: ChatFeed) -> some View {
        HStack(spacing: 8) {
            PlaceLine(parts: feed.place, provider: provider, without: inProject ? [.project, .manager] : [.manager])
            Spacer(minLength: 0)
            HStack(spacing: 8) {
                if let team = feed.words.team {
                    HStack(spacing: 4) {
                        Text(team.text).foregroundStyle(team.tone.ink)
                        if let folded {
                            Image(systemName: "chevron.down")
                                .font(.system(size: 9, weight: .bold))
                                .foregroundStyle(Quiet.faint)
                                .rotationEffect(.degrees(folded ? -90 : 0))
                        }
                    }
                    .fixedSize()
                } else if let subagents = feed.words.subagents {
                    Text(subagents).foregroundStyle(Quiet.ink2).fixedSize()
                } else if !inProject, let manager = feed.place.first(where: { $0.kind == .manager }) {
                    Text(manager.text).foregroundStyle(Quiet.ink2).frame(maxWidth: 120, alignment: .trailing)
                }
                if let git = feed.right.git { Text(git).foregroundStyle(Quiet.muted).fixedSize() }
            }
            .font(Quiet.Fonts.time)
            .lineLimit(1)
        }
    }

    private func spoken(_ feed: ChatFeed, _ look: RowLook) -> String {
        guard !resting(look) else { return look.spoken }
        let place = feed.place.filter { !(inProject && $0.kind == .project) }.map(\.text).joined(separator: ", ")
        return [look.spoken, feed.words.ask, place, feed.words.team?.text ?? feed.words.subagents, feed.right.git]
            .compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: ". ")
    }

    private var provider: String {
        topic.provider ?? model.historyProvider(for: topic.id) ?? ""
    }

    /// After the title: a small spinner while its agent starts or the owner's change is on its way,
    /// a red warning once its start failed.
    @ViewBuilder
    private func busy(_ mark: RowLook.Mark?) -> some View {
        switch mark {
        case .start:
            RowStartMark(topic: topic)
        case .failed(let label):
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(Quiet.alarm)
                .accessibilityLabel(label)
        case .busy(let label):
            Spinner(color: Quiet.muted, lineWidth: 1.5).frame(width: 11, height: 11)
                .accessibilityLabel(label)
        case nil:
            EmptyView()
        }
    }
}

/// An agent in any list that is not the chat list: its state, its name and what the list adds after it; beneath,
/// where it runs and on what, then what else the list says of it.
struct AgentRow<Trailing: View, Detail: View>: View {
    @Environment(AppModel.self) private var model
    var topic: Topic?
    var title: String
    var state: AgentState
    /// For a conversation with no chat here: its picture, where it ran and its harness.
    var picture: ChatPicture? = nil
    var place: [PlacePart] = []
    var provider: String? = nil
    @ViewBuilder var trailing: Trailing
    @ViewBuilder var detail: Detail

    var body: some View {
        HStack(alignment: .top, spacing: Quiet.Metrics.iconGap) {
            Group {
                if topic?.master == true {
                    Image(systemName: "crown").font(.system(size: 15, weight: .medium)).foregroundStyle(Quiet.ink2)
                        .frame(width: Quiet.Metrics.icon)
                } else {
                    StateGlyph(state: state, size: Quiet.Metrics.icon)
                }
            }
            .frame(minHeight: 21)
            VStack(alignment: .leading, spacing: Quiet.Metrics.lineGap) {
                HStack(spacing: 6) {
                    if let picture = picture ?? topic?.picture { OwnPicture(picture: picture, size: 20) }
                    Text(title).font(Quiet.Fonts.rowTitle).foregroundStyle(Quiet.ink).lineLimit(1)
                    Spacer(minLength: 4)
                    trailing
                }
                HStack(spacing: 8) {
                    PlaceLine(
                        parts: topic.map { model.feed($0.id).place } ?? place,
                        provider: provider ?? topic?.provider ?? topic.flatMap { model.historyProvider(for: $0.id) })
                    Spacer(minLength: 0)
                    detail
                }
                .font(Quiet.Fonts.time)
                .foregroundStyle(Quiet.ink2)
                .lineLimit(1)
            }
        }
        .contentShape(Rectangle())
    }
}

extension AgentRow where Detail == EmptyView {
    init(topic: Topic, title: String? = nil, state: AgentState? = nil, @ViewBuilder trailing: () -> Trailing) {
        self.init(topic: topic, title: title ?? topic.title, state: state ?? topic.state, trailing: trailing) { EmptyView() }
    }
}

/// The picture the owner gave a chat, small, before its title; nothing for one Vendetta drew.
struct OwnPicture: View {
    var picture: ChatPicture
    var size: CGFloat

    var body: some View {
        switch picture {
        case .emoji(let emoji): Text(emoji).font(.system(size: size * 0.85)).accessibilityHidden(true)
        case .image(let id): PictureImage(id: id) { Quiet.paper3 }.frame(width: size, height: size).clipShape(Circle()).accessibilityHidden(true)
        case .generated: EmptyView()
        }
    }
}

extension AgentState {
    /// Waiting on the owner or on its usage limit: "Needs you".
    var waits: Bool { asks || self == .limited }
}

extension RowWords.Tone {
    /// The tone as words take it.
    var ink: Color {
        switch self {
        case .live: Quiet.liveInk
        case .ready: Quiet.readyInk
        case .ask: Quiet.askInk
        case .alarm: Quiet.alarmInk
        case .limit: Quiet.limitInk
        case .quiet: Quiet.ink2
        }
    }
}

/// Where a chat's agent runs, as an icon at the end of its row and its chat's title: its host;
/// out of reach, its worker, dimmed; a sandbox that is down, dimmed. The name is VoiceOver's.
struct HostIcon: View {
    @Environment(AppModel.self) private var model
    var topic: Topic

    /// What the row's host mark draws: an icon (a symbol or an emoji), how dim, and what VoiceOver reads.
    private struct Mark {
        var icon: String?
        var symbol: String
        var dim: Bool
        var label: String
        var id: String
    }

    private var mark: Mark? {
        if let away = model.unreachableWorker(topic) {
            return Mark(
                icon: model.listedWorkerIcon(away.id), symbol: "server.rack", dim: true,
                label: "On \(away.name), unreachable", id: "worker-mark-\(away.name)-unreachable")
        }
        if let sandbox = topic.sandbox, sandbox.dimmed {
            return Mark(icon: nil, symbol: "shippingbox", dim: true, label: sandbox.accessibilityLabel, id: "sandbox-mark")
        }
        if let place = model.place(of: topic) {
            return Mark(
                icon: place.sandbox ? nil : place.icon, symbol: place.symbol, dim: false,
                label: "On \(place.full)", id: "place-\(place.short)")
        }
        return nil
    }

    var body: some View {
        if let mark {
            Group {
                if let icon = mark.icon { WorkerGlyph(icon: icon, size: 13) } else { Image(systemName: mark.symbol) }
            }
            .font(.system(size: 13))
            .foregroundStyle(Quiet.muted)
            .opacity(mark.dim ? 0.8 : 1)
            .frame(width: 16, height: 16)
            .clipped()
            .fixedSize()
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(mark.label)
            .accessibilityIdentifier(mark.id)
        }
    }
}

extension FoldedTeams {
    /// Where this device keeps them, shared by the chat list and project screens.
    static let storageKey = "foldedTeams"
}

/// A manager's team in a list, folded or not: what the row's control shows
/// and what it does.
struct TeamFold {
    var folded: Bool
    /// What the strip says and counts, as the kit words it.
    var words: TeamFoldWords
    var toggle: () -> Void

    /// Nil for a chat with no members shown beneath it. `teams` are its section's (`TreeSection.teams`).
    init?(row: TreeRow, folded: Bool, teams: [String: TeamFoldWords.Pair], toggle: @escaping () -> Void) {
        guard !row.members.isEmpty, let pair = teams[row.id] else { return nil }
        self.folded = folded
        words = pair(folded: folded)
        self.toggle = toggle
    }

    var actionName: String { words.action }

    /// How many members it has, and when folded, which of them need the owner.
    var summary: String { words.summary }
}

/// Folds and unfolds a manager's team: a tap area over the end of its row's last line, where the team's words
/// and chevron are drawn. It sits beside the row's own tap, never under it.
struct TeamFoldButton: View {
    var team: TeamFold

    var body: some View {
        Button(action: team.toggle) {
            Color.clear.frame(width: 132, height: 36).contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(team.actionName)
        .accessibilityValue(team.summary)
        .accessibilityIdentifier("team-fold")
    }
}

/// VoiceOver reads a row as one element, so its team's control is also one
/// of the row's actions.
struct TeamFoldActions: ViewModifier {
    var team: TeamFold?

    func body(content: Content) -> some View {
        if let team {
            content
                .accessibilityAction(named: team.actionName, team.toggle)
                .accessibilityHint(team.summary)
        } else {
            content
        }
    }
}

/// The tag beside a member's name drawn anywhere but beneath its manager: the
/// manager's name. Nothing for the Master, a manager (its avatar's badge marks
/// it), an agent in no team, or one whose manager is unknown here.
struct TeamTagMark: View {
    @Environment(AppModel.self) private var model
    var topic: Topic?
    /// The manager it is drawn beneath, whom the member tag leaves out.
    var under: String? = nil
    var size: CGFloat? = nil
    /// Before the tag on a details line, after what is already there.
    var separated = false
    /// At the start of a second line, before what follows it there.
    var followed = false
    /// A tap on the member tag opens the managers' chats it names.
    var opens = true

    var body: some View {
        let topics = model.listing.topics
        if let topic, let tag = TeamTag.of(topic, in: topics, under: under) {
            let others = TeamTag.others(of: topic, in: topics, under: under)
            if separated { Text("·").foregroundStyle(Quiet.faint) }
            // In its first named manager's colour.
            TeamTagLabel(words: model.listing.words(tag), size: size, color: model.managerColor(id: others.first?.id))
                .modifier(OpensManagers(managers: opens ? others : []))
            if followed { Text("·").foregroundStyle(Quiet.faint) }
        }
    }
}

/// A chat header's member tag, which opens its manager's chat.
struct ManagerLink: View {
    @Environment(AppModel.self) private var model
    var topic: Topic
    /// After other text on its line, behind a dot.
    var separated = false
    /// The glyph in the manager's colour; off, muted like the words.
    var tinted = true

    var body: some View {
        if let tag = TeamTag.of(topic, in: model.listing.topics) {
            let others = TeamTag.others(of: topic, in: model.listing.topics)
            if separated { Text("·") }
            TeamTagLabel(words: model.listing.words(tag), color: tinted ? model.managerColor(id: others.first?.id) : nil, faintGlyph: !tinted)
                .modifier(OpensManagers(managers: others))
        }
    }
}

/// A member's tag opens its managers' chats: one at a tap, several from a
/// short list of their names. Inside a row that opens on a tap, the row
/// decides (`TagTapButton`): only a tap on the tag's drawn icon and words
/// opens a manager, using window coordinates resolved lazily at tap time so
/// scrolling never triggers geometry updates.
struct OpensManagers: ViewModifier {
    @Environment(AppModel.self) private var model
    @Environment(\.tagTargets) private var targets
    @Environment(\.chatModals) private var modals
    var managers: [Topic]
    @State private var choosing = false

    func body(content: Content) -> some View {
        if managers.isEmpty {
            content
        } else if let targets {
            let open = { openManagers() }
            content
                .background { TagTrackerView(targets: targets, open: open) }
                .accessibilityIdentifier("team-tag-managers")
        } else {
            content
                .contentShape(Rectangle())
                .onTapGesture { openManagers() }
                .accessibilityAddTraits(.isButton)
                .accessibilityHint(managers.count == 1 ? "Opens its manager's chat" : "Opens one of its managers' chats")
                .accessibilityIdentifier("team-tag-managers")
                .modifier(OptionalManagerChoice(hasHost: modals != nil, managers: managers, choosing: $choosing))
        }
    }

    private func openManagers() {
        Haptics.select()
        if managers.count == 1 {
            model.push(.topic(managers[0].id))
        } else if let modals {
            modals.dialog = .openManagers(managers)
        } else {
            choosing = true
        }
    }
}

private struct OptionalManagerChoice: ViewModifier {
    var hasHost: Bool
    var managers: [Topic]
    @Binding var choosing: Bool

    func body(content: Content) -> some View {
        if hasHost {
            content
        } else {
            content.modifier(ManagerChoice(managers: managers, choosing: $choosing))
        }
    }
}

private struct TagTrackerView: UIViewRepresentable {
    var targets: TagTargets
    var open: () -> Void

    func makeUIView(context: Context) -> TrackerView { TrackerView() }

    func updateUIView(_ uiView: TrackerView, context: Context) {
        uiView.targets = targets
        targets.tag = (.zero, open)
        targets.resolveFrame = { [weak uiView] in
            guard let uiView, uiView.window != nil else { return nil }
            return uiView.convert(uiView.bounds, to: nil)
        }
    }

    static func dismantleUIView(_ uiView: TrackerView, coordinator: ()) {
        uiView.targets?.tag = nil
        uiView.targets?.resolveFrame = nil
    }

    final class TrackerView: UIView {
        weak var targets: TagTargets?
        override init(frame: CGRect) {
            super.init(frame: frame)
            isUserInteractionEnabled = false
            backgroundColor = .clear
        }
        @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }
    }
}

private struct ManagerChoice: ViewModifier {
    @Environment(AppModel.self) private var model
    var managers: [Topic]
    @Binding var choosing: Bool

    func body(content: Content) -> some View {
        content.confirmationDialog("Open a Manager's Chat", isPresented: $choosing, titleVisibility: .visible) {
            ForEach(managers) { manager in
                Button(manager.title) { model.push(.topic(manager.id)) }
            }
        }
    }
}

/// Where a row's member tag is drawn, in the window's coordinates, so the
/// row can tell a tap on the tag from one beside it.
@MainActor final class TagTargets {
    var tag: (frame: CGRect, open: () -> Void)?
    var resolveFrame: (() -> CGRect?)?

    /// Opens the manager when the tap fell on the tag; otherwise does what the row does.
    func resolve(at point: CGPoint?, otherwise action: () -> Void) {
        if let point, let tag {
            let rect = resolveFrame?() ?? tag.frame
            if rect.contains(point) {
                tag.open()
                return
            }
        }
        action()
    }
}

private struct TagTargetsKey: EnvironmentKey {
    static let defaultValue: TagTargets? = nil
}

extension EnvironmentValues {
    var tagTargets: TagTargets? {
        get { self[TagTargetsKey.self] }
        set { self[TagTargetsKey.self] = newValue }
    }
}

/// A row that opens on a tap and leaves taps on its member tag to the tag:
/// exactly the tag's drawn bounds, nothing around them. One tap gesture
/// takes the whole row and its location decides, as a gesture on the tag
/// itself would also take taps beside it.
struct TagTapButton<Label: View>: View {
    var action: () -> Void
    @ViewBuilder var label: Label
    @State private var targets = TagTargets()

    var body: some View {
        label
            .environment(\.tagTargets, targets)
            .contentShape(Rectangle())
            .onTapGesture(coordinateSpace: .global) { point in
                targets.resolve(at: point, otherwise: action)
            }
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { action() }
    }
}

/// A row's Open Manager items: one manager's, or each of several by name.
struct ManagerMenuItems: View {
    @Environment(AppModel.self) private var model
    var topic: Topic?
    var under: String? = nil

    var body: some View {
        let managers = topic == nil ? [] : TeamTag.others(of: topic!, in: model.listing.topics, under: under)
        ForEach(managers) { manager in
            Button { model.push(.topic(manager.id)) } label: {
                Label(managers.count == 1 ? "Open Manager" : "Open \(manager.title)", systemImage: "person.2")
            }
            .accessibilityIdentifier("open-manager-\(manager.id)")
        }
    }
}

/// A member's team tag as drawn: its manager's name in muted text, after the
/// team glyph in the manager's colour. It keeps its room before the agent's
/// own name gives up any.
struct TeamTagLabel: View {
    var words: TeamTag.Words
    var size: CGFloat? = nil
    /// The manager's colour, the glyph's.
    var color: UInt32? = nil
    /// The glyph as muted as the words.
    var faintGlyph = false

    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: "person.2.fill").imageScale(.small).foregroundStyle(faintGlyph ? Quiet.muted : color.map(Quiet.project) ?? Quiet.faint)
            Text(words.drawn).foregroundStyle(Quiet.muted)
        }
        .font(size.map { .system(size: $0, weight: .medium) } ?? Quiet.Fonts.meta.weight(.medium))
        .lineLimit(1)
        // At most 24 characters: the agent's own name gives way first.
        .fixedSize()
        .layoutPriority(1)
        .accessibilityLabel(words.spoken)
        .accessibilityIdentifier("tag-member")
    }
}
