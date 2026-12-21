import SwiftUI
import UIKit
import VendettaKit

/// A chat's row: one line, as the web's. Its avatar, whose corner shows the state; its title,
/// cut with "…"; and at the end its unread count, a bell when muted, and its harness and host
/// as icons. Its menu and its chat hold the rest. While a row is dragged, every row is its
/// avatar and title alone, smaller, so more of the list fits.
struct TopicRow: View, Equatable {
    static func == (lhs: TopicRow, rhs: TopicRow) -> Bool {
        lhs.topic == rhs.topic && lhs.title == rhs.title && lhs.icon == rhs.icon && lhs.depth == rhs.depth
            && lhs.projectName == rhs.projectName
    }
    @Environment(AppModel.self) private var model
    @Environment(\.rowSize) private var size
    var topic: Topic
    var title: String
    var icon: String?
    /// Its project's name, faint before its second line, in the By State list.
    var projectName: String? = nil
    /// How deep beneath a top-level chat: a member is indented under its
    /// manager, with a smaller mark, and a sub-manager's members further.
    var depth = 0
    private var nested: Bool { depth > 0 }
    /// The rows pad themselves (`RowSize.pad`); the list adds the gutter.
    static let insets = EdgeInsets(top: 0, leading: Quiet.Metrics.gutter, bottom: 0, trailing: Quiet.Metrics.gutter)

    static func insets(depth: Int) -> EdgeInsets {
        var insets = insets
        // A member's avatar starts just past its manager's rail; each level deeper by as much.
        if depth > 0 { insets.leading += 26 + 24 * CGFloat(min(depth, 4) - 1) }
        return insets
    }

    var body: some View {
        // Its chat's feed holds what it shows, worked out when it changed: the row
        // redraws when its own look changes, not when any chat's does.
        let feed = model.feed(topic.id)
        let look = feed.look
        let lines = feed.lines
        let shrunk = model.rowDrag?.shown == true
        HStack(alignment: shrunk ? .center : .top, spacing: shrunk ? 8 : size.gap) {
            // An ordinary agent is its small state mark; the Master, a manager and an agent with its own
            // picture keep an avatar, small, with the state at its corner.
            AgentMark(
                topic: topic, state: shrunk ? nil : look.state, symbol: icon.map { $0.replacingOccurrences(of: ".fill", with: "") },
                size: size.mark(nested: nested, shrunk: shrunk),
                dimmed: look.dimmed || topic.muted,
                bare: true,
                badges: nil)
            if shrunk {
                Text(title)
                    .font(Quiet.Fonts.rowSecondary)
                    .foregroundStyle(look.unread ? Quiet.ink : Quiet.muted)
                    .lineLimit(1)
                Spacer(minLength: 0)
            } else {
                VStack(alignment: .leading, spacing: size.lineGap) {
                    HStack(spacing: 6) {
                        // Bold only while unread.
                        Text(title)
                            .font(look.unread ? Quiet.Fonts.rowTitleUnread : Quiet.Fonts.rowTitle)
                            .foregroundStyle(look.unread || look.state.asks ? Quiet.ink : Quiet.ink2)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        // Its unread count, small and faint, right after the title.
                        if let count = look.count {
                            Text(count).font(Quiet.Fonts.time).foregroundStyle(Quiet.faint).lineLimit(1).fixedSize()
                        }
                        busy(look.mark)
                        HostIcon(topic: topic)
                    }
                    if projectName != nil || !lines.subtitle.isEmpty {
                        let tail = lines.subtitle.isEmpty ? "" : (projectName == nil ? "" : " · ") + lines.subtitle
                        (Text(projectName ?? "").foregroundStyle(Quiet.faint) + Text(tail).foregroundStyle(Quiet.muted))
                            .font(Quiet.Fonts.rowSecondary)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                }
                Spacer(minLength: 4)
                VStack(alignment: .trailing, spacing: size.lineGap) {
                    let right = feed.right
                    if let waited = right.waited {
                        Text(waited).font(Quiet.Fonts.time).foregroundStyle(Quiet.muted).lineLimit(1)
                    }
                    // Its changes or pull request, faint, under the age.
                    if let git = right.git {
                        Text(git)
                            .font(Quiet.Fonts.time)
                            .foregroundStyle(Quiet.faint)
                            .lineLimit(1)
                    }
                }
            }
        }
        .padding(.vertical, size.pad(shrunk: shrunk))
        .frame(minHeight: shrunk ? 0 : size.minHeight)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityValue(look.spoken)
    }

    /// Its harness, for its avatar's chip.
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

/// A manager's team control: a thin strip directly under its row, across its title. A tap
/// folds or unfolds the team. Folded, its members' states as counts at its end, as a
/// project's header counts its agents.
struct TeamStrip: View {
    var team: TeamFold

    var body: some View {
        Button(action: team.toggle) {
            HStack(spacing: 8) {
                Image(systemName: "chevron.down")
                    .font(.system(size: 9, weight: .bold))
                    .foregroundStyle(Quiet.faint)
                    .rotationEffect(.degrees(team.folded ? -90 : 0))
                Spacer(minLength: 0)
                if team.folded { GlyphCounts(counts: team.words.counts.map { StateCount(state: $0.state, count: $0.count) }) }
            }
            .frame(maxWidth: .infinity, minHeight: 18)
            .contentShape(Rectangle())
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
