import SwiftUI
import UIKit
import VendettaKit

/// Pushes on the phone; on wide screens, shows the route in the detail column.
/// A chat in a list: opens it; swipe left to delete, stop, or pin, right to mark read.
/// A member of a team sits one level in, under its manager. While the list
/// chooses agents, a tap chooses it instead.
struct ChatListRow: View {
    /// Whether the chat is chosen, and what choosing it does.
    struct Choice {
        var selected: Bool
        var toggle: () -> Void
    }

    @Environment(AppModel.self) private var model
    @Environment(\.rowSize) private var size
    var topic: Topic
    var title: String
    /// How deep beneath a top-level chat it is drawn.
    var depth = 0
    /// The chats it is drawn beneath, the top first: its manager here last.
    var ancestors: [String] = []
    /// A manager's team, which the row folds and unfolds.
    var team: TeamFold? = nil
    var choice: Choice? = nil
    /// The rows a drag may move it among, itself included, read when a drag starts; nil when it
    /// does not move, as while choosing or searching.
    var siblings: (() -> [String])? = nil
    /// Its project's name, faint before its second line, in the By State list.
    var projectName: String? = nil
    var stop: (Topic) -> Void

    var body: some View {
        let row = TopicRow(topic: topic, title: title, projectName: projectName, depth: depth).equatable()
            .modifier(TeamFoldActions(team: team))
        if choice == nil {
            content(row)
                .modifier(ChatActions(topic: topic, title: title, stop: stop, under: ancestors.last))
        } else {
            content(row)
        }
    }

    /// The row; a manager's team control sits beside the row's own, never
    /// over it, so each takes its own taps. While a row is dragged, the control hides.
    /// The drag sits inside the indent, which sets the list row's insets: outside it, the
    /// list loses them.
    @ViewBuilder
    private func content(_ row: some View) -> some View {
        if let team {
            VStack(alignment: .leading, spacing: 0) {
                link(row)
                // Across the title, under the row; while a row is dragged, it hides.
                if model.rowDrag?.shown != true {
                    TeamStrip(team: team)
                        .padding(.leading, size.mark(nested: depth > 0) + size.gap)
                        .padding(.top, 2 - size.pad())
                }
            }
            .modifier(RowReorder(topic: topic.id, siblings: siblings))
            .modifier(TeamIndent(topic: topic, depth: depth, ancestors: ancestors, team: team))
            // On wide screens the whole row shows the selection, as a link's does;
            // otherwise it is on the page as every other row.
            .listRowBackground(model.wide && choice == nil && model.selection == .topic(topic.id) ? Quiet.paper3 : Color.clear)
        } else {
            link(row)
            .modifier(RowReorder(topic: topic.id, siblings: siblings))
            .modifier(TeamIndent(topic: topic, depth: depth, ancestors: ancestors, team: team))
        }
    }

    /// Opens the chat, or while choosing, chooses it. Beside a team's
    /// control, a button rather than a link.
    @ViewBuilder
    private func link(_ row: some View) -> some View {
        if let choice {
            Button(action: choice.toggle) {
                HStack(spacing: 12) {
                    Image(systemName: choice.selected ? "checkmark.circle.fill" : "circle")
                        .font(.title2)
                        .foregroundStyle(choice.selected ? AnyShapeStyle(.tint) : AnyShapeStyle(.tertiary))
                    row
                }
                .foregroundStyle(Color.primary)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(choice.selected ? .isSelected : [])
            .accessibilityIdentifier("topic-\(topic.id)")
        } else {
            // A button rather than a link on the phone too: no disclosure chevron.
            RouteLink(route: .topic(topic.id), button: true) { row }
                .accessibilityLabel(spoken)
                .accessibilityIdentifier("topic-\(topic.id)")
        }
    }

    /// Its title; beneath a manager, whose team it is listed in, as the row no longer says it.
    private var spoken: String {
        guard let manager = ancestors.last.flatMap({ model.listing.topics[$0] }) else { return title }
        return "\(title), in \(manager.title)'s team"
    }
}

/// A row's place in a team: indented by its depth inside the list's own
/// insets, with its team's rails behind it. The indent is padding rather than
/// per-row insets so the rails are drawn from a known origin.
struct TeamIndent: ViewModifier {
    @Environment(AppModel.self) private var model
    @Environment(\.rowSize) private var size
    var topic: Topic
    var depth: Int
    /// The chats it is drawn beneath, the top first.
    var ancestors: [String] = []
    var team: TeamFold?

