import SwiftUI
import VendettaKit

/// What tapping a project's header in the list does: it opens the project and shows its rows;
/// on the project already open (beside the list, in the sidebar), it hides them instead.
/// A project's actions, from its header's `···` and its long press.
struct ProjectMenu: View {
    @Environment(AppModel.self) private var model
    let project: String
    let group: String
    let newAgentHere: () -> Void

    var body: some View {
        Button { model.show(.project(project)) } label: {
            Label("Open Project", systemImage: "folder")
        }
        if model.hasUnread(projects: [project]) {
            Button { model.markRead(projects: [project]) } label: {
                Label("Mark as Read", systemImage: "envelope.open")
            }
            .accessibilityIdentifier("project-read")
        }
        Button {
            Task { await model.setPinned(project: project, !model.pins.pinned(project: project)) }
        } label: {
            model.pins.pinned(project: project)
                ? Label("Unpin Project", systemImage: "pin.slash") : Label("Pin Project", systemImage: "pin")
        }
        Button { newAgentHere() } label: {
            Label("New Agent Here", systemImage: "plus.bubble")
        }
        if model.listing.personalHub {
            Button { model.show(.projectTasks(project)) } label: {
                Label("Project Tasks", systemImage: "checklist")
            }
        }
        // A shared project's, named with its sharer's person once the share says who.
        if let target = model.colorTarget(project, group: group) {
            ProjectColorMenu(project: target.project, person: target.person)
        }
    }
}

struct ProjectHeaderTap: Equatable {
    /// Whether the tap opens the project.
    var opens: Bool
    /// The projects folded after it.
    var collapsed: Set<String>

    init(project: String, open: Route?, collapsed: Set<String>) {
        if open == .project(project) {
            opens = false
            self.collapsed = collapsed.union([project])
        } else {
            opens = true
            self.collapsed = collapsed.subtracting([project])
        }
    }
}

/// A project header's fold chevron: it folds and unfolds the project's rows, never opens it.
/// The icon stays small; the target is 44×44 pt, reaching under the header's edges.
struct FoldChevron: View {
    var project: String
    var folded: Bool
    /// What it folds, for its accessible name: "agents" or "chats".
    var noun: String
    var toggle: () -> Void

    var body: some View {
        Button {
            Haptics.select()
            toggle()
        } label: {
            Image(systemName: "chevron.down")
                .font(.caption2.weight(.bold))
                .foregroundStyle(Quiet.faint)
                .rotationEffect(.degrees(folded ? -90 : 0))
                .padding(.leading, 11)
                .frame(width: 44, height: 44, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        // Laid out as the 22×32 it looks; the rest of the target overlaps the gutter and the name.
        .padding(.horizontal, -11)
        .padding(.vertical, -6)
        .zIndex(1)
        .accessibilityLabel(folded ? "Show \(project)'s \(noun)" : "Hide \(project)'s \(noun)")
        .accessibilityIdentifier("project-fold-\(project)")
    }
}

/// Search, title, tabs, toolbar, and refresh for the home screen.
struct ChatPreview: View {
    @Environment(AppModel.self) private var model
    let topic: String?
    static let count = 12

    var body: some View {
        let feed = model.feed(topic)
        // Worked out once its messages change, kept with the chat's own rows.
        let drawn = feed.rows(RowsOptions(rows: Self.count, showThinking: true, showToolCalls: true)) {
            model.rows(topic, $0)
        }
        let messages = drawn.shown
        VStack(spacing: 0) {
            Text(feed.title)
                .font(.headline)
                .lineLimit(1)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 10)
                .background(.bar)
            Group {
                if messages.isEmpty, feed.topic?.history != nil {
                    ContentUnavailableView("Couldn't load this chat's history", systemImage: "exclamationmark.triangle")
                } else if messages.isEmpty {
                    ContentUnavailableView("No messages yet", systemImage: "bubble.left.and.bubble.right")
                } else {
                    // Anchored to the bottom whatever height the menu allows: the newest show.
                    ScrollView {
                    VStack(spacing: 2) {
                        ForEach(messages) { message in
                            if let look = drawn.looks[message.id] {
                                MessageRow(message: message, look: look, latest: false, running: false, reply: { _ in }, open: { _ in })
                                    .padding(.top, look.first ? 8 : 0)
                            }
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.bottom, 10)
                    }
                    .defaultScrollAnchor(.bottom)
                    .scrollDisabled(true)
                }
            }
            .frame(maxHeight: .infinity)
            .clipped()
        }
        .frame(width: 360, height: 520)
        .background(Color(uiColor: .systemBackground))
    }
}

/// A placeholder row while the first sync is on its way.
struct SkeletonRow: View {
    @ScaledMetric(relativeTo: .body) private var mark: CGFloat = Quiet.Metrics.mark
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var dim = false

    var body: some View {
        HStack(alignment: .top, spacing: Quiet.Metrics.markGap) {
            Circle().fill(Quiet.paper2).frame(width: mark, height: mark)
            VStack(alignment: .leading, spacing: 8) {
                RoundedRectangle(cornerRadius: 3).fill(Quiet.paper2).frame(maxWidth: 160).frame(height: 12)
                RoundedRectangle(cornerRadius: 3).fill(Quiet.paper2).frame(maxWidth: 220).frame(height: 10)
            }
            .padding(.top, 6)
        }
        .padding(.vertical, Quiet.Metrics.rowPad)
        .opacity(dim ? 0.5 : 1)
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.8).repeatForever(), value: dim)
        .onAppear { dim = true }
        .accessibilityHidden(true)
    }
}

