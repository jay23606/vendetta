import VendettaKit
import PhotosUI
import SwiftUI
import UIKit

struct TopicListView: View {
    @Environment(AppModel.self) private var model
    @State private var query = ""
    /// Each search starts on titles; leaving it forgets a picked scope.
    @State private var scope = SearchScope.initial
    @State private var searchActive = false
    /// The messages the search found, once typing paused.
    @State private var found = MessageResults()
    @AppStorage("homeTab") private var tab = HomeTab.chats
    @State private var chatsScroll = ListScrollBox()
    @State private var historyLoaded = false
    @State private var newAgent: NewAgentTarget?
    /// Making a sandbox project: an empty repository or a clone.
    @State private var newSandboxProject = false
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
    static let projectLimitKey = "projectLimit"
    static let projectLimits = [1, 2, 3, 5, 8, 10, 15, 20, 0]

    /// A new agent and the places, from the button at the bottom trailing corner.
    private var menu: FloatingMenu {
        let selected: String? = model.simple || tab == .chats ? "chats" : nil
        return FloatingMenu(items: HomePlaces.items(model), selected: selected, shown: !selecting) { item in
            HomePlaces.open(item, model: model, tab: $tab) { newAgent = .init() }
        }
    }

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

    /// Chats or History, as the home screen shows them.
    /// Chats and History kept alive once visited so switching tabs never tears down or
    /// rebuilds either list.
    @ViewBuilder private var lists: some View {
        let active: HomeTab = model.simple ? .chats : tab
        ChatsTabView(
            query: query,
            scope: scope,
            found: found,
            selecting: selecting,
            selected: selected,
            simple: model.simple,
            tab: $tab,
            selectedBinding: $selected,
            newAgent: $newAgent,
            stopping: $stopping,
            resuming: $resuming,
            newSandboxProject: $newSandboxProject,
            scrollBox: chatsScroll,
            release: release,
            deleteChosen: { deletingChosen = $0 },
            addToManager: { choosingManager = true },
            cancelSelecting: { withAnimation(.quietMotion) { selecting = false } }
        )
        .equatable()
        .overlay {
            if !model.simple && active == .history {
                HistoryList(query: query, tab: $tab, loaded: $historyLoaded)
            }
        }
        .onChange(of: active, initial: true) { _, chosen in
            chatsScroll.hidden = chosen != .chats
        }
    }

    /// The lists with the menu and the bar.
    private var framed: some View {
        lists
            // The menu floats over the list; choosing agents puts their actions in its place.
            .modifier(menu)
            .modifier(
                TopicListChrome(
                    query: $query, scope: $scope, searchActive: $searchActive, tab: $tab, selecting: $selecting, pops: pops,
                    editPins: { editingPins = true }, newProject: { newSandboxProject = true }))
    }

    /// The search field opens the one search over the chats, as the web's does:
    /// History and choosing agents filter in place.
    private var pops: Bool { (model.simple || tab == .chats) && !selecting }

