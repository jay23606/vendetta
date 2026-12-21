import VendettaKit
import PhotosUI
import SwiftUI
import UIKit

struct TopicListView: View {
    @Environment(AppModel.self) private var model
    /// The list by state or by project, per device.
    @AppStorage(HomeGrouping.storageKey) private var grouping = HomeGrouping.initial
    @State private var newAgent: NewAgentTarget?
    @State private var editingPins = false
    @State private var stopping: Topic?
    @State private var resuming: HistoryEntry?
    /// Choosing agents for a team, and the ones chosen, in the order chosen.
    @State private var selecting = false
    /// The chosen chats, to delete once confirmed.
    @State private var deletingChosen: [AgentDeletion]?
    @State private var selected: [String] = []
    @State private var choosingManager = false
    /// Chats to take out of their teams, waiting for the owner to confirm ending a team.
    @State private var releasing: [String]?
    @State private var more = false
    /// What the More sheet picked, run once it has closed.
    @State private var afterMore: (() -> Void)?
    static let projectLimitKey = "projectLimit"
    static let projectLimits = [1, 2, 3, 5, 8, 10, 15, 20, 0]

    struct NewAgentTarget: Identifiable {
        var project: String?
        /// A new manager, with these chats as its team.
        var manager = false
        var members: [String] = []
        /// Started from a project: the sheet offers that project alone.
        var here = false
        var id: String { (project ?? "") + "|\(manager)|\(here)|" + members.joined(separator: ",") }
        /// A manager for chosen chats: the sheet with its team.
        var forTeam: Bool { manager && !members.isEmpty }
    }