struct ProjectHeader: View {
    @Environment(AppModel.self) private var model
    var section: TreeSection
    /// Its agents by state; without it, how many chats it shows.
    var summary: ProjectSummary? = nil
    var collapsed = false
    /// Whether the header draws its own fold chevron.
    var chevron = true
    var pinned = false
    /// What its vendetta.toml needs from the owner.
    var need: FileNeed? = nil
    /// How much of the label the measured room keeps; without it, layout decides.
    var fit: ProjectLabelFit? = nil

    var body: some View {
        AdaptiveStack(spacing: 6) {
            if chevron {
                Image(systemName: "chevron.down")
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(Quiet.faint)
                    .rotationEffect(.degrees(collapsed ? -90 : 0))
            }
            if pinned { PinnedMark() }
            title
            if let need { FileNeedTag(need: need) }
            if let status = section.status { ProjectStatusTag(status: status) }
            GroupMark(group: section.id)
            // How many agents, faint, and only the most urgent state among them.
            if section.status == nil || !section.topics.isEmpty {
                HStack(spacing: 6) {
                    Text("\(section.topics.count)")
                        .font(Quiet.Fonts.count)
                        .monospacedDigit()
                        .foregroundStyle(Quiet.faint)
                    if let state = summary?.counts.first?.state {
                        StateGlyph(state: state, size: 14)
                    }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(summary?.spoken ?? "\(section.topics.count) agents")
                .accessibilityIdentifier("project-counts-\(section.title)")
            }
            Spacer()
        }
        .textCase(nil)
        .accessibilityIdentifier("project-\(section.title)")
    }

    @ViewBuilder private var title: some View {
        let text = Text(section.title)
            .font(Quiet.Fonts.section)
            .foregroundStyle(Quiet.muted)
            .lineLimit(1)
            .layoutPriority(1)
            .textCase(nil)
        if let fit, let width = fit.titleWidth {
            text.frame(width: width, alignment: .leading)
        } else if fit != nil {
            text.fixedSize()
        } else {
            text
        }
    }
}

/// How much of a project's label fits its room. The name says the most, so
/// where room is short the task and schedule counts go first, then the exited
/// count, then all but the counts that need the owner; only then is the name
/// cut, and never below about 14 characters. Measured rather than left to
/// layout priorities, which simulators and phones weigh differently.
struct ProjectLabelFit: Equatable {
    /// The task and schedule counts show.
    var extras = true
    /// The name's width when cut; nil when it shows whole.
    var titleWidth: CGFloat?

    init(
        room: CGFloat, scale: CGFloat, title: String, pinned: Bool, need: FileNeed?, summary: ProjectSummary?,
        tasks: Int, schedules: Int, plus: Bool
    ) {
        guard room > 0 else { return }
        let section = UIFont.systemFont(ofSize: 15, weight: .semibold)
        let figure = UIFont.monospacedSystemFont(ofSize: 12, weight: .semibold)
        let chip = UIFont.systemFont(ofSize: 13, weight: .medium)
        func width(_ text: String, _ font: UIFont) -> CGFloat {
            ceil((text as NSString).size(withAttributes: [.font: font]).width) * scale
        }
        let gap: CGFloat = 6
        // The fold chevron, `+`, and `···` with the stack's spacing, then what sits beside the name.
        // The project's bar before its name, too.
        var fixed: CGFloat = 22 + 2 + (plus ? 32 + 2 : 0) + 44 + 2 + 4 + 3 + 6
        if pinned { fixed += 10 * scale + gap }
        if let need { fixed += gap + width(need.tag, chip) }
        // The agent count and the most urgent state's mark.
        let counted = gap + width("99", figure) + gap + 9 * scale
        func extra(_ count: Int) -> CGFloat { count > 0 ? 2 + max(30, 12 * scale + 3 + width("\(count)", figure)) : 0 }
        let extrasWidth = extra(tasks) + extra(schedules)
        let whole = width(title, section)
        if fixed + extrasWidth + counted + whole <= room { return }
        extras = false
        if fixed + counted + whole <= room { return }
        let least = title.count > 14 ? width(String(title.prefix(14)) + "…", section) : whole
        titleWidth = min(whole, max(least, room - fixed - counted))
    }
}

/// A count a project's label links to, such as its tasks: a muted symbol and a mono figure.
struct HeaderCount: View {
    var count: Int
    var word: String

    var body: some View {
        Text("\(count) \(word)")
            .font(Quiet.Fonts.meta)
            .monospacedDigit()
            .foregroundStyle(Quiet.faint)
        .padding(.horizontal, 4)
        .frame(minWidth: 30, minHeight: 32, alignment: .trailing)
        .contentShape(Rectangle())
    }
}

/// A new agent or manager in this project, from its header or row.
struct NewAgentHere: View {
    var project: String
    var action: () -> Void

    var body: some View {
        Button {
            Haptics.select()
            action()
        } label: {
            Image(systemName: "plus")
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(Quiet.muted)
                .frame(minWidth: 32, minHeight: 32)
                .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel("New agent in \(project)")
        .accessibilityIdentifier("project-new-\(project)")
    }
}