    func body(content: Content) -> some View {
        let base = TopicRow.insets
        if depth == 0 && (team == nil || team?.folded == true) {
            content.listRowInsets(base)
        } else {
            content
                .padding(.leading, TopicRow.insets(depth: depth).leading - base.leading)
                .background { TeamRails(rails: rails, leading: base.leading, shrunk: model.rowDrag?.shown == true, size: size) }
                .listRowInsets(base)
        }
    }

    /// One rail for each manager above the row, in the faint rule colour,
    /// under its mark; and its own, from beneath its mark, while its team
    /// shows below it.
    private var rails: [TeamRails.Rail] {
        var rails: [TeamRails.Rail] = []
        // Deeper than the list nests, the rest of a team shows at the last level.
        for (level, id) in ancestors.suffix(depth).enumerated() {
            guard let manager = model.listing.topics[id] else { continue }
            rails.append(.init(level: level, fromMark: false))
        }
        if let team, !team.folded {
            rails.append(.init(level: depth, fromMark: true))
        }
        return rails
    }
}

/// A team's rails down the left of its rows, drawn behind the row and out
/// through its leading inset: 2 pt, centred under each manager's mark, in
/// the faint rule colour.
struct TeamRails: View {
    struct Rail: Hashable {
        /// The manager's depth: where its mark sits.
        var level: Int
        /// The manager's own row: from beneath its mark down.
        var fromMark: Bool
    }