    /// The chats, with the bar of places at the bottom and the header at the top.
    private var framed: some View {
        ChatsTabView(
            grouping: grouping,
            selecting: selecting,
            selected: selected,
            selectedBinding: $selected,
            newAgent: $newAgent,
            stopping: $stopping,
            resuming: $resuming,
            release: release,
            deleteChosen: { deletingChosen = $0 },
            addToManager: { choosingManager = true },
            cancelSelecting: { withAnimation(.quietMotion) { selecting = false } }
        )
        .equatable()
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                ConnectionBanner()
                HomeHeader(
                    grouping: $grouping, selecting: $selecting, compose: { newAgent = .init() })
            }
            .background(Quiet.paper)
        }
        .toolbar(.hidden, for: .navigationBar)
        .safeAreaInset(edge: .bottom, spacing: 0) {
            // The phone's tabs are its root (`CompactTabs`); beside a chat the list carries its own bar.
            if !selecting && model.wide {
                HomeTabBar(more: { more = true })
            }
        }
        .refreshable { model.reconnectNow() }
        .animation(.quietMotion, value: HomeLayoutKey(model.homeListing))
        .modifier(ChatModalHost())
    }

    var body: some View {
        framed
        // Covered by a chat, as on a phone, it waits for when chats were last active.
        .onAppear {
            model.homeCovered = false
            model.minute.tick = { [weak model] in model?.refreshRights() }
            model.refreshRights()
            model.minute.run(true)
        }
        .onDisappear {
            model.homeCovered = true
            model.minute.run(false)
        }
        .task {
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled else { return }
            ComposerField.warm()
        }
        .onChange(of: selecting) { _, on in
            if !on { selected = [] }
        }
        .sheet(isPresented: $more, onDismiss: {
            afterMore?()
            afterMore = nil
        }) {
            MoreSheet(after: $afterMore).environment(model)
        }
        // More asks the list to choose agents or edit pins, once it shows.
        .onChange(of: model.homeAction, initial: true) { _, action in
            guard let action else { return }
            model.homeAction = nil
            switch action {
            case .select: withAnimation(.quietMotion) { selecting = true }
            case .editPins: editingPins = true
            }
        }
        // A manager for the chats chosen keeps its sheet, with its team; every other new chat is the full screen.
        .sheet(item: Binding(get: { newAgent.flatMap { $0.forTeam ? $0 : nil } }, set: { newAgent = $0 })) { target in
            NewAgentSheet(project: target.project, manager: target.manager, members: target.members, here: target.here) {
                withAnimation(.quietMotion) { selecting = false }
            }
        }
        // A file shared from another app starts a new chat with it attached.
        .onChange(of: model.shared != nil, initial: true) { _, shared in
            if shared, newAgent == nil { newAgent = .init(project: model.sharedProject) }
        }
        .fullScreenCover(item: Binding(get: { newAgent.flatMap { $0.forTeam ? nil : $0 } }, set: { newAgent = $0 })) { target in
            NewChatScreen(project: target.project).environment(model)
        }
        .sheet(isPresented: $choosingManager) {
            ManagerPicker(members: chosen.map(\.id)) { withAnimation(.quietMotion) { selecting = false } }
        }
        .confirmationDialog(
            releaseTitle, isPresented: Binding(get: { releasing != nil }, set: { if !$0 { releasing = nil } }),
            titleVisibility: .visible
        ) {
            if let topics = releasing {
                Button("Stop Managing", role: .destructive) {
                    Task {
                        if await model.release(topics) { withAnimation(.quietMotion) { selecting = false } }
                    }
                }
            }
        } message: {
            Text(releaseMessage)
        }
        .confirmationDialog(
            deletingChosen.map(AgentDeletion.question) ?? "",
            isPresented: Binding(get: { deletingChosen != nil }, set: { if !$0 { deletingChosen = nil } }), titleVisibility: .visible
        ) {
            if let deletions = deletingChosen {
                Button("Delete", role: .destructive) {
                    Task {
                        if await model.delete(deletions) { withAnimation(.quietMotion) { selecting = false } }
                    }
                }
            }
        } message: {
            Text(deletingChosen.map(AgentDeletion.message) ?? "")
        }
        .sheet(isPresented: $editingPins) { PinsSheet() }
        .modifier(StopConfirmation(topic: $stopping))
        .confirmationDialog(
            "Resume \(resuming?.title ?? "")?", isPresented: Binding(get: { resuming != nil }, set: { if !$0 { resuming = nil } }),
            titleVisibility: .visible
        ) {
            if let entry = resuming {
                Button("Resume") { Task { await model.resume(entry) } }
            }
        }
        .task(id: model.isOnline) {
            // Project headers show task and schedule buttons when a project has any.
            // Each connection reloads them: changes made while away arrive
            // only this way; while connected, the server pushes task changes.
            guard model.isOnline else { return }
            model.refreshSchedules()
            if model.listing.personalHub { model.refreshTasks() }
        }
    }

    /// The chosen chats still listed, in the order chosen.
    private var chosen: [Topic] {
        selected.compactMap { model.listing.topics[$0] }.filter { !$0.master }
    }

    /// The managers releasing dismisses: those in no team. One in a team
    /// leaves it instead, keeping its own.
    private func dismissing(_ topics: [Topic]) -> [Topic] {
        topics.filter { $0.manager && $0.managers.isEmpty }
    }

    private var releaseTitle: String {
        let names = dismissing((releasing ?? []).compactMap { model.listing.topics[$0] }).map(\.title)
        return names.count == 1 ? "Stop managing \(names[0])'s team?" : "Stop managing \(names.count) teams?"
    }

    private var releaseMessage: String {
        let topics = (releasing ?? []).compactMap { model.listing.topics[$0] }
        let managers = dismissing(topics)
        let members = topics.count - managers.count
        var text = managers.count == 1
            ? "Its members keep running, each on its own. Vendetta tells \(managers[0].title)."
            : "Their members keep running, each on its own. Vendetta tells the managers."
        if members > 0 {
            text += members == 1
                ? " The chosen member leaves every team it is in, keeping any of its own."
                : " The chosen members leave every team they are in, keeping any of their own."
        }
        return text
    }

    /// Takes the chosen members out of their teams; ending a manager's team asks first.
    private func release(_ topics: [Topic]) {
        guard !topics.isEmpty else { return }
        if !dismissing(topics).isEmpty {
            releasing = topics.map(\.id)
        } else {
            Task {
                if await model.release(topics.map(\.id)) { withAnimation(.quietMotion) { selecting = false } }
            }
        }
    }
}

/// The chats list extracted into its own `Equatable` view so the screen's other state
/// never re-evaluates `rows` or rebuilds chat rows.
private struct ChatsTabView: View, Equatable {
    @Environment(AppModel.self) private var model
    @Environment(\.rowSize) private var rowSize
    var grouping: HomeGrouping
    var selecting: Bool
    var selected: [String]
    @Binding var selectedBinding: [String]
    @Binding var newAgent: TopicListView.NewAgentTarget?
    @Binding var stopping: Topic?
    @Binding var resuming: HistoryEntry?
    var release: ([Topic]) -> Void
    var deleteChosen: ([AgentDeletion]) -> Void
    var addToManager: () -> Void
    var cancelSelecting: () -> Void