    var body: some View {
        framed
        // Covered by a chat, as on a phone, it waits for when chats were last active.
        .onAppear { model.homeCovered = false }
        .onDisappear { model.homeCovered = true }
        .task {
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled else { return }
            ComposerField.warm()
        }
        .onChange(of: pops, initial: true) { _, popping in
            // Text a filter in place left behind goes as its list does.
            if popping && !query.isEmpty { query = "" }
        }
        .onChange(of: !searchActive && query.isEmpty) { _, left in
            // Cancelled: the next search starts on titles. Opening a chat keeps it.
            if left { scope = .initial }
        }
        .task(id: messageSearch) {
            // Titles filter as the owner types; messages wait for a pause and
            // scan away from the main actor, and a newer query cancels them.
            let search = messageSearch
            if let results = await model.state.messageResults(search.query, scope: search.scope) { found = results }
        }
        .onChange(of: selecting) { _, on in
            if !on { selected = [] }
        }
        .onChange(of: tab) { _, _ in selecting = false }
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
        .sheet(isPresented: $newSandboxProject) { NewSandboxProjectSheet().environment(model) }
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
            AgentDeletion.question(deletingChosen ?? []),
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
            Text(AgentDeletion.message(deletingChosen ?? []))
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
        .task(id: query.isEmpty) {
            // Searching also finds exited conversations, such as a paused coach.
            if !query.isEmpty && model.history.isEmpty { await model.refreshHistory() }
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

    /// Messages are searched on the chat list only.
    private var messageSearch: MessageSearch {
        MessageSearch(query: query, scope: tab == .chats ? scope : .titles)
    }
}

/// The `Chats` list extracted into its own `Equatable` view so switching tabs
/// in `TopicListView` never re-evaluates `rows` or rebuilds chat rows.
private struct ChatsTabView: View, Equatable {
    @Environment(AppModel.self) private var model
    var query: String
    var scope: SearchScope
    var found: MessageResults
    var selecting: Bool
    var selected: [String]
    var simple: Bool
    @Binding var tab: HomeTab
    @Binding var selectedBinding: [String]
    @Binding var newAgent: TopicListView.NewAgentTarget?
    @Binding var stopping: Topic?
    @Binding var resuming: HistoryEntry?
    @Binding var newSandboxProject: Bool
    var scrollBox: ListScrollBox
    var release: ([Topic]) -> Void
    var deleteChosen: ([AgentDeletion]) -> Void
    var addToManager: () -> Void
    var cancelSelecting: () -> Void

    @State private var expandedChats: Set<String> = []
    @AppStorage("collapsedProjects") private var collapsedRaw = ""
    @AppStorage(FoldedTeams.storageKey) private var foldedRaw = ""
    @AppStorage(TopicListView.projectLimitKey) private var projectLimit = 5
    @State private var labelRoom: CGFloat = 0
    @ScaledMetric(relativeTo: .subheadline) private var labelScale: CGFloat = 1

    static func == (lhs: ChatsTabView, rhs: ChatsTabView) -> Bool {
        lhs.query == rhs.query && lhs.scope == rhs.scope && lhs.found == rhs.found
            && lhs.selecting == rhs.selecting && lhs.selected == rhs.selected && lhs.simple == rhs.simple
    }

    var body: some View {
        List {
            Group {
                if simple {
                    simpleRows
                } else {
                    HomeTabs(tab: $tab, command: model.homeListing.transcription ? { model.enterCommand() } : nil)
                        .background { ListScrollAttach(box: scrollBox) }
                    rows
                }
            }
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
        let searching = ChatState.searchable(query)
        let titles = !searching || scope.findsTitles
        let unfiltered = listing.tree(exited: true, starting: model.resumingTopics)
        // All agents (live and exited) in the server's order; status dot distinguishes them.
        let tree = ((searching && titles)
            ? listing.tree(filter: query, exited: true, starting: model.resumingTopics)
            : unfiltered)
            .withStatuses(model.sandboxProjects[""] ?? [], jobs: model.jobs, groups: listing.groups)
            // Each chat once: a member beneath a manager elsewhere leaves its own project's top level.
            .once(dropEmpty: searching && titles)
        if searching && scope.findsMessages && !found.hits.isEmpty {
            Section("Messages") {
                ForEach(found.hits) { hit in
                    RouteLink(route: .topic(hit.topic), button: true) {
                        SearchHitRow(hit: hit, query: found.query)
                    }
                }
            }
        }
        if titles {
            if let master = tree.master {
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
            // Each project's agents by state, exited ones counted too.
            let summaries = Dictionary(
                ProjectSummary.list(tree: unfiltered, history: model.history)
                    .map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
            ForEach(tree.sections) { section in
                let folded = query.isEmpty && collapsed.contains(section.title)
                Section {
                    if !folded {
                        // A team counts as one: its members show with their manager.
                        let limit = searching || projectLimit <= 0 ? section.rows.count : projectLimit
                        // Folded teams unfold while the titles filter the list, so matches show.
                        // A dragged manager's team folds until the drop.
                        let folds = FoldedTeams(foldedRaw + (model.rowDrag.flatMap { $0.shown ? "\n\($0.id)" : nil } ?? ""))
                        let filtered = !query.trimmingCharacters(in: .whitespaces).isEmpty
                        // A project's chats beneath it, whatever checkout or worktree each runs in;
                        // a manager's team beneath it, a sub-manager's beneath that.
                        let lines = section.rows.prefix(limit).flatMap { $0.lines(folded: folds, searching: filtered) }
                        // Each row moves only among its siblings: its level, beneath the same manager, in its group.
                        let moves = !filtered && !selecting
                        ForEach(Array(lines.enumerated()), id: \.element.id) { at, line in
                            let team = filtered ? nil : TeamFold(row: line.row, folded: folds.contains(line.row.id)) { fold(line.row.id) }
                            chatRow(
                                line.topic, depth: line.depth, ancestors: line.ancestors, team: team, row: line.row,
                                siblings: moves ? { TreeSection.siblings(lines, at: at) } : nil)
                        }
                        if section.rows.count > limit {
                            RouteLink(route: .project(section.title), button: true) {
                                Text("See all \(section.topics.count) agents")
                                    .font(Quiet.Fonts.rowSecondary.weight(.medium))
                                    .foregroundStyle(Quiet.muted)
                                    .frame(minHeight: 36)
                                    .padding(.leading, TopicRow.mark(nested: false, shrunk: false) + 12)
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
                        plus: model.startsAgents(in: section.title))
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
                                    pinned: pinnedProject, need: need, fit: fit,
                                    color: model.projectColor(section.title, group: section.id))
                            }
                            .buttonStyle(.plain)
                            .accessibilityHint("Opens the project and shows its agents; on the open project, hides them")
                            if todos > 0 && fit.extras {
                                Button {
                                    Haptics.select()
                                    model.show(.projectTasks(section.title))
                                } label: {
                                    HeaderCount(count: todos, symbol: "checklist")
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
                                    HeaderCount(count: scheduled, symbol: "calendar.badge.clock")
                                }
                                .buttonStyle(.plain)
                                .textCase(nil)
                                .accessibilityLabel("\(section.title) schedules, \(scheduled)")
                                .accessibilityIdentifier("project-schedules-\(section.title)")
                            }
                            if model.startsAgents(in: section.title) {
                                NewAgentHere(project: section.title) { newAgent = .init(project: section.title, here: true) }
                            }
                            Menu { projectMenu(section.title, group: section.id) } label: { SectionMenuLabel() }
                                .accessibilityIdentifier("project-menu-\(section.title)")
                        }
                        // The room the row has, never what its label takes: measure on the first section
                        // only instead of attaching a geometry observer to every section header while scrolling.
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .modifier(FirstSectionRoom(measure: section.id == tree.sections.first?.id, room: $labelRoom))
                        Hairline()
                    }
                    .padding(.top, Quiet.Metrics.sectionAbove - 8)
                    .padding(.bottom, 2)
                    .quietHeaderSurface(EdgeInsets(top: 0, leading: Quiet.Metrics.gutter - 4, bottom: 0, trailing: Quiet.Metrics.gutter - 8))
                    .contextMenu { projectMenu(section.title, group: section.id) }
                }
            }
        }
        // The list ends with a new project, empty or not: a person's first one included.
        if titles && !searching && !selecting {
            Button {
                Haptics.select()
                newSandboxProject = true
            } label: {
                Label("New Project", systemImage: "shippingbox")
                    .font(.subheadline)
                    .frame(maxWidth: .infinity, minHeight: 36)
            }
            .buttonStyle(.plain)
            .foregroundStyle(.tint)
            .listRowSeparator(.hidden)
            .accessibilityIdentifier("new-sandbox-project")
        }
        if searching {
            // Exited conversations without a chat are found here too, ready to
            // resume; one whose chat is listed is found as its chat.
            let exited = model.history.filter { entry in
                entry.exited && entry.matches(query) && !(entry.topic.map { model.listing.topics[$0] != nil } ?? false)
            }.mutedLast(\.muted).prefix(20)
            if !exited.isEmpty {
                Section("Exited") {
                    ForEach(Array(exited)) { entry in
                        Button { resuming = entry } label: { HistoryRow(entry: entry) }
                            .buttonStyle(.plain)
                            .listRowInsets(TopicRow.insets)
                    }
                }
            }
        }
        if tree.master == nil && tree.listsNothing && query.isEmpty {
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

    /// Simple mode's home: the Master, then each project's chats, flat (a
    /// team's members are ordinary chats), newest first whether their agents
    /// run or not, the newest six and every one working or needing the person
    /// until Show more.
    @ViewBuilder
    private var simpleRows: some View {
        let listing = model.homeListing
        let filter = query.trimmingCharacters(in: .whitespaces)
        let tree = listing.tree(filter: filter, exited: true, starting: model.resumingTopics)
            .withStatuses(model.sandboxProjects[""] ?? [], jobs: model.jobs, groups: listing.groups)
            .once(dropEmpty: !filter.isEmpty)
        let sections = SimpleHome.sections(tree, activity: listing.lastActive)
        if let master = tree.master {
            RouteLink(route: .topic(master.id), highlight: false, button: true) {
                TopicRow(topic: master, title: "Master", icon: "crown.fill").equatable()
            }
            .listRowInsets(TopicRow.insets)
            .accessibilityIdentifier("topic-master")
            .modifier(ChatActions(topic: master, title: "Master", stop: { stopping = $0 }))
        }
        ForEach(sections) { section in
            let folded = filter.isEmpty && collapsed.contains(section.title)
            // A search shows every match.
            let expanded = !filter.isEmpty || expandedChats.contains(section.id)
            Section {
                if !folded {
                    ForEach(section.shown(expanded: expanded)) { chatRow($0) }
                    let more = section.hidden(expanded: expanded)
                    if more > 0 {
                        Button {
                            Haptics.select()
                            withAnimation(.quietMotion) { expandedChats.insert(section.id) }
                        } label: {
                            Text("Show \(more) more")
                                .font(Quiet.Fonts.rowSecondary.weight(.medium))
                                .foregroundStyle(Quiet.muted)
                                .frame(minHeight: 36)
                                .padding(.leading, Quiet.Metrics.mark + Quiet.Metrics.markGap)
                        }
                        .buttonStyle(.plain)
                        .listRowInsets(TopicRow.insets)
                        .accessibilityIdentifier("chats-more-\(section.title)")
                    }
                }
            } header: {
                simpleHeader(section.section, folded: folded)
            }
        }
        if tree.master == nil && tree.listsNothing && filter.isEmpty {
            if !model.synced && model.link != .online {
                Section { ForEach(0..<4, id: \.self) { _ in SkeletonRow() } }
            } else {
                ContentUnavailableView {
                    Label("No chats yet", systemImage: "bubble.left.and.bubble.right")
                } description: {
                    Text("Start an agent in a project, and talk to it here.")
                } actions: {
                    Button("New Agent") { newAgent = .init() }.buttonStyle(.borderedProminent)
                }
                .listRowBackground(Color.clear)
            }
        }
    }

    /// A project's header in Simple mode: fold, its name and sandbox, and a new agent there.
    private func simpleHeader(_ section: TreeSection, folded: Bool) -> some View {
        VStack(spacing: Quiet.Metrics.sectionBelow) {
            HStack(spacing: 2) {
                FoldChevron(project: section.title, folded: folded, noun: "chats") {
                    withAnimation(.quietMotion) { toggle(section.title) }
                }
                Button {
                    tapHeader(section.title)
                } label: {
                    SimpleProjectHeader(section: section, color: model.projectColor(section.title, group: section.id))
                }
                .buttonStyle(.plain)
                .accessibilityHint("Opens the project and shows its chats; on the open project, hides them")
                if model.startsAgents(in: section.title) {
                    NewAgentHere(project: section.title) { newAgent = .init(project: section.title, here: true) }
                }
            }
            Hairline()
        }
        .padding(.top, Quiet.Metrics.sectionAbove - 8)
        .padding(.bottom, 2)
        .quietHeaderSurface(EdgeInsets(top: 0, leading: Quiet.Metrics.gutter - 4, bottom: 0, trailing: Quiet.Metrics.gutter - 8))
        .contextMenu { projectMenu(section.title, group: section.id) }
    }

    /// A project's actions, from its label's `···` and its long press: a view of their
    /// own, as whether the project has unread chats changes with any new message.
    private func projectMenu(_ project: String, group: String) -> some View {
        ProjectMenu(project: project, group: group) { newAgent = .init(project: project, here: true) }
    }

    private func chatRow(
        _ topic: Topic, depth: Int = 0, ancestors: [String] = [], team: TeamFold? = nil, row: TreeRow? = nil,
        siblings: (() -> [String])? = nil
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
            pinned: row?.pinned == true, siblings: siblings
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
        if !model.simple {
            Button {
                Task { await model.setPinned(project: project, !model.pins.pinned(project: project)) }
            } label: {
                model.pins.pinned(project: project)
                    ? Label("Unpin Project", systemImage: "pin.slash") : Label("Pin Project", systemImage: "pin")
            }
        }
        if model.startsAgents(in: project) {
            Button { newAgentHere() } label: {
                Label("New Agent Here", systemImage: "plus.bubble")
            }
        }
        if model.listing.personalHub && !model.simple {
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
private struct FoldChevron: View {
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
struct TopicListChrome: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var query: String
    @Binding var scope: SearchScope
    @Binding var searchActive: Bool
    @Binding var tab: HomeTab
    @Binding var selecting: Bool
    /// The field opens the search rather than filtering the list.
    var pops = false
    var editPins: () -> Void
    var newProject: () -> Void = {}
    @State private var width: CGFloat = 0
    @State private var markAllConfirming = false
    /// Each round button in the bar, grown with Dynamic Type.
    @ScaledMetric(relativeTo: .body) private var button: CGFloat = 44

    /// What the counts may take: the bar less its margins, the buttons at the
    /// right, and the padding of the glass behind each side on iOS 26.
    private var titleRoom: CGFloat {
        var buttons: CGFloat = selecting ? button * 1.8 : model.simple ? button : model.homeListing.transcription ? button * 2 : button
        if !selecting && model.hasHomeUnreadChats { buttons += button }
        return width - 32 - buttons - 56
    }

    func body(content: Content) -> some View {
        let listing = model.homeListing
        let filter = query.trimmingCharacters(in: .whitespaces)
        content
        // In the navigation bar's drawer, always: on iOS 26 the default puts it at the
        // bottom, under the floating dock, where the two overlapped.
        .searchable(
            text: Binding(get: { pops ? "" : query }, set: { text in if pops { if !text.isEmpty { model.openSearch(text) } } else { query = text } }),
            isPresented: Binding(get: { pops ? false : searchActive }, set: { on in if pops { if on { model.openSearch() } } else { searchActive = on } }),
            placement: .navigationBarDrawer(displayMode: .always),
            prompt: pops ? (model.simple ? "Chats and projects" : "Chats, projects, messages")
                : model.simple ? "Chats and projects" : tab == .chats ? scope.prompt : "History")
        .searchScopes($scope) {
            // Simple finds chats and projects by name alone; the search has scopes of its own.
            if tab == .chats && !model.simple && !pops {
                ForEach(SearchScope.allCases, id: \.self) { Text($0.rawValue).tag($0) }
            }
        }
        // No title shows: the bar holds the counts, so nothing above the search
        // field takes a row of its own; pushed screens still go back to "Vendetta".
        .navigationTitle("Vendetta")
        .navigationBarTitleDisplayMode(.inline)
        .background {
            GeometryReader { geometry in
                Color.clear
                    .onAppear { width = geometry.size.width }
                    .onChange(of: geometry.size.width) { _, new in width = new }
            }
        }
        .toolbar {
            // The title stays for VoiceOver and the back button; an empty view takes its place in the bar.
            ToolbarItem(placement: .principal) {
                Color.clear.frame(width: 1, height: 1)
                    .accessibilityLabel("Vendetta")
                    .accessibilityAddTraits(.isHeader)
            }
            // The counts at the leading edge, level with the buttons, as plain
            // words with no glass behind; nothing when there are none. Mark all
            // as read asks there, where there is room for its question.
            if markAllConfirming && !selecting {
                leading { MarkAllReadConfirm(confirming: $markAllConfirming) }
            } else {
                leading { HomeLeadingStatus(room: titleRoom) }
            }
            if selecting {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") {
                        Haptics.select()
                        withAnimation(.quietMotion) { selecting = false }
                    }
                    .fontWeight(.semibold)
                    .accessibilityIdentifier("select-done")
                }
            } else {
                if model.hasHomeUnreadChats {
                    ToolbarItem(placement: .topBarTrailing) { MarkAllReadButton(confirming: $markAllConfirming) }
                }
                items(listing)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) { ConnectionBanner() }
        .refreshable { model.reconnectNow() }
        // The question goes after a while, or once nothing is unread.
        .task(id: markAllConfirming) {
            guard markAllConfirming else { return }
            try? await Task.sleep(for: .seconds(5))
            guard !Task.isCancelled else { return }
            withAnimation(.quietMotion) { markAllConfirming = false }
        }
        .onChange(of: !model.hasHomeUnreadChats || selecting) { _, gone in
            if gone { markAllConfirming = false }
        }
        // Agents moving animate; typing filters at once.
        .animation(.quietMotion, value: HomeLayoutKey(listing))
        .modifier(ChatModalHost())
    }

    /// A bar item at the leading edge with no glass behind it, where iOS 26 has one.
    @ToolbarContentBuilder
    private func leading<V: View>(@ViewBuilder _ content: () -> V) -> some ToolbarContent {
        if #available(iOS 26.0, *) {
            ToolbarItem(placement: .topBarLeading, content: content).sharedBackgroundVisibility(.hidden)
        } else {
            ToolbarItem(placement: .topBarLeading, content: content)
        }
    }

    private struct HomeLeadingStatus: View {
        @Environment(AppModel.self) private var model
        var room: CGFloat

        var body: some View {
            if HomeStatus.shows(model) {
                HomeStatus(room: room)
            }
        }
    }

    /// Voice and the rest of the home screen's actions, at the top right;
    /// the dock holds the places and a new agent.
    @ToolbarContentBuilder
    private func items(_ listing: Listing) -> some ToolbarContent {
        if model.simple {
            // Simple: a new project is the one thing past the dock's.
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button(action: newProject) { Label("New Project", systemImage: "shippingbox") }
                        .accessibilityIdentifier("home-new-project")
                } label: {
                    Image(systemName: "ellipsis")
                }
                .accessibilityLabel("More")
                .accessibilityIdentifier("home-more")
            }
        } else {
            advancedItems(listing)
        }
    }

    @ToolbarContentBuilder
    private func advancedItems(_ listing: Listing) -> some ToolbarContent {
        if listing.transcription {
        ToolbarItem(placement: .topBarTrailing) {
            Button {
                Haptics.select()
                // Talk to Master without leaving the screen you are on.
                model.startVoiceMode(topic: listing.tree(filter: "").master?.id)
            } label: {
                Image(systemName: "waveform")
            }
            .accessibilityLabel("Talk to Master")
            .accessibilityIdentifier("voice-master")
        }
        }
        ToolbarItem(placement: .topBarTrailing) {
            Menu {
                Button {
                    withAnimation(.quietMotion) { selecting = true }
                } label: {
                    Label("Select Agents", systemImage: "checkmark.circle")
                }
                .accessibilityHint("Choose agents to put in a manager's team, or to delete")
                .accessibilityIdentifier("select-agents")
                if listing.personalHub {
                    Button {
                        // Tasks opens in its calendar view.
                        UserDefaults.standard.set(true, forKey: "tasksCalendar")
                        model.show(.tasks)
                    } label: {
                        Label("Calendar", systemImage: "calendar")
                    }
                }
                Button(action: editPins) { Label("Edit Pins", systemImage: "pin") }
                Button(action: newProject) { Label("New Project", systemImage: "shippingbox") }
                    .accessibilityIdentifier("home-new-project")
            } label: {
                Image(systemName: "ellipsis")
            }
            .accessibilityLabel("More")
            .accessibilityIdentifier("home-more")
        }
    }
}

/// The end of a conversation, shown when a row is held.
/// Mark all as read, at the home screen's top right while anything is
/// unread. A tap asks first, at the bar's leading edge, so a stray tap clears
/// nothing; asking, it cancels.
struct MarkAllReadButton: View {
    @Binding var confirming: Bool

    var body: some View {
        Button {
            Haptics.select()
            withAnimation(.quietMotion) { confirming.toggle() }
        } label: {
            Image(systemName: confirming ? "xmark" : "checkmark.message")
        }
        .accessibilityLabel(confirming ? "Cancel" : "Mark all as read")
        .accessibilityHint(confirming ? "" : "Asks before marking every unread chat read")
        .accessibilityIdentifier(confirming ? "mark-all-read-cancel" : "mark-all-read")
    }
}

/// The question Mark all as read asks, in the counts' place: one more tap
/// marks every unread chat.
struct MarkAllReadConfirm: View {
    @Environment(AppModel.self) private var model
    @Binding var confirming: Bool

    var body: some View {
        let count = model.homeUnreadChats
        Button {
            withAnimation(.quietMotion) { confirming = false }
            model.markAllRead()
        } label: {
            Label(count == 1 ? "Mark 1 chat as read" : "Mark \(count) chats as read", systemImage: "checkmark")
                .labelStyle(.titleAndIcon)
                .font(Quiet.Fonts.rowSecondary.weight(.semibold))
                .foregroundStyle(Color.accentColor)
                .lineLimit(1)
                .fixedSize()
        }
        .buttonStyle(.plain)
        .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
        .accessibilityIdentifier("mark-all-read-confirm")
    }
}

struct ChatPreview: View {
    @Environment(AppModel.self) private var model
    let topic: String?
    static let count = 12

    var body: some View {
        let feed = model.feed(topic)
        let messages = Array(feed.messages.suffix(Self.count))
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
                        ForEach(Array(messages.enumerated()), id: \.element.id) { index, message in
                            let last = index == messages.count - 1 || !ChatView.sameRun(message, messages[index + 1])
                            MessageRow(
                                message: message, latest: false, running: false, lastInRun: last,
                                reply: { _ in }, open: { _ in })
                                .padding(.top, index == 0 || !ChatView.sameRun(messages[index - 1], message) ? 8 : 0)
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
    var topic: Topic
    var title: String
    /// How deep beneath a top-level chat it is drawn.
    var depth = 0
    /// The chats it is drawn beneath, the top first: its manager here last.
    var ancestors: [String] = []
    /// A manager's team, which the row folds and unfolds.
    var team: TeamFold? = nil
    var choice: Choice? = nil
    /// The owner pinned its agent: its menu unpins it.
    var pinned = false
    /// The rows a drag may move it among, itself included, read when a drag starts; nil when it
    /// does not move, as while choosing or searching.
    var siblings: (() -> [String])? = nil
    var stop: (Topic) -> Void

    var body: some View {
        let row = TopicRow(topic: topic, title: title, depth: depth).equatable()
            .modifier(TeamFoldActions(team: team))
        if choice == nil {
            content(row)
                .modifier(ChatActions(topic: topic, title: title, stop: stop, under: ancestors.last, pinned: pinned))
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
                        .padding(.leading, TopicRow.mark(nested: depth > 0, shrunk: false) + 12)
                        .padding(.top, -6)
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
                .background { TeamRails(rails: rails, leading: base.leading, shrunk: model.rowDrag?.shown == true) }
                .listRowInsets(base)
        }
    }

    /// One rail for each manager above the row, in that manager's colour,
    /// under its mark; and its own, from beneath its mark, while its team
    /// shows below it.
    private var rails: [TeamRails.Rail] {
        var rails: [TeamRails.Rail] = []
        // Deeper than the list nests, the rest of a team shows at the last level.
        for (level, id) in ancestors.suffix(depth).enumerated() {
            guard let manager = model.listing.topics[id] else { continue }
            rails.append(.init(level: level, color: model.managerColor(manager), fromMark: false))
        }
        if let team, !team.folded {
            rails.append(.init(level: depth, color: model.managerColor(topic), fromMark: true))
        }
        return rails
    }
}

/// A team's rails down the left of its rows, drawn behind the row and out
/// through its leading inset: 2 pt, centred under each manager's mark, in
/// that manager's colour (grey while it has none).
struct TeamRails: View {
    struct Rail: Hashable {
        /// The manager's depth: where its mark sits.
        var level: Int
        var color: UInt32?
        /// The manager's own row: from beneath its mark down.
        var fromMark: Bool
    }

    var rails: [Rail]
    /// The row's leading inset, which the rails reach back through.
    var leading: CGFloat
    /// While a row is dragged, the marks are smaller.
    var shrunk = false
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    var body: some View {
        ZStack(alignment: .topLeading) {
            Color.clear
            ForEach(rails, id: \.self) { rail in
                let mark = TopicRow.mark(nested: rail.level > 0, shrunk: shrunk) * min(scale, 1.6)
                let x = TopicRow.insets(depth: rail.level).leading + mark / 2 - 1
                Rectangle()
                    .fill(rail.color.map(Quiet.project) ?? Quiet.rule2)
                    .frame(width: 2)
                    .padding(.top, rail.fromMark ? TopicRow.pad(shrunk: shrunk) + mark + 6 : 0)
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

/// A chat's action chosen from a menu drawn elsewhere, as the board's own
/// long-press menu, for `ChatActions` to carry out the way its own menu does.
struct ChatActionRequest: Equatable {
    let id = UUID()
    var action: ChatAction
}

extension ChatAction {
    var title: String {
        switch self {
        case .open: "Open Chat"
        case .interrupt: "Interrupt"
        case .voiceNote: "Send Voice Note"
        case .read: "Mark as Read"
        case .pin: "Pin"
        case .unpin: "Unpin"
        case .mute: "Mute"
        case .unmute: "Unmute"
        case .keep: "Keep"
        case .unkeep: "Don’t Keep"
        case .ephemeral: "Make Ephemeral"
        case .notEphemeral: "Not Ephemeral"
        case .terminal: "View Terminal"
        case .rename: "Rename…"
        case .picture: "Change Picture…"
        case .removeFromManager: "Remove from Manager"
        case .managers: "Managers…"
        case .teamChoices: "Team Model & Effort…"
        case .stopManaging: "Stop Managing…"
        case .retry: "Retry Start"
        case .start: "Start"
        case .restart: "Restart"
        case .pause: "Pause Agent"
        case .stop: "Stop Agent"
        case .delete: "Delete Agent…"
        }
    }

    /// What the menu reads for `topic` drawn beneath `under`: Remove from
    /// Manager names the team it leaves.
    func title(for topic: Topic, under: String?, in topics: [String: Topic]) -> String {
        guard self == .removeFromManager else { return title }
        let from = under.flatMap { topic.managers.contains($0) ? $0 : nil } ?? (topic.managers.count == 1 ? topic.managers[0] : nil)
        guard let from else { return "Remove from Every Team" }
        guard let name = topics[from]?.title else { return title }
        return "Remove from \(TeamTag.shortened(name))’s Team"
    }

    var symbol: String {
        switch self {
        case .open: "bubble.left"
        case .interrupt: "hand.raised"
        case .voiceNote: "mic"
        case .read: "envelope.open"
        case .pin: "pin"
        case .unpin: "pin.slash"
        case .mute: "bell.slash"
        case .unmute: "bell"
        case .keep: "bookmark"
        case .unkeep: "bookmark.slash"
        case .ephemeral: "flame"
        case .notEphemeral: "infinity"
        case .terminal: "apple.terminal"
        case .rename: "pencil"
        case .picture: "face.smiling"
        case .removeFromManager: "person.badge.minus"
        case .managers: "person.2.badge.gearshape"
        case .teamChoices: "slider.horizontal.3"
        case .stopManaging: "person.2.slash"
        case .retry: "arrow.clockwise"
        case .start: "play.circle"
        case .restart: RestartSymbol.name
        case .pause: "pause.circle"
        case .stop: "stop.circle"
        case .delete: "trash"
        }
    }
}

/// A chat's actions wherever it is listed: swipe left to delete, stop, pin, or
/// record a voice note, right to mark read, and the same in its context menu.
/// As a `.menu`, the content is instead a button that opens the same actions;
/// as `.requests`, the content is left alone and carries out the actions
/// `request` names, chosen from a menu drawn elsewhere. `interrupt` puts
/// Interrupt first, where the agent's terminal shows. `stop` asks before stopping.
@MainActor
@Observable
final class ChatModalPresenter {
    enum Sheet: Identifiable {
        case managers(String)
        case picture(String)
        case record(topic: String, title: String)
        case team(String)

        var id: String {
            switch self {
            case .managers(let topic): "managers:\(topic)"
            case .picture(let topic): "picture:\(topic)"
            case .record(let topic, _): "record:\(topic)"
            case .team(let topic): "team:\(topic)"
            }
        }
    }

    enum Dialog: Equatable {
        case delete(topic: String, title: String)
        case dissolve(topic: String, title: String)
        case restart(String)
        case openManagers([Topic])

        var isConfirmation: Bool {
            switch self {
            case .delete, .dissolve, .restart: true
            case .openManagers: false
            }
        }
    }

    var sheet: Sheet?
    var dialog: Dialog?
    var rename: (topic: String, title: String)?
}

private struct ChatModalPresenterKey: EnvironmentKey {
    static let defaultValue: ChatModalPresenter? = nil
}

extension EnvironmentValues {
    var chatModals: ChatModalPresenter? {
        get { self[ChatModalPresenterKey.self] }
        set { self[ChatModalPresenterKey.self] = newValue }
    }
}

/// Hosts one shared sheet, alert, and confirmation-dialog presenter for a whole screen
/// of chat rows so individual rows carry zero modal state or presentation modifiers.
struct ChatModalHost: ViewModifier {
    @Environment(AppModel.self) private var model
    @State private var presenter = ChatModalPresenter()

    private var confirmationTitle: String {
        switch presenter.dialog {
        case .delete(let topic, let title): AgentDeletion.question([.chat(topic, title: title)])
        case .dissolve(_, let title): "Stop managing \(title)'s team?"
        case .restart(let topic): "Restart \(model.listing.displayName(topic))?"
        case .openManagers, nil: ""
        }
    }

    func body(content: Content) -> some View {
        content
            .environment(\.chatModals, presenter)
            .sheet(item: $presenter.sheet) { sheet in
                switch sheet {
                case .managers(let topic):
                    ManagersSheet(topic: topic).environment(model)
                case .picture(let topic):
                    ChatPictureSheet(topic: topic).environment(model)
                case .record(let topic, let title):
                    QuickVoiceNote(topic: topic, title: title)
                        .environment(model)
                        .presentationDetents([.height(250)])
                        .presentationDragIndicator(.visible)
                case .team(let topic):
                    TeamChoicesSheet(topic: topic).environment(model)
                }
            }
            .confirmationDialog(
                confirmationTitle,
                isPresented: Binding(
                    get: { presenter.dialog?.isConfirmation == true },
                    set: { if !$0 && presenter.dialog?.isConfirmation == true { presenter.dialog = nil } }),
                titleVisibility: .visible
            ) {
                switch presenter.dialog {
                case .delete(let topic, let title):
                    Button("Delete", role: .destructive) { Task { await model.delete([.chat(topic, title: title)]) } }
                case .dissolve(let topic, _):
                    Button("Stop Managing", role: .destructive) { Task { await model.release([topic]) } }
                case .restart(let topic):
                    Button("Restart", role: .destructive) { Task { await model.restart(topic: topic, force: true) } }
                case .openManagers, nil:
                    EmptyView()
                }
            } message: {
                switch presenter.dialog {
                case .delete(let topic, let title):
                    Text(AgentDeletion.message([.chat(topic, title: title)]))
                case .dissolve(_, let title):
                    Text("Its members keep running, each on its own. Vendetta tells \(title).")
                case .restart:
                    Text(forceRestartPrompt())
                case .openManagers, nil:
                    EmptyView()
                }
            }
            .confirmationDialog(
                "Open a Manager's Chat",
                isPresented: Binding(
                    get: { if case .openManagers = presenter.dialog { true } else { false } },
                    set: { if !$0, case .openManagers = presenter.dialog { presenter.dialog = nil } }),
                titleVisibility: .visible
            ) {
                if case .openManagers(let managers) = presenter.dialog {
                    ForEach(managers) { manager in
                        Button(manager.title) { model.push(.topic(manager.id)) }
                    }
                }
            }
            .modifier(
                RenameAlert(
                    topic: presenter.rename?.topic ?? "",
                    title: presenter.rename?.title ?? "",
                    isPresented: Binding(get: { presenter.rename != nil }, set: { if !$0 { presenter.rename = nil } })))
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
            .map { Row(id: $0.id, group: $0.group, managers: $0.managers, exited: $0.state == .exited, master: $0.master) }
            .sorted { $0.id < $1.id }
    }
}

struct ChatActions: ViewModifier {
    enum Placement { case row, menu, requests }

    @Environment(AppModel.self) private var model
    @Environment(AudioPlayback.self) private var playback
    @Environment(\.chatModals) private var modals
    var topic: Topic
    var title: String
    var stop: (Topic) -> Void
    var interrupt = false
    var placement = Placement.row
    /// With `.requests`, the action to carry out; it is cleared as it starts, so it never runs twice.
    var request: Binding<ChatActionRequest?>? = nil
    /// The manager the chat is drawn beneath: Remove from Manager takes it out
    /// of that team alone. Elsewhere it leaves every team.
    var under: String? = nil
    /// The owner pinned its agent: Unpin in place of Pin.
    var pinned = false
    /// Now, ticking only while its agent is stopping, so Stop's label counts.
    @State private var now = Date()

    func body(content: Content) -> some View {
        Group {
            switch placement {
            case .row: row(content)
            case .menu: Menu { items } label: { content }
            case .requests: content
            }
        }
        .modifier(ActiveStopTicker(stoppingMs: topic.stoppingMs, now: $now))
        .onChange(of: request?.wrappedValue?.id, initial: true) {
            guard let chosen = request?.wrappedValue else { return }
            request?.wrappedValue = nil
            perform(chosen.action)
        }
    }

    private func row(_ content: Content) -> some View {
        return content
            .swipeActions(edge: .leading) {
                if model.feed(topic.id).homeUnread > 0 {
                    Button {
                        model.markRead(topic.id)
                    } label: {
                        Label("Read", systemImage: "envelope.open")
                    }
                    .tint(.blue)
                }
            }
            .swipeActions(edge: .trailing) {
                // A read-only chat, its worker out of reach, keeps none of these.
                let away = model.unreachableWorker(topic) != nil
                if !topic.master && topic.access.manages && !away {
                    Button { modals?.dialog = .delete(topic: topic.id, title: title) } label: { Label("Delete", systemImage: "trash") }
                        .tint(.red)
                }
                // Simple stops an agent only while it works; a new agent's start is never stopped.
                if (model.simple ? topic.state == .running || topic.state == .starting : topic.state != .exited)
                    && topic.access.manages && !topic.starting && model.unreachableWorker(topic) == nil
                {
                    let control = stopControl(topic, now: now)
                    Button { stop(topic) } label: {
                        control.phase != "stop" ? Label(control.label, systemImage: StopControlSymbol.of(control))
                            : topic.declared != nil ? Label("Pause", systemImage: "pause.circle") : Label("Stop", systemImage: "stop.circle")
                    }
                    .tint(control.destructive ? .red : .gray)
                    .disabled(control.action == nil)
                }
                if !topic.master && topic.access.manages && !model.simple && !away {
                    Button { perform(pinned ? .unpin : .pin) } label: {
                        pinned ? Label(ChatAction.unpin.title, systemImage: ChatAction.unpin.symbol)
                            : Label(ChatAction.pin.title, systemImage: ChatAction.pin.symbol)
                    }
                    .tint(.orange)
                }
                if topic.access.drives && !topic.starting && !away {
                    Button {
                        Haptics.select()
                        modals?.sheet = .record(topic: topic.id, title: title)
                    } label: {
                        Label("Voice Note", systemImage: "mic.fill")
                    }
                    .tint(.app)
                }
            }
            .contextMenu {
                items
            } preview: {
                ChatPreview(topic: topic.id).environment(model).environment(playback)
            }
    }

    /// The shared list: Interrupt first where the terminal shows, so it never moves.
    @ViewBuilder private var items: some View {
        let sections = ChatAction.menu(
            for: topic, interrupt: interrupt, voice: model.listing.transcription,
            simple: model.simple, unread: model.hasUnread(chats: [topic.id]), unreachable: model.unreachableWorker(topic) != nil,
            pinned: pinned)
        ForEach(Array(sections.enumerated()), id: \.offset) { index, section in
            if index > 0 { Divider() }
            // The plugins' items, a group of their own before the last (stopping and deleting).
            if index == sections.count - 1 && model.unreachableWorker(topic) == nil {
                PluginMenuItems(topic: topic.id, live: topic.state != .exited, trailing: true)
            }
            ForEach(section, id: \.self) { action in
                if action == .stop || action == .pause, case let control = stopControl(topic, now: now), control.phase != "stop" {
                    // Stopping counts, then Force stop, which asks first as Stop does.
                    Button(role: control.destructive ? .destructive : nil) { perform(action) } label: {
                        Label(control.label, systemImage: StopControlSymbol.of(control))
                    }
                    .disabled(control.action == nil)
                } else {
                    Button(role: action.destructive ? .destructive : nil) { perform(action) } label: {
                        Label(action.title(for: topic, under: under, in: model.listing.topics), systemImage: action.symbol)
                    }
                    .disabled(
                        !ChatAction.enabled(action, topic: topic, interrupting: model.interrupting.contains(topic.id))
                            || (action == .restart && model.restarting.contains(topic.id)))
                }
            }
            if index == 0 && placement == .row { ManagerMenuItems(topic: topic, under: under) }
        }
    }

    /// Carries out a chosen action; stopping and deleting ask first.
    private func perform(_ action: ChatAction) {
        switch action {
        case .open: model.push(.topic(topic.id))
        case .interrupt:
            guard ChatAction.enabled(.interrupt, topic: topic, interrupting: model.interrupting.contains(topic.id)) else { return }
            Task { await model.interrupt(topic: topic.id) }
        case .voiceNote: modals?.sheet = .record(topic: topic.id, title: title)
        case .read: model.markRead(chats: [topic.id])
        case .pin, .unpin: Task { await model.setPinned(topic: topic.id, action == .pin) }
        case .mute, .unmute: Task { await model.setMuted(topic: topic.id, action == .mute) }
        case .keep, .unkeep: Task { await model.setKept(topic: topic.id, action == .keep) }
        case .ephemeral, .notEphemeral: Task { await model.setEphemeral(topic: topic.id, action == .ephemeral) }
        case .terminal: model.inspect(topic: topic.id)
        case .rename: modals?.rename = (topic.id, title)
        case .picture: modals?.sheet = .picture(topic.id)
        case .removeFromManager:
            // Beneath one of its managers, that one's team; elsewhere, its only one's or every team.
            let from = under.flatMap { topic.managers.contains($0) ? $0 : nil } ?? (topic.managers.count == 1 ? topic.managers[0] : nil)
            Task { await model.release([topic.id], from: from) }
        case .managers: modals?.sheet = .managers(topic.id)
        case .teamChoices: modals?.sheet = .team(topic.id)
        case .stopManaging: modals?.dialog = .dissolve(topic: topic.id, title: title)
        case .retry: Task { await model.retryStart(topic: topic.id) }
        case .start:
            if let declared = topic.declared { Task { await model.startDeclared(folder: declared.folder, id: declared.id) } }
        case .restart:
            Task {
                if await model.restart(topic: topic.id) { modals?.dialog = .restart(topic.id) }
            }
        case .stop, .pause: stop(topic)
        case .delete: modals?.dialog = .delete(topic: topic.id, title: title)
        }
    }
}

private struct ActiveStopTicker: ViewModifier {
    var stoppingMs: Int64?
    @Binding var now: Date

    func body(content: Content) -> some View {
        if stoppingMs != nil {
            content.modifier(StopTicker(stoppingMs: stoppingMs, now: $now))
        } else {
            content
        }
    }
}

/// Ticks `now` while a chat's agent is stopping, each time its Stop control's
/// label changes ("Stopping 0:07", then Force stop); idle otherwise.
struct StopTicker: ViewModifier {
    var stoppingMs: Int64?
    @Binding var now: Date

    func body(content: Content) -> some View {
        content.task(id: stoppingMs) {
            while !Task.isCancelled {
                now = Date()
                guard let wait = stopControl(stoppingMs: stoppingMs, nowMs: Int64(now.timeIntervalSince1970 * 1000)).redrawInMs
                else { return }
                try? await Task.sleep(for: .milliseconds(max(wait, 20)))
            }
        }
    }
}

enum StopControlSymbol {
    /// The symbol beside Stop's label once stopped: a clock while stopping, then Force stop's.
    static func of(_ control: KitStopControl) -> String {
        control.phase == "stopping" ? "hourglass" : "xmark.octagon"
    }
}

/// Asks before stopping the chat `topic` holds, cleared as it closes: Stop
/// (Pause for a declared agent), or once its agent ran on after a Stop past the
/// kit's wait, Force stop, which ends that process.
struct StopConfirmation: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var topic: Topic?

    func body(content: Content) -> some View {
        let force = topic.map { stopControl($0).phase == "force_stop" } ?? false
        content.confirmationDialog(
            force ? StopWording.forceTitle : "\(StopWording(topic).verb) \(topic.map { model.listing.displayName($0.id) } ?? "")?",
            isPresented: Binding(get: { topic != nil }, set: { if !$0 { topic = nil } }), titleVisibility: .visible
        ) {
            if let topic {
                if force {
                    Button(StopWording.forceButton, role: .destructive) { Task { await model.forceStop(topic: topic.id) } }
                } else {
                    Button(StopWording(topic).button, role: .destructive) { Task { await model.stop(topic: topic.id) } }
                }
            }
        } message: {
            Text(force ? StopWording.forceMessage : StopWording(topic).message)
        }
    }
}

enum RestartSymbol {
    static let name = "arrow.triangle.2.circlepath"
}

/// Restarts the chat `topic`'s agent; a refusal as busy sets `asking`, for
/// `RestartConfirmation` to ask before forcing it.
@MainActor func requestRestart(_ topic: String, asking: Binding<String?>, model: AppModel) {
    Task { if await model.restart(topic: topic) { asking.wrappedValue = topic } }
}

/// Asks before forcing a Restart the worker refused as busy (its agent works,
/// or a question or approval is open), cleared as it closes.
struct RestartConfirmation: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var topic: String?

    func body(content: Content) -> some View {
        content.confirmationDialog(
            "Restart \(topic.map { model.listing.displayName($0) } ?? "")?",
            isPresented: Binding(get: { topic != nil }, set: { if !$0 { topic = nil } }), titleVisibility: .visible
        ) {
            if let topic {
                Button("Restart", role: .destructive) { Task { await model.restart(topic: topic, force: true) } }
            }
        } message: {
            Text(forceRestartPrompt())
        }
    }
}

/// A chat whose agent runs an older build of its harness, in quiet text:
/// "Claude 2.1.330 · update available"; nothing while it runs the newest.
struct UpdateLine: View {
    @Environment(AppModel.self) private var model
    var topic: Topic
    var font: Font = Quiet.Fonts.meta

    var body: some View {
        if let text = model.updateLine(topic) {
            Text(text)
                .font(font)
                .foregroundStyle(Quiet.faint)
                .lineLimit(1)
                .accessibilityIdentifier("update-line-\(topic.id)")
                // The harness's name comes with the history.
                .task { if model.history.isEmpty { await model.refreshHistory() } }
        }
    }
}

/// Gives a chat a picture every app shows in place of its initials: an
/// emoji, or a photo's middle square.
struct ChatPictureSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let topic: String
    @State private var emoji = ""
    @State private var photo: PhotosPickerItem?
    @State private var saving = false

    /// Emoji to pick from by kind; the field takes any other.
    static let suggested: [(String, [String])] = [
        ("Smileys & People", [
            "😀", "😄", "😎", "🤓", "🧐", "🤔", "😴", "🤯", "🥳", "😇", "🤠", "🥷", "🧙", "🧑‍💻", "👩‍🔬", "👨‍🍳",
            "🧑‍🚀", "🕵️", "💂", "🦸", "🦹", "🧛", "🧜", "🧚", "👻", "💀", "👽", "🤖", "👾", "🎃", "😺", "🙈",
        ]),
        ("Animals & Nature", [
            "🦊", "🐶", "🐱", "🐭", "🐹", "🐰", "🐻", "🐼", "🐨", "🐯", "🦁", "🐮", "🐷", "🐸", "🐵", "🐔",
            "🐧", "🐦", "🦉", "🦅", "🦆", "🐝", "🐛", "🦋", "🐌", "🐞", "🐢", "🐍", "🦎", "🐙", "🦑", "🦀",
            "🐬", "🐳", "🦈", "🐊", "🦒", "🐘", "🦔", "🦥", "🌵", "🌲", "🌴", "🌱", "🍀", "🍁", "🌸", "🌻",
            "🌙", "⭐️", "☀️", "🌈", "⚡️", "🔥", "❄️", "🌊",
        ]),
        ("Food", [
            "🍎", "🍊", "🍋", "🍌", "🍉", "🍇", "🍓", "🍒", "🥑", "🌶️", "🥕", "🌽", "🍞", "🧀", "🍕", "🍔",
            "🌮", "🍣", "🍜", "🍩", "🍪", "🎂", "🍫", "🍿", "☕️", "🍵", "🍺", "🍷",
        ]),
        ("Activities & Travel", [
            "⚽️", "🏀", "🏈", "🎾", "🏓", "🎳", "♟️", "🎯", "🎮", "🎲", "🧩", "🎨", "🎸", "🎹", "🎧", "🎬",
            "🏋️", "🚴", "🏄", "🧗", "🚗", "🚕", "🚌", "🏎️", "🚲", "✈️", "🚀", "🛸", "🚢", "🚂", "🏠", "🏢",
            "🏰", "🗽", "🗻", "🏝️", "⛺️", "🌍",
        ]),
        ("Objects & Tools", [
            "💡", "🔦", "🕯️", "💻", "🖥️", "⌨️", "🖱️", "📱", "📷", "🎥", "📺", "📻", "⏰", "⌛️", "🔋", "🔌",
            "🛠️", "🔧", "🔨", "⚙️", "🧰", "🧲", "🔬", "🔭", "🧪", "🧬", "💊", "🩺", "📚", "📖", "📝", "✏️",
            "📌", "📎", "📦", "📫", "🗂️", "📊", "📈", "🗓️", "💰", "💳", "🛒", "🎁", "🔑", "🔒", "🧹", "🧭",
        ]),
        ("Symbols", [
            "❤️", "🧡", "💛", "💚", "💙", "💜", "🖤", "🤍", "✨", "💫", "💥", "💬", "💭", "✅", "❌", "⚠️",
            "🚫", "♻️", "🔔", "🎵", "➕", "❓", "❗️", "💯", "🔴", "🟠", "🟡", "🟢", "🔵", "🟣", "⚫️", "🏁",
        ]),
    ]

    var body: some View {
        let info = model.listing.topics[topic]
        NavigationStack {
            Form {
                Section {
                    AgentAvatar(
                        name: model.listing.displayName(topic), state: nil,
                        symbol: info?.master == true ? "crown.fill" : nil, picture: info?.picture, size: 96
                    )
                    .frame(maxWidth: .infinity)
                    .listRowBackground(Color.clear)
                }
                Section {
                    PhotosPicker(selection: $photo, matching: .images) {
                        Label("Choose Photo", systemImage: "photo")
                    }
                    // A picture Vendetta drew shows until the owner sets one; only theirs goes.
                    if info?.picture?.handSet == true {
                        Button(role: .destructive) { save() } label: { Label("Remove Picture", systemImage: "trash") }
                    }
                }
                Section("Emoji") {
                    HStack {
                        TextField("Type any emoji", text: $emoji)
                            .submitLabel(.done)
                            .onSubmit { save(emoji: emoji) }
                            .accessibilityIdentifier("picture-emoji")
                        Button("Use") { save(emoji: emoji) }.disabled(emoji.isEmpty)
                    }
                }
                ForEach(Self.suggested, id: \.0) { kind, choices in
                    Section(kind) {
                        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 4), count: 8), spacing: 10) {
                            ForEach(choices, id: \.self) { choice in
                                Button { save(emoji: choice) } label: { Text(choice).font(.title2) }
                                    .buttonStyle(.plain)
                            }
                        }
                        .padding(.vertical, 4)
                    }
                }
            }
            .disabled(saving)
            .overlay { if saving { ProgressView() } }
            .navigationTitle("Chat Picture")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .onChange(of: emoji) { _, typed in
                // One emoji: the last one typed.
                let last = typed.last(where: \.isEmojiPicture).map(String.init) ?? ""
                if last != typed { emoji = last }
            }
            .onChange(of: photo) { _, item in
                guard let item else { return }
                photo = nil
                saving = true
                Task {
                    defer { saving = false }
                    do {
                        guard let data = try await item.loadTransferable(type: Data.self) else { throw MediaError.unreadable }
                        let square = try await Task.detached { try PhotoPreparation.picture(from: data) }.value
                        if await model.setPicture(topic: topic, image: square) { dismiss() }
                    } catch {
                        model.toast = .init(text: error.localizedDescription, isError: true)
                    }
                }
            }
        }
    }

    /// Sets the emoji, or with none removes the picture, closing once saved.
    private func save(emoji: String? = nil) {
        if let emoji, emoji.isEmpty { return }
        saving = true
        Task {
            defer { saving = false }
            if await model.setPicture(topic: topic, emoji: emoji) { dismiss() }
        }
    }
}

extension Character {
    /// Drawn as an emoji, not a letter or digit that also has an emoji form.
    var isEmojiPicture: Bool {
        guard let first = unicodeScalars.first else { return false }
        return first.properties.isEmojiPresentation || (first.properties.isEmoji && unicodeScalars.count > 1)
    }
}

/// Asks for an agent's new name, starting from its title. Every app shows the
/// name; saved empty, the agent's own title returns.
struct RenameAlert: ViewModifier {
    @Environment(AppModel.self) private var model
    var topic: String
    var title: String
    @Binding var isPresented: Bool
    @State private var name = ""

    func body(content: Content) -> some View {
        content
            .alert("Rename Agent", isPresented: $isPresented) {
                TextField("Name", text: $name)
                    .accessibilityIdentifier("rename-field")
                Button("Save") { Task { await model.rename(topic: topic, to: name) } }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Every app shows this name. Leave it empty for the agent's own title.")
            }
            .onChange(of: isPresented) { _, shown in
                if shown { name = title }
            }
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
    /// The project's board colour, for the bar before its name.
    var color: UInt32? = nil

    var body: some View {
        AdaptiveStack(spacing: 6) {
            if chevron {
                Image(systemName: "chevron.down")
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(Quiet.faint)
                    .rotationEffect(.degrees(collapsed ? -90 : 0))
            }
            if pinned { PinnedMark() }
            ProjectBar(color: color)
            title
            if let need { FileNeedTag(need: need) }
            if let status = section.status { ProjectStatusTag(status: status) }
            GroupMark(project: section.title)
            if let summary, let fit {
                switch fit.counts {
                case .full: ProjectCounts(summary: summary)
                case .live: ProjectCounts(summary: summary, exited: false)
                case .waiting: ProjectCounts(summary: summary.waiting, exited: false)
                }
            } else if let summary {
                // Narrow, the states that need the owner stay; the others go first.
                ViewThatFits(in: .horizontal) {
                    ProjectCounts(summary: summary)
                    ProjectCounts(summary: summary, exited: false)
                    ProjectCounts(summary: summary.waiting, exited: false)
                }
            } else if section.status == nil || !section.topics.isEmpty {
                // A sandbox project with no agents yet shows its sandbox instead of a count of none.
                Text("\(section.topics.count)")
                    .font(Quiet.Fonts.count)
                    .monospacedDigit()
                    .foregroundStyle(Quiet.muted)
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

/// A project's label in Simple mode: its name, whole (wrapping before it is
/// cut), then a sandbox's state only when it is not running, and a small
/// mark when it is shared.
struct SimpleProjectHeader: View {
    @Environment(AppModel.self) private var model
    var section: TreeSection
    var color: UInt32? = nil

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            ProjectBar(color: color)
            Text(section.title)
                .font(Quiet.Fonts.section)
                .foregroundStyle(Quiet.muted)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
                .layoutPriority(1)
                .textCase(nil)
            // A sandbox project always wears its mark; its state only when not running.
            if let mark = SimpleHome.sandboxMark(status: section.status, sandbox: group?.sandbox) {
                HStack(spacing: 3) {
                    Image(systemName: "shippingbox")
                    if let word = mark.word { Text(word) }
                }
                .font(Quiet.Fonts.chip)
                .foregroundStyle(section.status == .failed ? Quiet.alarm : Quiet.muted)
                .lineLimit(1)
                .fixedSize()
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(mark.word.map { "Sandbox \($0)" } ?? "Sandbox running")
                .accessibilityIdentifier("project-sandbox-\(section.title)")
            }
            if shared {
                Image(systemName: "person.2")
                    .font(.caption2)
                    .foregroundStyle(Quiet.faint)
                    .accessibilityLabel("Shared")
            }
            Spacer(minLength: 0)
        }
        .accessibilityIdentifier("project-\(section.title)")
    }

    /// This person's own group of that name, or the sharer's.
    private var group: ProjectGroup? {
        model.listing.groups.values.first { $0.name == section.title }
    }

    private var shared: Bool {
        guard let group else { return false }
        return group.sharedBy != nil || !(model.shares?.given(project: section.title) ?? []).isEmpty
    }
}

/// How much of a project's label fits its room. The name says the most, so
/// where room is short the task and schedule counts go first, then the exited
/// count, then all but the counts that need the owner; only then is the name
/// cut, and never below about 14 characters. Measured rather than left to
/// layout priorities, which simulators and phones weigh differently.
struct ProjectLabelFit: Equatable {
    enum Counts { case full, live, waiting }
    /// The task and schedule counts show.
    var extras = true
    var counts = Counts.full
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
        // Each count's glyph: a dot, or the team's wider three figures.
        func glyph(_ state: AgentState) -> CGFloat { (state == .teamWorking ? 16.5 : 8) * scale }
        func itemsWidth(_ items: [(Int, AgentState)]) -> CGFloat {
            let shown = items.filter { $0.0 > 0 }
            guard !shown.isEmpty else { return 0 }
            return gap + shown.map { width("\($0.0)", figure) + 3 + glyph($0.1) }.reduce(0, +) + CGFloat(shown.count - 1) * 8
        }
        func countsWidth(_ level: Counts) -> CGFloat {
            guard let summary else { return gap + width("99", figure) }
            switch level {
            case .full: return itemsWidth(summary.counts.map { ($0.count, $0.state) } + [(summary.exited, .exited)])
            case .live: return itemsWidth(summary.counts.map { ($0.count, $0.state) })
            case .waiting: return itemsWidth(summary.waiting.counts.map { ($0.count, $0.state) })
            }
        }
        func extra(_ count: Int) -> CGFloat { count > 0 ? 2 + max(30, 12 * scale + 3 + width("\(count)", figure)) : 0 }
        let extrasWidth = extra(tasks) + extra(schedules)
        let whole = width(title, section)
        let levels: [(Bool, Counts)] = [(true, .full), (false, .full), (false, .live), (false, .waiting)]
        if let level = levels.first(where: { fixed + ($0.0 ? extrasWidth : 0) + countsWidth($0.1) + whole <= room }) {
            (extras, counts) = level
            return
        }
        (extras, counts) = (false, .waiting)
        let least = title.count > 14 ? width(String(title.prefix(14)) + "…", section) : whole
        titleWidth = min(whole, max(least, room - fixed - countsWidth(.waiting)))
    }
}

/// A count a project's label links to, such as its tasks: a muted symbol and a mono figure.
struct HeaderCount: View {
    var count: Int
    var symbol: String

    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: symbol).imageScale(.small)
            Text("\(count)").font(Quiet.Fonts.count).monospacedDigit()
        }
        .font(.caption)
        .foregroundStyle(Quiet.muted)
        .frame(minWidth: 30, minHeight: 32, alignment: .trailing)
        .contentShape(Rectangle())
    }
}

/// A chat's row: one line, as the web's. Its avatar, whose corner shows the state; its title,
/// cut with "…"; and at the end its unread count, a bell when muted, and its harness and host
/// as icons. Its menu and its chat hold the rest. While a row is dragged, every row is its
/// avatar and title alone, smaller, so more of the list fits.
struct TopicRow: View, Equatable {
    static func == (lhs: TopicRow, rhs: TopicRow) -> Bool {
        lhs.topic == rhs.topic && lhs.title == rhs.title && lhs.icon == rhs.icon && lhs.depth == rhs.depth
    }
    @Environment(AppModel.self) private var model
    var topic: Topic
    var title: String
    var icon: String?
    /// How deep beneath a top-level chat: a member is indented under its
    /// manager, with a smaller mark, and a sub-manager's members further.
    var depth = 0
    private var nested: Bool { depth > 0 }
    /// The rows pad themselves (`TopicRow.pad`); the list adds the gutter.
    static let insets = EdgeInsets(top: 0, leading: Quiet.Metrics.gutter, bottom: 0, trailing: Quiet.Metrics.gutter)

    static func insets(depth: Int) -> EdgeInsets {
        var insets = insets
        // A member's avatar starts just past its manager's rail; each level deeper by as much.
        if depth > 0 { insets.leading += 26 + 24 * CGFloat(min(depth, 4) - 1) }
        return insets
    }

    /// The avatar's size, room for its corner badges: smaller beneath a manager, and smaller
    /// still, with no badges, while a row is dragged.
    static func mark(nested: Bool, shrunk: Bool) -> CGFloat {
        shrunk ? (nested ? 18 : 22) : (nested ? 32 : 36)
    }

    /// The room above and below its line.
    static func pad(shrunk: Bool) -> CGFloat { shrunk ? 3 : 8 }

    /// Its worker while out of reach: its last state is no longer known.
    private var away: WireTopicWorker? { model.unreachableWorker(topic) }

    /// The state the row draws: Simple's, where idle and exited look alike; none while its worker is out of reach.
    private var state: AgentState {
        if away != nil { return .unknown }
        return model.simple ? SimpleState.shown(topic.state) : topic.state
    }

    var body: some View {
        // Its chat's feed: the row redraws when its chat changes, not when any does.
        let unread = model.feed(topic.id).homeUnread
        let shrunk = model.rowDrag?.shown == true
        HStack(alignment: .center, spacing: shrunk ? 8 : 12) {
            AgentMark(
                topic: topic, state: shrunk ? nil : state, symbol: icon.map { $0.replacingOccurrences(of: ".fill", with: "") },
                size: Self.mark(nested: nested, shrunk: shrunk),
                dimmed: (topic.sandbox?.dimmed == true && !model.simple) || !topic.access.reachable || away != nil,
                bare: false,
                badges: shrunk ? nil : AvatarBadges(provider: provider, muted: topic.muted))
            if unread > 0 && !shrunk { UnreadDot(muted: topic.muted) }
            Text(title)
                .font(shrunk ? Quiet.Fonts.rowSecondary : unread > 0 ? Quiet.Fonts.rowTitleUnread : Quiet.Fonts.rowTitle)
                .foregroundStyle(unread > 0 ? Quiet.ink : Quiet.muted)
                .lineLimit(1)
                .truncationMode(.tail)
            if !shrunk {
                busy
                Spacer(minLength: 4)
                UnreadCount(count: unread, muted: topic.muted)
                HostIcon(topic: topic)
            } else {
                Spacer(minLength: 0)
            }
        }
        .padding(.vertical, Self.pad(shrunk: shrunk))
        .frame(minHeight: shrunk ? 0 : 44)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityValue("\(state.label)\(topic.muted ? ", muted" : "")\(unread > 0 ? ", \(unread) unread" : "")")
    }

    /// Its harness, for its avatar's chip; none in Simple.
    private var provider: String {
        model.simple ? "" : (topic.provider ?? model.historyProvider(for: topic.id) ?? "")
    }


    /// After the title: a small spinner while its agent starts or the owner's change is on its way,
    /// a red warning once its start failed.
    @ViewBuilder
    private var busy: some View {
        if topic.starting {
            RowStartMark(topic: topic)
        } else if let failed = topic.declared?.failed {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(Quiet.alarm)
                .accessibilityLabel("Failed to start: \(failed)")
        } else if let busy = model.restarting.contains(topic.id) ? "Restarting"
            : model.renaming.contains(topic.id) ? "Renaming"
            : model.muting.contains(topic.id) ? "Muting"
            : model.keeping.contains(topic.id) ? (topic.kept ? "No longer keeping" : "Keeping") : nil
        {
            Spinner(color: Quiet.muted, lineWidth: 1.5).frame(width: 11, height: 11)
                .accessibilityLabel(busy)
        }
    }
}

/// Where a chat's agent runs, as an icon at the end of its row and its chat's title: its host;
/// out of reach, its worker, dimmed; a sandbox that is down, dimmed. The name is VoiceOver's.
struct HostIcon: View {
    @Environment(AppModel.self) private var model
    var topic: Topic

    var body: some View {
        let away = model.unreachableWorker(topic)
        return Group {
            if let away {
                Group {
                    if let icon = model.listedWorkerIcon(away.id) { WorkerGlyph(icon: icon, size: 13) } else { Image(systemName: "server.rack") }
                }
                .opacity(0.45)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("On \(away.name), unreachable")
                .accessibilityIdentifier("worker-mark-\(away.name)-unreachable")
            } else if let sandbox = topic.sandbox, sandbox.dimmed, !model.simple {
                Image(systemName: "shippingbox")
                    .opacity(0.45)
                    .accessibilityLabel(sandbox.accessibilityLabel)
                    .accessibilityIdentifier("sandbox-mark")
            } else if let place = model.place(of: topic) {
                Group {
                    if !place.sandbox, let icon = place.icon { WorkerGlyph(icon: icon, size: 13) } else { Image(systemName: place.symbol) }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("On \(place.full)")
                .accessibilityIdentifier("place-\(place.short)")
            }
        }
        .font(.system(size: 13))
        .foregroundStyle(Quiet.faint)
        .fixedSize()
    }
}

extension FoldedTeams {
    /// Where this device keeps them, shared by the chat list and project screens.
    static let storageKey = "foldedTeams"
}

/// A manager's team in a list, folded or not: what the row's control shows
/// and what it does.
struct TeamFold {
    var count: Int
    var folded: Bool
    /// What folding keeps out of the list, nil while unfolded.
    var hidden: HiddenTeam?
    /// Each member's state, in the team's order, at any depth.
    var states: [AgentState]
    var toggle: () -> Void

    /// Nil for a chat with no members shown beneath it.
    init?(row: TreeRow, folded: Bool, toggle: @escaping () -> Void) {
        guard !row.members.isEmpty else { return nil }
        count = row.members.count
        self.folded = folded
        hidden = row.hidden(folded: folded, searching: false)
        states = row.members.map(\.state)
        self.toggle = toggle
    }

    var actionName: String { folded ? "Expand team" : "Collapse team" }

    /// How many members it has, and when folded, which of them need the owner.
    var summary: String {
        let members = count == 1 ? "1 member" : "\(count) members"
        guard let hidden else { return members }
        return hidden.waiting > 0 ? "\(members) hidden, \(hidden.waiting) need\(hidden.waiting == 1 ? "s" : "") you" : "\(members) hidden"
    }
}

/// A manager's team control: a thin strip directly under its row, across its title. A tap
/// folds or unfolds the team. Folded, its members' states as counts at its end, as a
/// project's header counts its agents.
struct TeamStrip: View {
    var team: TeamFold

    var body: some View {
        Button(action: team.toggle) {
            HStack(spacing: 8) {
                Capsule().fill(Quiet.rule2).frame(height: 3)
                if team.folded { GlyphCounts(counts: StateCount.of(team.states)) }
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
        // Simple mode has no teams to show.
        let topics = model.listing.topics
        if !model.simple, let topic, let tag = TeamTag.of(topic, in: topics, under: under) {
            let others = TeamTag.others(of: topic, in: topics, under: under)
            if separated { Text("·").foregroundStyle(Quiet.faint) }
            // In its first named manager's colour.
            TeamTagLabel(tag: tag, size: size, color: model.managerColor(id: others.first?.id))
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

    var body: some View {
        if !model.simple, let tag = TeamTag.of(topic, in: model.listing.topics) {
            let others = TeamTag.others(of: topic, in: model.listing.topics)
            if separated { Text("·") }
            TeamTagLabel(tag: tag, color: model.managerColor(id: others.first?.id))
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
        let managers = model.simple || topic == nil ? [] : TeamTag.others(of: topic!, in: model.listing.topics, under: under)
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
    var tag: TeamTag
    var size: CGFloat? = nil
    /// The manager's colour, the glyph's.
    var color: UInt32? = nil

    var body: some View {
        // Two names at most, shorter when there are two, then how many more.
        let limit = switch tag { case .member(let names, _): names.count > 1 ? 14 : 18 }
        HStack(spacing: 3) {
            Image(systemName: "person.2.fill").imageScale(.small).foregroundStyle(color.map(Quiet.project) ?? Quiet.faint)
            Text(tag.names(limit: limit)).foregroundStyle(Quiet.muted)
        }
        .font(size.map { .system(size: $0, weight: .medium) } ?? Quiet.Fonts.meta.weight(.medium))
        .lineLimit(1)
        // At most 24 characters: the agent's own name gives way first.
        .fixedSize()
        .layoutPriority(1)
        .accessibilityLabel(tag.spoken)
        .accessibilityIdentifier("tag-member")
    }
}

/// What a project's vendetta.toml needs from the owner, beside its name:
/// tinted words, in the alarm tone when the file doesn't check.
struct FileNeedTag: View {
    var need: FileNeed

    var body: some View {
        // The colour goes on the words alone: the ask tone, or alarm when the file doesn't check.
        Text(need.tag)
            .font(Quiet.Fonts.chip)
            .foregroundStyle(need == .invalid ? Quiet.alarm : Quiet.ask)
            .lineLimit(1)
            .fixedSize()
            .layoutPriority(2)
            .accessibilityLabel(need.spoken)
            .accessibilityIdentifier("file-need")
    }
}

/// How a sandbox project with no agents yet is, beside its name: its
/// sandbox being made, failed, or as it runs.
struct ProjectStatusTag: View {
    var status: ProjectStatus

    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: "shippingbox")
            Text(status.label)
        }
        .font(Quiet.Fonts.chip)
        .foregroundStyle(status == .failed ? Quiet.alarm : Quiet.muted)
        .lineLimit(1)
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Sandbox \(status.label)")
        .accessibilityIdentifier("project-status")
    }
}

/// The mark of a kept conversation, which auto-delete never removes: a
/// bookmark, as the pin already means pinned to the top of the list.
/// A pinned chat's pin before its name, as a pinned project's header draws it.
struct PinnedMark: View {
    var body: some View {
        Image(systemName: "pin.fill").font(.caption2).foregroundStyle(Quiet.faint)
            .accessibilityLabel("Pinned")
    }
}

struct KeptMark: View {
    var kept: Bool
    /// An ephemeral chat shows a timer instead: it goes once idle.
    var ephemeral = false
    var size: CGFloat? = nil

    var body: some View {
        if ephemeral && !kept {
            Image(systemName: "flame")
                .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
                .foregroundStyle(.secondary)
                .accessibilityLabel("Ephemeral")
                .accessibilityIdentifier("ephemeral-mark")
        } else if kept {
            Image(systemName: "bookmark.fill")
                .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
                .foregroundStyle(.secondary)
                .accessibilityLabel("Kept")
                .accessibilityIdentifier("kept-mark")
        }
    }
}

/// The sandbox an agent runs in: a shipping box and its name, dimmed with its
/// state when the sandbox is not running. Nothing for the host's own agents.
struct SandboxMark: View {
    @Environment(AppModel.self) private var model
    var sandbox: WireAgentSandbox?
    var size: CGFloat? = nil
    /// Where a header shows the name and the state apart, each says one.
    var name = true
    var state = true

    var body: some View {
        if let sandbox {
            // A chat in Simple never says whether its agent sleeps: its sandbox shows as one, never stopped.
            let dimmed = sandbox.dimmed && !model.simple
            HStack(spacing: 2) {
                Image(systemName: dimmed ? "shippingbox" : "shippingbox.fill")
                if name { Text(sandbox.name).lineLimit(1) }
                // The name gives way first: the state always shows.
                if state, !model.simple, let label = sandbox.stateLabel { Text(name ? "· \(label)" : label).lineLimit(1).fixedSize() }
            }
            .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
            .foregroundStyle(.secondary)
            .opacity(dimmed ? 0.6 : 1)
            // The title keeps its room first.
            .layoutPriority(-1)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(model.simple ? "Sandbox \(sandbox.name)" : sandbox.accessibilityLabel)
            .accessibilityIdentifier("sandbox-mark")
        }
    }
}

/// A worker's icon, as the kit names it (`workerIcon`): a built-in one as its symbol, or
/// the owner's emoji.
struct WorkerGlyph: View {
    var icon: String
    var size: CGFloat = 12

    /// The SF Symbol of a built-in icon; nil for an emoji.
    static func symbol(_ icon: String) -> String? {
        switch icon {
        case "linux": "terminal"
        case "apple": "apple.logo"
        case "desktop": "desktopcomputer"
        case "laptop": "laptopcomputer"
        case "server": "server.rack"
        case "raspberry-pi": "cpu"
        case "cloud": "cloud"
        default: nil
        }
    }

    /// A built-in icon's name in words.
    static func title(_ icon: String) -> String {
        switch icon {
        case "linux": "Linux"
        case "apple": "Apple"
        case "desktop": "Desktop"
        case "laptop": "Laptop"
        case "server": "Server"
        case "raspberry-pi": "Raspberry Pi"
        case "cloud": "Cloud"
        default: icon
        }
    }

    var body: some View {
        if let symbol = Self.symbol(icon) {
            Image(systemName: symbol).font(.system(size: size, weight: .regular))
        } else {
            Text(icon).font(.system(size: size))
        }
    }
}

/// When auto-delete removes a stopped conversation, such as "Deletes in 2d",
/// counting down each minute; nothing for one it leaves alone.
struct DeletesIn: View {
    @Environment(AppModel.self) private var model
    var deletesMs: Int64?
    var font: Font = .caption

    var body: some View {
        // Simple mode leaves auto-delete's countdown to Advanced.
        if let deletesMs, !model.simple {
            TimelineView(.everyMinute) { context in
                if let text = VendettaKit.deletesIn(deletesMs, now: context.date) {
                    Text(text)
                        .font(font.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .fixedSize()
                        .accessibilityLabel("\(text). Keep it to stop that.")
                        .accessibilityIdentifier("deletes-in")
                }
            }
        }
    }
}

/// How long an agent's status has gone unreported, such as "Status stale for
/// 3h", counting up each minute; nothing while it is reported.
struct StaleFor: View {
    var staleMs: Int64?
    var font: Font = .caption

    var body: some View {
        if let staleMs {
            TimelineView(.everyMinute) { context in
                if let text = VendettaKit.staleFor(staleMs, now: context.date) {
                    Text(text)
                        .font(font.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .fixedSize()
                        .accessibilityIdentifier("stale-for")
                }
            }
        }
    }
}

/// The mark of a muted agent, whose chat notifies no one but for its alerts.
struct MutedMark: View {
    var topic: Topic
    var size: CGFloat? = nil

    var body: some View {
        if topic.muted {
            Image(systemName: "bell.slash.fill")
                .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
                .foregroundStyle(.secondary)
                .accessibilityLabel("Muted")
                .accessibilityIdentifier("muted-\(topic.id)")
        }
    }
}

/// The mark of an agent whose session reloads for new tools the admin shared
/// once it is idle: a small glyph beside the muted and kept ones, never its
/// state; in Simple, with the plain words beside it.
struct ReloadMark: View {
    @Environment(AppModel.self) private var model
    var topic: Topic
    var size: CGFloat? = nil

    var body: some View {
        if topic.reloadPending {
            HStack(spacing: 2) {
                Image(systemName: "wrench.and.screwdriver.fill")
                if model.simple { Text("Updating tools").lineLimit(1) }
            }
            .font(size.map { .system(size: $0, weight: .semibold) } ?? .caption)
            .foregroundStyle(.secondary)
            // The title keeps its room before the words.
            .layoutPriority(model.simple ? -1 : 0)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(model.simple ? "Updating tools" : "Updating tools when idle")
            .accessibilityIdentifier("reload-\(topic.id)")
        }
    }
}

extension AgentState {
    /// The web client's and the terminal chooser's colour for the state (`Quiet.tone`).
    @MainActor var color: Color { tone }
}

/// What the home screen's message search runs for.
struct MessageSearch: Equatable {
    var query: String
    var scope: SearchScope
}

extension SearchScope {
    /// The search field's placeholder.
    var prompt: String {
        switch self {
        case .titles: "Chats and projects"
        case .messages: "Messages"
        case .all: "Chats and messages"
        }
    }
}

struct SearchHitRow: View {
    @Environment(AppModel.self) private var model
    var hit: SearchHit
    var query: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(model.listing.displayName(hit.topic)).font(.caption.weight(.semibold)).lineLimit(1)
                Spacer()
                Text(hit.message.date, style: .date).font(.caption2).foregroundStyle(.secondary)
            }
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                TeamTagMark(topic: hit.topic.flatMap { model.listing.topics[$0] }, size: 10, followed: true, opens: false)
                Text(highlighted).font(.subheadline).lineLimit(3)
            }
        }
    }

    var highlighted: AttributedString {
        let text = hit.snippet(query)
        var value = AttributedString(text)
        if let range = text.range(of: query, options: [.caseInsensitive, .diacriticInsensitive]),
            let start = AttributedString.Index(range.lowerBound, within: value),
            let end = AttributedString.Index(range.upperBound, within: value)
        {
            value[start..<end].backgroundColor = .yellow.opacity(0.4)
            value[start..<end].font = .subheadline.bold()
        }
        return value
    }
}

/// Read-only looks at an agent; the replies open in a sheet.
struct QuickActions: View {
    @Environment(AppModel.self) private var model
    var topic: String?
    var state: AgentState

    var body: some View {
        if let topic {
            Button { model.inspect(topic: topic) } label: {
                Label("View Terminal", systemImage: "apple.terminal")
            }
        }
    }
}


/// A project's agents counted by state, each count before its state's icon,
/// only the states it has, then its exited conversations.
struct ProjectCounts: View {
    var summary: ProjectSummary
    /// Whether the exited conversations' count shows.
    var exited = true

    var body: some View {
        // Mono numbers by their glyphs, both in the state's tone; exited ones grey.
        HStack(spacing: 8) {
            ForEach(summary.counts, id: \.state) { count in
                HStack(spacing: 3) {
                    // Whole beside a wide glyph, the team's three figures.
                    Text("\(count.count)").contentTransition(.numericText()).fixedSize()
                    StateGlyph(state: count.state, size: 9)
                }
                .foregroundStyle(count.state.tone)
            }
            if exited && summary.exited > 0 {
                HStack(spacing: 3) {
                    Text("\(summary.exited)")
                    StateGlyph(state: .exited, size: 9, tinted: false)
                }
                .foregroundStyle(Quiet.faint)
            }
        }
        .font(Quiet.Fonts.count)
        .monospacedDigit()
        .lineLimit(1)
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(summary.spoken)
        .accessibilityIdentifier("project-counts-\(summary.name)")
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

/// Where an agent runs, quietly: its worker's icon, with a box and its sandbox's name in one, as
/// a row shows it before its folder and a header below its name. A worker the workers list
/// lacks is named instead (`arch`, `arch/home`) after a rack or a box. The worker's name is
/// VoiceOver's.
struct PlaceMark: View {
    var place: AgentPlace
    /// Before a folder on the same line: a separator follows.
    var separated = false
    /// A named worker's rack; a sandbox's box always shows.
    var symbol = true
    var ink = Quiet.faint

    var body: some View {
        HStack(spacing: 2) {
            if let icon = place.icon {
                WorkerGlyph(icon: icon, size: separated ? 11 : 12)
                if let sandbox = place.sandboxName {
                    Image(systemName: "shippingbox").padding(.leading, 2)
                    Text(sandbox).lineLimit(1)
                }
            } else {
                if symbol || place.sandbox { Image(systemName: place.symbol) }
                Text(place.short).lineLimit(1)
            }
            if separated { Text("·").padding(.leading, 2) }
        }
        .font(separated ? Quiet.Fonts.meta : .caption)
        .foregroundStyle(ink)
        // Before a folder it stays whole; beside a name, the name keeps its room first.
        .fixedSize(horizontal: separated, vertical: false)
        .layoutPriority(separated ? 0 : -1)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("On \(place.full)")
        .accessibilityIdentifier("place-\(place.short)")
    }
}