    var rails: [Rail]
    /// The row's leading inset, which the rails reach back through.
    var leading: CGFloat
    /// While a row is dragged, the marks are smaller.
    var shrunk = false
    var size = RowSize.regular
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    var body: some View {
        ZStack(alignment: .topLeading) {
            Color.clear
            ForEach(rails, id: \.self) { rail in
                let mark = size.mark(nested: rail.level > 0, shrunk: shrunk) * min(scale, 1.6)
                let x = TopicRow.insets(depth: rail.level).leading + mark / 2 - 1
                Rectangle()
                    .fill(Quiet.rule2)
                    .frame(width: 2)
                    .padding(.top, rail.fromMark ? size.pad(shrunk: shrunk) + mark + 6 : 0)
                    .offset(x: x - leading)
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// A chat row's drag to put it elsewhere among its siblings: its level, beneath the same
/// manager, in its group. A dragged manager moves among its peers, never among its own members.
struct RowDrag: Equatable {
    enum Side { case before, after }

    var id: String
    /// The rows it may land among, itself included, in the list's order.
    var siblings: [String]
    /// The list shows the drag once the system lifted the row: the dragged manager's team
    /// folds and every row is its avatar and title.
    var shown = false

    /// Whether it may land beside `target`.
    func takes(_ target: String) -> Bool { target != id && siblings.contains(target) && siblings.contains(id) }

    /// Its siblings' order once it lands beside `target`; nil when it would not move.
    func order(dropping target: String, _ side: Side) -> [String]? {
        guard takes(target) else { return nil }
        var next = siblings.filter { $0 != id }
        guard let at = next.firstIndex(of: target) else { return nil }
        next.insert(id, at: at + (side == .after ? 1 : 0))
        return next == siblings ? nil : next
    }
}

/// Drags a chat row among its siblings, through the server's list order: a press lifts it, a
/// line on a sibling's top or bottom edge shows where it lands. Rows it may not land beside
/// take no drop.
/// Reference box for row drop height so reading it on drag never invalidates rows while scrolling.
@MainActor
private final class RowHeightBox {
    var value: CGFloat = 0
}

struct RowReorder: ViewModifier {
    @Environment(AppModel.self) private var model
    var topic: String
    var siblings: (() -> [String])?
    @State private var side: RowDrag.Side?
    @State private var heightBox = RowHeightBox()

    func body(content: Content) -> some View {
        if let siblings {
            let dragged = model.rowDrag?.shown == true && model.rowDrag?.id == topic
            content
                .opacity(dragged ? 0.5 : 1)
                .overlay(alignment: side == .after ? .bottom : .top) {
                    if side != nil {
                        Rectangle().fill(Color.accentColor).frame(height: 2).allowsHitTesting(false)
                    }
                }
                .background {
                    // Only observe row height while an active drag needs drop-half hit testing.
                    if model.rowDrag != nil {
                        GeometryReader { proxy in
                            Color.clear
                                .onAppear { heightBox.value = proxy.size.height }
                                .onChange(of: proxy.size.height) { _, new in heightBox.value = new }
                        }
                    }
                }
                .onDrag {
                    model.rowDrag = RowDrag(id: topic, siblings: siblings())
                    // The list folds and shrinks a moment later, once the system has the row's preview.
                    DispatchQueue.main.async {
                        guard model.rowDrag?.id == topic else { return }
                        withAnimation(.quietMotion) { model.rowDrag?.shown = true }
                    }
                    return RowDragItem(topic: topic) { [weak model] in
                        guard model?.rowDrag?.id == topic else { return }
                        withAnimation(.quietMotion) { model?.rowDrag = nil }
                    }
                }
                .onDrop(of: [.plainText], delegate: RowDrop(model: model, topic: topic, heightBox: heightBox, side: $side))
        } else {
            content
        }
    }
}

/// A dragged row's payload, its chat's ID. The system lets go of it once the drag ends,
/// dropped anywhere or not: that ends the list's drag.
private final class RowDragItem: NSItemProvider, @unchecked Sendable {
    private let ended: @MainActor () -> Void

    init(topic: String, ended: @escaping @MainActor () -> Void) {
        self.ended = ended
        super.init()
        registerObject(topic as NSString, visibility: .all)
    }

    deinit {
        let ended = ended
        Task { @MainActor in ended() }
    }
}

/// A drop on a sibling's row: before it on its top half, after it on its bottom half.
@MainActor
private struct RowDrop: DropDelegate {
    let model: AppModel
    let topic: String
    let heightBox: RowHeightBox
    @Binding var side: RowDrag.Side?

    private func half(_ info: DropInfo) -> RowDrag.Side {
        let height = heightBox.value > 0 ? heightBox.value : 52
        return info.location.y < height / 2 ? .before : .after
    }

    func validateDrop(info: DropInfo) -> Bool { model.rowDrag?.takes(topic) == true }

    func dropUpdated(info: DropInfo) -> DropProposal? {
        guard validateDrop(info: info) else {
            side = nil
            return DropProposal(operation: .forbidden)
        }
        side = half(info)
        return DropProposal(operation: .move)
    }

    func dropExited(info: DropInfo) { side = nil }

    func performDrop(info: DropInfo) -> Bool {
        let landed = side ?? half(info)
        side = nil
        guard let drag = model.rowDrag else { return false }
        withAnimation(.quietMotion) { model.rowDrag = nil }
        guard let order = drag.order(dropping: topic, landed) else { return false }
        Haptics.select()
        Task { await model.reorderAgents(order) }
        return true
    }
}

/// The actions on the agents chosen in the chat list, and how many there are.
struct SelectionBar: View {
    var selected: [Topic]
    var newManager: () -> Void
    var addToManager: () -> Void
    var remove: () -> Void
    var delete: () -> Void
    /// Marks the chosen chats read, a manager's team with it; nil with nothing unread.
    var read: (() -> Void)?

    var body: some View {
        // A manager joins a team as a sub-manager, keeping its own.
        let joinable = !selected.isEmpty
        let inTeams = selected.contains { $0.manager || !$0.managers.isEmpty }
        VStack(spacing: 6) {
            Text(status)
                .font(.footnote)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .accessibilityIdentifier("selection-count")
            HStack(spacing: 4) {
                action("New Manager", symbol: "person.2", id: "selection-new-manager", enabled: joinable, newManager)
                action("Add to Manager…", symbol: "person.badge.plus", id: "selection-add", enabled: joinable, addToManager)
                if inTeams {
                    action("Remove from Manager", symbol: "person.badge.minus", id: "selection-remove", enabled: true, remove)
                }
                action("Read", symbol: "envelope.open", id: "selection-read", enabled: read != nil) { read?() }
                    .accessibilityLabel("Mark as Read")
                action(
                    "Delete", symbol: "trash", id: "selection-delete",
                    enabled: joinable && selected.allSatisfy(\.access.manages), delete)
            }
        }
        .padding(.horizontal, 12)
        .padding(.top, 8)
        .padding(.bottom, 4)
        .frame(maxWidth: .infinity)
        .background(.bar)
        .overlay(alignment: .top) { Divider() }
        // A tap on it, a disabled action's included, never reaches the list beneath.
        .contentShape(Rectangle())
    }

    private var status: String {
        switch selected.count {
        case 0: return "Choose agents"
        case let count:
            return count == 1 ? "1 agent selected" : "\(count) agents selected"
        }
    }

    private func action(_ title: String, symbol: String, id: String, enabled: Bool, _ run: @escaping () -> Void) -> some View {
        Button(action: run) {
            VStack(spacing: 3) {
                Image(systemName: symbol).font(.title3)
                // Four actions share the bar: a long name takes a second line.
                Text(title).font(.caption.weight(.medium)).lineLimit(2).multilineTextAlignment(.center).minimumScaleFactor(0.8)
            }
            .frame(maxWidth: .infinity, minHeight: 48)
            .foregroundStyle(enabled ? AnyShapeStyle(.tint) : AnyShapeStyle(.tertiary))
            .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .disabled(!enabled)
        .accessibilityIdentifier(id)
    }
}

struct RouteLink<Label: View>: View {
    @Environment(AppModel.self) private var model
    let route: Route
    var highlight = true
    /// A button that pushes the route rather than a link, so a control
    /// beside it in the row takes its own taps.
    var button = false
    @ViewBuilder var label: Label

    var body: some View {
        if button && !model.wide {
            TagTapButton {
                Haptics.select()
                model.push(route)
            } label: {
                label
                .foregroundStyle(Color.primary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        } else if model.wide {
            let selected = model.selection == route
            TagTapButton {
                Haptics.select()
                model.selection = route
            } label: {
                label
                    .foregroundStyle(Color.primary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .listRowBackground(
                highlight
                    ? (selected ? Color.app.opacity(0.18) : Color(uiColor: .secondarySystemGroupedBackground))
                    : Color.clear)
            .accessibilityAddTraits(selected ? .isSelected : [])
        } else {
            NavigationLink(value: route) { label }
        }
    }
}

extension View {
    /// Rows on the quiet page: no separators and no row fill, as Linear's inbox.
    func quietListRows() -> some View {
        listRowSeparator(.hidden)
            .listSectionSeparator(.hidden)
            .listRowBackground(Color.clear)
    }

    /// A section header on the quiet page, its content inset by `insets`: its
    /// paper reaches past them to both edges of the list, so a pinned header
    /// is one band with the page, never an inset strip over the rows.
    func quietHeaderSurface(_ insets: EdgeInsets = TopicRow.insets) -> some View {
        background {
            Quiet.paper
                .padding(.leading, -insets.leading)
                .padding(.trailing, -insets.trailing)
        }
        .textCase(nil)
        .listRowInsets(insets)
    }

    /// A list on the quiet page.
    func quietListSurface() -> some View {
        scrollContentBackground(.hidden).background(Quiet.paper.ignoresSafeArea())
    }
}