    @AppStorage("collapsedProjects") private var collapsedRaw = ""
    @AppStorage(FoldedTeams.storageKey) private var foldedRaw = ""
    @AppStorage(TopicListView.projectLimitKey) private var projectLimit = 5
    @State private var labelRoom: CGFloat = 0
    /// The folding By State sections the owner opened.
    @State private var opened: Set<String> = []
    @ScaledMetric(relativeTo: .subheadline) private var labelScale: CGFloat = 1

    static func == (lhs: ChatsTabView, rhs: ChatsTabView) -> Bool {
        lhs.grouping == rhs.grouping
            && lhs.selecting == rhs.selecting && lhs.selected == rhs.selected
    }

    var body: some View {
        List {
            // The plugins' screens scroll with the list, as its first row.
            if !selecting {
                PlacesStrip()
                    .listRowInsets(EdgeInsets())
                    .quietListRows()
            }
            rows
                .quietListRows()
        }
        .listStyle(.plain)
        .quietListSurface()
        .task(id: "\(model.link == .online)|\(colorProjects)") { await model.readColors(for: colorProjects) }
        .listSectionSpacing(0)
        .environment(\.defaultMinListHeaderHeight, 0)
        .environment(\.defaultMinListRowHeight, 0)
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if selecting {
                SelectionBar(
                    selected: chosen,
                    newManager: {
                        let members = chosen.map(\.id)
                        newAgent = .init(project: chosen.first.map(model.listing.projectName), manager: true, members: members)
                    },
                    addToManager: addToManager,
                    remove: { release(chosen.filter { $0.manager || !$0.managers.isEmpty }) },
                    delete: { deleteChosen(chosen.map { .chat($0.id, title: $0.title) }) },
                    read: model.hasUnread(chats: chosen.map(\.id))
                        ? { if model.markRead(chats: chosen.map(\.id)) > 0 { cancelSelecting() } } : nil)
                .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
    }

    private var chosen: [Topic] {
        selected.compactMap { model.listing.topics[$0] }.filter { !$0.master }
    }

    private var colorProjects: [String] {
        Array(Set(model.homeListing.topics.values.filter { !$0.master }.map(model.homeListing.projectName))).sorted()
    }

    @ViewBuilder
    private var rows: some View {
        // The listing, not the state: the list redraws only when it would look different.
        let listing = model.homeListing
        let master = listing.topics.values.first { $0.master }
        if let master {
            RouteLink(route: .topic(master.id), highlight: false, button: true) {
                TopicRow(topic: master, title: "Master", icon: "crown.fill").equatable()
            }
            // Never in a team: while choosing agents it is only shown.
            .disabled(selecting)
            .opacity(selecting ? 0.45 : 1)
            .listRowInsets(TopicRow.insets)
            .accessibilityIdentifier("topic-master")
            .modifier(ChatActions(topic: master, title: "Master", stop: { stopping = $0 }))
        }
        switch grouping {
        case .state: stateRows(listing)
        case .projects:
            // Each chat once, as the kit orders it: Needs you first in a project, snoozed and settled chats after the projects.
            projectRows(model.projectLayout.tree)
            sections(model.projectLayout.away, listing)
        }
        if master == nil && listing.topics.isEmpty {
            if !model.synced && model.link != .online {
                // Before the first sync: placeholders, not a claim that nothing exists.
                Section { ForEach(0..<4, id: \.self) { _ in SkeletonRow() } }
            } else {
                ContentUnavailableView {
                    Label("No agents yet", systemImage: "terminal")
                } description: {
                    Text("Start one, or resume one from History.")
                } actions: {
                    Button("New Agent") { newAgent = .init() }.buttonStyle(.borderedProminent)
                }
                .listRowBackground(Color.clear)
            }
        }
    }

    /// Every chat once, in its state's section across all projects.
    @ViewBuilder
    private func stateRows(_ listing: Listing) -> some View {
        sections(model.stateGroups, listing)
    }

    /// The kit's sections of chats, the folding ones opened by their header.
    @ViewBuilder
    private func sections(_ groups: [StateGroup], _ listing: Listing) -> some View {
        ForEach(groups) { group in
            let open = !group.folds || opened.contains(group.id)
            Section {
                if open {
                    ForEach(group.topics, id: \.self) { id in
                        if let topic = listing.topics[id] { chatRow(topic, projectName: group.projects[id]) }
                    }
                }
            } header: {
                StateHeader(group: group, open: open) {
                    Haptics.select()
                    withAnimation(.quietMotion) {
                        if opened.contains(group.id) { opened.remove(group.id) } else { opened.insert(group.id) }
                    }
                }
            }
        }
    }

    /// Every project's chats in its tree: teams nested under their managers, each project folding.
    @ViewBuilder
    private func projectRows(_ tree: Tree) -> some View {
        // Each project's agents by state, exited ones counted too.
        let summaries = model.summaries
        ForEach(tree.sections) { section in
            let folded = collapsed.contains(section.title)
            Section {
                if !folded {
                    // A team counts as one: its members show with their manager.
                    let limit = projectLimit <= 0 ? section.rows.count : projectLimit
                    // Folded teams unfold while the titles filter the list, so matches show.
                    // A dragged manager's team folds until the drop.
                    let folds = FoldedTeams(foldedRaw + (model.rowDrag.flatMap { $0.shown ? "\n\($0.id)" : nil } ?? ""))
                    let filtered = false
                    // A project's chats beneath it, whatever checkout or worktree each runs in;
                    // a manager's team beneath it, a sub-manager's beneath that.
                    let lines = section.rows.prefix(limit).flatMap { $0.lines(folded: folds, searching: filtered) }
                    // Each row moves only among its siblings: its level, beneath the same manager, in its group.
                    let moves = !filtered && !selecting
                    ForEach(Array(lines.enumerated()), id: \.element.id) { at, line in
                        let team = filtered ? nil : TeamFold(row: line.row, folded: folds.contains(line.row.id), teams: section.teams) { fold(line.row.id) }
                        chatRow(
                            line.topic, depth: line.depth, ancestors: line.ancestors, team: team,
                            siblings: moves ? { TreeSection.siblings(lines, at: at) } : nil)
                    }
                    if section.rows.count > limit {
                        RouteLink(route: .project(section.title), button: true) {
                            Text("See all \(section.topics.count) agents")
                                .font(Quiet.Fonts.rowSecondary.weight(.medium))
                                .foregroundStyle(Quiet.muted)
                                .frame(minHeight: 36)
                                .padding(.leading, rowSize.mark(nested: false) + rowSize.gap)
                        }
                        .listRowInsets(TopicRow.insets)
                        .accessibilityIdentifier("project-all-\(section.title)")
                    }
                }
            } header: {
                let todos = model.tasks?.count(in: section.title) ?? 0
                let scheduled = model.schedules?.schedules.filter { $0.tmuxSession == section.title }.count ?? 0
                let pinnedProject = model.pins.pinned(project: section.title)
                let need = model.projectFiles.need(project: section.title)
                let fit = ProjectLabelFit(
                    room: labelRoom, scale: labelScale, title: section.title, pinned: pinnedProject, need: need,
                    summary: summaries[section.title], tasks: todos, schedules: scheduled,
                    plus: true)
                VStack(spacing: Quiet.Metrics.sectionBelow) {
                    HStack(spacing: 2) {
                        FoldChevron(project: section.title, folded: folded, noun: "agents") {
                            withAnimation(.quietMotion) { toggle(section.title) }
                        }
                        Button {
                            tapHeader(section.title)
                        } label: {
                            ProjectHeader(
                                section: section, summary: summaries[section.title], chevron: false,
                                pinned: pinnedProject, need: need, fit: fit)
                        }
                        .buttonStyle(.plain)
                        .accessibilityHint("Opens the project and shows its agents; on the open project, hides them")
                        if todos > 0 && fit.extras {
                            Button {
                                Haptics.select()
                                model.show(.projectTasks(section.title))
                            } label: {
                                HeaderCount(count: todos, word: todos == 1 ? "task" : "tasks")
                            }
                            .buttonStyle(.plain)
                            .textCase(nil)
                            .accessibilityLabel("\(section.title) tasks, \(todos)")
                            .accessibilityIdentifier("project-tasks-\(section.title)")
                        }
                        if scheduled > 0 && fit.extras {
                            Button {
                                Haptics.select()
                                model.show(.projectSchedules(section.title))
                            } label: {
                                HeaderCount(count: scheduled, word: "sched.")
                            }
                            .buttonStyle(.plain)
                            .textCase(nil)
                            .accessibilityLabel("\(section.title) schedules, \(scheduled)")
                            .accessibilityIdentifier("project-schedules-\(section.title)")
                        }
                        // A shared project's agents start at its sharer's: none while they are out of reach.
                        if model.listing.groups[section.id]?.startsAgents ?? true {
                            NewAgentHere(project: section.title) { newAgent = .init(project: section.title, here: true) }
                        }
                        Menu { projectMenu(section.title, group: section.id) } label: { SectionMenuLabel() }
                            .accessibilityIdentifier("project-menu-\(section.title)")
                    }
                    // The room the row has, never what its label takes: measure on the first section
                    // only instead of attaching a geometry observer to every section header while scrolling.
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .modifier(FirstSectionRoom(measure: section.id == tree.sections.first?.id, room: $labelRoom))
                }
                .padding(.top, rowSize.headerAbove)
                .padding(.bottom, 2)
                .quietHeaderSurface(EdgeInsets(top: 0, leading: Quiet.Metrics.gutter - 4, bottom: 0, trailing: Quiet.Metrics.gutter - 8))
                .contextMenu { projectMenu(section.title, group: section.id) }
            }
        }
    }

    /// A project's actions, from its label's `···` and its long press: a view of their
    /// own, as whether the project has unread chats changes with any new message.
    private func projectMenu(_ project: String, group: String) -> some View {
        ProjectMenu(project: project, group: group) { newAgent = .init(project: project, here: true) }
    }

    private func chatRow(
        _ topic: Topic, depth: Int = 0, ancestors: [String] = [], team: TeamFold? = nil,
        siblings: (() -> [String])? = nil, projectName: String? = nil
    ) -> some View {
        let choice = selecting
            ? ChatListRow.Choice(selected: selected.contains(topic.id)) {
                Haptics.select()
                if let index = selectedBinding.firstIndex(of: topic.id) {
                    selectedBinding.remove(at: index)
                } else {
                    selectedBinding.append(topic.id)
                }
            }
            : nil
        return ChatListRow(
            topic: topic, title: topic.title, depth: depth, ancestors: ancestors, team: team, choice: choice,
            siblings: siblings, projectName: projectName
        ) { stopping = $0 }
    }

    private var collapsed: Set<String> {
        Set(collapsedRaw.split(separator: "\n").map(String.init))
    }

    private func fold(_ manager: String) {
        Haptics.select()
        var folds = FoldedTeams(foldedRaw)
        folds.toggle(manager)
        withAnimation(.quietMotion) { foldedRaw = folds.raw }
    }

    private func toggle(_ project: String) {
        var names = collapsed
        if names.contains(project) { names.remove(project) } else { names.insert(project) }
        collapsedRaw = names.sorted().joined(separator: "\n")
    }

    /// A project header's tap: see `ProjectHeaderTap`.
    private func tapHeader(_ project: String) {
        Haptics.select()
        let tap = ProjectHeaderTap(project: project, open: model.current, collapsed: collapsed)
        withAnimation(.quietMotion) { collapsedRaw = tap.collapsed.sorted().joined(separator: "\n") }
        if tap.opens { model.show(.project(project)) }
    }
}

private struct FirstSectionRoom: ViewModifier {
    var measure: Bool
    @Binding var room: CGFloat

    func body(content: Content) -> some View {
        if measure {
            content.onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width in
                if abs(room - width) > 0.5 { room = width }
            }
        } else {
            content
        }
    }
}

/// Structural equality key for Home `List` insert/delete/reorder animations.
/// Excludes volatile streaming fields (title, state, activity, tools) so streaming ticks
/// never rebuild `listing.tree()` or trigger whole-list implicit animations.
private struct HomeLayoutKey: Equatable {
    struct Row: Equatable {
        var id: String
        var group: String?
        var managers: [String]
        var exited: Bool
        var muted: Bool
        var master: Bool
    }

    var pins: Pins
    var list: KitChatList
    var unreadExited: Set<String>
    var groupCount: Int
    var rows: [Row]

    init(_ listing: Listing) {
        self.pins = listing.pins
        self.list = listing.list
        self.unreadExited = listing.unreadExited
        self.groupCount = listing.groups.count
        self.rows = listing.topics.values
            .map { Row(id: $0.id, group: $0.group, managers: $0.managers, exited: $0.state == .exited, muted: $0.muted, master: $0.master) }
            .sorted { $0.id < $1.id }
    }
}
