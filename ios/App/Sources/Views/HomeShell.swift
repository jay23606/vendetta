import VendettaKit
import SwiftUI

/// How the home list is grouped, kept per device.
enum HomeGrouping: String, CaseIterable, Identifiable {
    case state, projects
    static let storageKey = "homeGrouping"
    /// Where a device with no choice starts; a DEBUG build's `MUX_GROUPING` starts it elsewhere.
    static var initial: HomeGrouping {
        #if DEBUG
            if let name = ProcessInfo.processInfo.environment["MUX_GROUPING"], let grouping = HomeGrouping(rawValue: name) {
                return grouping
            }
        #endif
        return .state
    }
    var id: Self { self }

    var title: String { self == .state ? "Inbox" : "Projects" }
    var label: String { self == .state ? "State" : "Projects" }
    var menu: String { self == .state ? "By State" : "By Project" }
}

/// A section of the By State list, as the kit's `ListSections` decides it: Needs you, Review, Working, Snoozed and
/// Settled, the last two folded.
struct StateGroup: Identifiable, Equatable {
    var id: String
    var title: String
    /// The chats, by id, in the order shown.
    var topics: [String]
    /// What each chat's second line starts with, faint: its project's name, then its manager's.
    var projects: [String: String]
    /// Folded away until the owner opens it.
    var folds: Bool
}

/// The By Project list as the kit orders it: each project's Needs you blocks first, the blocks of snoozed and
/// settled chats left out and shown after the projects as the kit's folded sections.
struct ProjectLayout: Equatable {
    var tree = Tree()
    var away: [StateGroup] = []
}

enum HomeGroups {
    /// What the kit reads of every chat the home list shows.
    @MainActor private static func chats(_ listing: Listing, model: AppModel) -> [StateChat] {
        var chats: [StateChat] = []
        for topic in listing.topics.values where !topic.master {
            let feed = model.feed(topic.id)
            chats.append(
                StateChat(
                    topic: topic.id, state: WireTopicState(rawValue: model.shownState(topic).rawValue),
                    unread: feed.homeUnread > 0, sinceMs: feed.lines.sinceMs ?? topic.createdMs,
                    snoozedUntilMs: topic.snoozedUntilMs, settled: topic.settled != nil, group: topic.group, muted: topic.muted))
        }
        return chats
    }

    private static func ms(_ now: Date) -> Int64 { Int64(now.timeIntervalSince1970 * 1000) }

    /// A kit section as the list draws it.
    private static func group(_ section: ListSectionOut, rows: [SectionRow], listing: Listing) -> StateGroup {
        var projects: [String: String] = [:]
        // Faint at the start of line 2: its project, then its manager's name when it has one.
        for row in rows {
            let manager = row.managedBy.flatMap { listing.topics[$0]?.title }
            let words = [row.projectName, manager].compactMap { $0 }
            if !words.isEmpty { projects[row.topic] = words.joined(separator: " · ") }
        }
        return StateGroup(id: section.kind.rawValue, title: section.title, topics: rows.map(\.topic), projects: projects, folds: section.folded)
    }

    /// The sections for what the home list shows. Worked out by the model, never while drawing.
    @MainActor static func byState(_ listing: Listing, model: AppModel, now: Date = Date()) -> [StateGroup] {
        let out = ListSections.sections(.state, list: listing.list, chats: chats(listing, model: model), nowMs: ms(now))
        return out.sections.filter { !$0.rows.isEmpty }.map { group($0, rows: $0.rows, listing: listing) }
    }

    /// Snoozed or settled, as against an ended chat that is merely over.
    private static func parked(_ topic: Topic?, _ now: Int64) -> Bool {
        guard let topic else { return false }
        return topic.settled != nil || (topic.snoozedUntilMs ?? 0) > now
    }

    /// The project tree with each project's Needs you blocks first and parked chats' blocks out of it. Teams, pins,
    /// folds and ended chats stay as the tree has them: an ended chat nobody settled keeps its place.
    @MainActor static func byProject(_ listing: Listing, model: AppModel, now: Date = Date()) -> ProjectLayout {
        let tree = listing.tree(exited: true, starting: model.resumingTopics, once: true).withStatuses(groups: listing.groups)
        let at = ms(now)
        let out = ListSections.sections(.project, list: listing.list, chats: chats(listing, model: model), nowMs: at)
        var layout = ProjectLayout(tree: tree)
        for section in out.sections where section.kind == .snoozed || section.kind == .settled {
            let rows = section.rows.filter { parked(listing.topics[$0.topic], at) }
            if !rows.isEmpty { layout.away.append(group(section, rows: rows, listing: listing)) }
        }
        let kit = Dictionary(
            out.sections.filter { $0.kind == .project }.map { section in (section.id, Set(section.rows.map { $0.topic })) }, uniquingKeysWith: { first, _ in first })
        let asking: Set<AgentState> = [.question, .approval, .limited]
        for index in layout.tree.sections.indices {
            guard let listed = kit[layout.tree.sections[index].id] else { continue }
            let kept = layout.tree.sections[index].rows.filter { block in
                listed.contains(block.topic.id) || ([block.topic] + block.members).contains { !parked($0, at) }
            }
            let asks = kept.filter { block in
                ([block.topic] + block.members).contains { asking.contains(model.shownState($0)) && !parked($0, at) }
            }
            let asked = Set(asks.map(\.id))
            layout.tree.sections[index].rows = asks + kept.filter { !asked.contains($0.id) }
        }
        return layout
    }
}

extension AppModel {
    /// Works the By State sections out again from what the home list shows, keeping them when nothing changed,
    /// and again when the next snooze ends.
    func regroup() {
        guard !homeCovered else { return }
        let next = HomeGroups.byState(homeListing, model: self)
        if next != stateGroups { setStateGroups(next) }
        wakeSnoozed()
    }

    /// Asks which time to snooze a chat until.
    func askSnooze(_ topic: String) {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let offset = Int32(TimeZone.current.secondsFromGMT() / 60)
        snoozing = SnoozePick(topic: topic, choices: ListSections.snoozeChoices(nowMs: now, offsetMin: offset))
    }
}

/// A chat whose snooze time the owner is choosing, with the kit's choices.
struct SnoozePick: Identifiable, Equatable {
    var topic: String
    var choices: [SnoozeOption]
    var id: String { topic }
}

extension SnoozeOption: Identifiable {}

/// A By State section's label: its name and count; a folding one opens and closes.
struct StateHeader: View {
    @Environment(\.rowSize) private var size
    var group: StateGroup
    var open: Bool
    var toggle: () -> Void

    var body: some View {
        let label = HStack(spacing: 6) {
            if group.folds {
                Image(systemName: "chevron.right")
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(Quiet.faint)
                    .rotationEffect(.degrees(open ? 90 : 0))
            }
            Text(group.title).font(Quiet.Fonts.section).foregroundStyle(Quiet.faint)
            Text("\(group.topics.count)").font(Quiet.Fonts.count).monospacedDigit().foregroundStyle(Quiet.faint)
            Spacer(minLength: 0)
        }
        .textCase(nil)
        .frame(minHeight: 32)
        .contentShape(Rectangle())
        VStack(spacing: 0) {
            if group.folds {
                Button(action: toggle) { label }.buttonStyle(.plain)
                    .accessibilityHint(open ? "Hides the chats" : "Shows the chats")
            } else {
                label
            }
        }
        .padding(.top, size.pad() + 2)
        .padding(.bottom, 2)
        .quietHeaderSurface()
        .accessibilityAddTraits(.isHeader)
        .accessibilityIdentifier("state-\(group.id)")
    }
}

/// The home screen's top: its large title, the State/Projects switch, search, and a new chat.
struct HomeHeader: View {
    @Environment(AppModel.self) private var model
    @Binding var grouping: HomeGrouping
    @Binding var selecting: Bool
    var compose: () -> Void
    @State private var confirmingRead = false

    var body: some View {
        HStack(spacing: 8) {
            Text(selecting ? "Choose agents" : grouping.title)
                .font(Quiet.Fonts.title)
                .foregroundStyle(Quiet.ink)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .accessibilityAddTraits(.isHeader)
            if selecting {
                Spacer(minLength: 0)
                Button("Done") {
                    Haptics.select()
                    withAnimation(.quietMotion) { selecting = false }
                }
                .fontWeight(.semibold)
                .frame(minWidth: 44, minHeight: 44)
                .accessibilityIdentifier("select-done")
            } else {
                Menu {
                    Picker("Group by", selection: $grouping) {
                        ForEach(HomeGrouping.allCases) { Text($0.menu).tag($0) }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Text(grouping.label)
                        Image(systemName: "chevron.down").font(.system(size: 10, weight: .semibold))
                    }
                    .font(Quiet.Fonts.meta)
                    .foregroundStyle(Quiet.muted)
                    .padding(.horizontal, 8)
                    .frame(minHeight: 28)
                    .background(Quiet.paper2, in: RoundedRectangle(cornerRadius: Quiet.Metrics.controlRadius, style: .continuous))
                }
                .accessibilityLabel("Group by")
                .accessibilityValue(grouping.menu)
                .accessibilityIdentifier("home-grouping")
                // Quiet and always there: grey while nothing is unread.
                Button {
                    Haptics.select()
                    confirmingRead = true
                } label: {
                    Image(systemName: "checkmark.message")
                        .font(.system(size: 16, weight: .medium))
                        .foregroundStyle(model.hasHomeUnreadChats ? Quiet.ink2 : Quiet.faint)
                        .frame(minWidth: 36, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .disabled(!model.hasHomeUnreadChats)
                .accessibilityLabel("Mark all as read")
                .accessibilityIdentifier("home-mark-all-read")
                .confirmationDialog("Mark all chats as read?", isPresented: $confirmingRead, titleVisibility: .visible) {
                    Button("Mark All as Read") { _ = model.markAllRead() }
                }
                Spacer(minLength: 0)
                button("magnifyingglass", label: "Search", id: "home-search") { model.openSearch() }
                button("square.and.pencil", label: "New Agent", id: "new-agent", action: compose)
            }
        }
        .foregroundStyle(Quiet.ink)
        .padding(.leading, Quiet.Metrics.gutter)
        .padding(.trailing, Quiet.Metrics.gutter - 10)
        .padding(.vertical, 2)
    }

    private func button(_ symbol: String, label: String, id: String, action: @escaping () -> Void) -> some View {
        Button {
            Haptics.select()
            action()
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 19, weight: .medium))
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
        }
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }
}

/// The plugins' screens (the `nav` slot: Usage, Resources, Apps, Changes, Issues...) under the home header,
/// one tap each, with their status figures and badges. They wrap onto more lines where they do not all fit.
struct PlacesStrip: View {
    @Environment(AppModel.self) private var model

    /// "Label, figure": the status text or the badge count after the name.
    static func spoken(_ entry: UiContribution) -> String {
        if let status = entry.status { return "\(entry.label), \(status.text)" }
        return entry.badge > 0 ? "\(entry.label), \(entry.badge)" : entry.label
    }

    var body: some View {
        let entries = model.uiSlot("nav")
        if !entries.isEmpty {
            PlacesFlow {
                    ForEach(entries) { entry in
                        Button {
                            Haptics.select()
                            model.run(entry)
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: UiSymbol.system(entry.symbol)).font(.system(size: 13)).accessibilityHidden(true)
                                Text(entry.label).font(Quiet.Fonts.meta).lineLimit(1)
                                if let status = entry.status {
                                    DockStatus(status: status)
                                } else if entry.badge > 0 {
                                    Text("\(entry.badge)").font(Quiet.Fonts.count).monospacedDigit().foregroundStyle(Quiet.muted)
                                }
                            }
                            .foregroundStyle(Quiet.ink2)
                            .padding(.horizontal, 8)
                            .frame(minHeight: 44)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(Self.spoken(entry))
                        .accessibilityIdentifier("place-\(entry.name)")
                    }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, Quiet.Metrics.gutter - 8)
            .accessibilityIdentifier("places-strip")
        }
    }
}

/// Lays its children out left to right, wrapping onto the next line.
struct PlacesFlow: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(proposal.width ?? .infinity, subviews).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let laid = arrange(bounds.width, subviews)
        for (view, origin) in zip(subviews, laid.origins) {
            let size = view.sizeThatFits(ProposedViewSize(width: bounds.width, height: nil))
            view.place(at: CGPoint(x: bounds.minX + origin.x, y: bounds.minY + origin.y), proposal: ProposedViewSize(width: size.width, height: size.height))
        }
    }

    private func arrange(_ width: CGFloat, _ subviews: Subviews) -> (size: CGSize, origins: [CGPoint]) {
        var origins: [CGPoint] = []
        var x: CGFloat = 0, y: CGFloat = 0, row: CGFloat = 0, widest: CGFloat = 0
        for view in subviews {
            // A child wider than the column is proposed the column, so its label truncates.
            let size = view.sizeThatFits(ProposedViewSize(width: width.isFinite ? width : nil, height: nil))
            if x > 0, x + size.width > width { x = 0; y += row; row = 0 }
            origins.append(CGPoint(x: x, y: y))
            widest = max(widest, x + size.width)
            x += size.width + 2
            row = max(row, size.height)
        }
        return (CGSize(width: min(widest, width), height: y + row), origins)
    }
}

/// The phone's tabs.
enum HomeTabID: Hashable {
    case inbox, tasks, voice, more
}

/// What the More tab asks of the home list: it shows, and does it.
enum HomeAction: Equatable {
    case select, editPins
}

/// A place or action in More.
enum MoreAction {
    case calendar, schedules, history, settings, select, editPins, markAll, command
    case page(DockItem)
}

/// The places and actions More lists, for the phone's tab and the sheet beside the list on a wide screen.
struct MoreContent: View {
    @Environment(AppModel.self) private var model
    var go: (MoreAction) -> Void

    var body: some View {
        let listing = model.homeListing
        let items = HomePlaces.items(model).filter {
            !["compose", "chats", "tasks", "schedules", "settings"].contains($0.id)
        }
        List {
            Section {
                if listing.personalHub { row("Calendar", "calendar", "calendar", .calendar) }
                ForEach(items) { item in
                    row(item.label, item.symbol, item.identifier ?? item.id, .page(item), badge: item.status == nil ? item.badge : 0, status: item.status)
                }
                row("Schedules", "clock", "schedules", .schedules)
                row("History", "clock.arrow.circlepath", "history", .history)
                row("Settings", "gearshape", "dock-settings", .settings)
            }
            Section("List") {
                row("Select Agents", "checkmark.circle", "select-agents", .select)
                row("Edit Pins", "pin", "edit-pins", .editPins)
                if model.hasHomeUnreadChats { row("Mark All as Read", "checkmark.message", "mark-all-read", .markAll) }
                if listing.transcription { row("Command Mode", "headphones", "command-enter", .command) }
            }
        }
        .listStyle(.insetGrouped)
    }

    private func row(_ label: String, _ symbol: String, _ id: String, _ action: MoreAction, badge: Int = 0, status: UiStatus? = nil) -> some View {
        Button {
            Haptics.select()
            go(action)
        } label: {
            HStack(spacing: 12) {
                Image(systemName: symbol).frame(width: 26).foregroundStyle(Quiet.ink2)
                Text(label).foregroundStyle(Quiet.ink)
                Spacer()
                if let status { DockStatus(status: status) }
                if badge > 0 {
                    Text("\(badge)").font(Quiet.Fonts.count).monospacedDigit().foregroundStyle(Quiet.faint)
                }
            }
            .contentShape(Rectangle())
        }
        .accessibilityIdentifier("more-\(id)")
    }
}

extension AppModel {
    /// Does a More entry that is not a screen of its own.
    func perform(_ action: MoreAction) {
        switch action {
        case .calendar:
            // Tasks opens in its calendar view.
            UserDefaults.standard.set(true, forKey: "tasksCalendar")
            if wide { show(.tasks) } else { tab = .tasks }
        case .select:
            tab = .inbox
            path = []
            homeAction = .select
        case .editPins:
            tab = .inbox
            path = []
            homeAction = .editPins
        case .markAll: _ = markAllRead()
        case .command: enterCommand()
        case .page(let item): HomePlaces.open(item, model: self, newAgent: {})
        case .schedules, .history, .settings: break
        }
    }

    static func route(_ action: MoreAction) -> Route? {
        switch action {
        case .schedules: .schedules
        case .history: .history
        case .settings: .settings
        default: nil
        }
    }
}

/// The More tab: its list, with the screens it opens on its own stack.
struct MoreTab: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        NavigationStack(path: $model.morePath) {
            MoreContent { action in
                if let route = AppModel.route(action) { model.morePath.append(route) } else { model.perform(action) }
            }
            .navigationTitle("More")
            .navigationBarTitleDisplayMode(.large)
            .navigationDestination(for: Route.self) { RouteDestination(route: $0) }
        }
    }
}

/// The phone's root: Inbox, Tasks, Voice, More. The bar stays on each tab's screens and goes only inside a chat.
struct CompactTabs: View {
    @Environment(AppModel.self) private var model

    private var inChat: Bool {
        if case .topic = model.path.last { true } else { false }
    }

    var body: some View {
        @Bindable var model = model
        let listing = model.homeListing
        TabView(selection: Binding(get: { model.tab }, set: { choose($0) })) {
            NavigationStack(path: $model.path) {
                TopicListView()
                    .navigationDestination(for: Route.self) { RouteDestination(route: $0) }
            }
            // On the stack itself: a chat opened by a link says it too late for the bar.
            .toolbar(inChat ? .hidden : .automatic, for: .tabBar)
            .tabItem { Label("Inbox", systemImage: "tray") }
            .badge(model.stateGroups.first { $0.id == "needs_you" }?.topics.count ?? 0)
            .tag(HomeTabID.inbox)
            if listing.personalHub {
                NavigationStack {
                    TasksView()
                        .navigationDestination(for: Route.self) { RouteDestination(route: $0) }
                }
                .tabItem { Label("Tasks", systemImage: "checkmark.circle") }
                .tag(HomeTabID.tasks)
            }
            if listing.transcription {
                Color.clear
                    .tabItem { Label("Voice", systemImage: "waveform") }
                    .tag(HomeTabID.voice)
            }
            MoreTab()
                .tabItem { Label("More", systemImage: "ellipsis") }
                .tag(HomeTabID.more)
        }
        .tint(Quiet.ink)
    }

    /// Voice is an action, not a screen: it talks to Master and leaves the tab where it was.
    private func choose(_ tab: HomeTabID) {
        Haptics.select()
        if tab == .voice {
            model.startVoiceMode(topic: model.homeListing.topics.values.first { $0.master }?.id)
        } else {
            if tab == .tasks && model.tab != .tasks { UserDefaults.standard.set(false, forKey: "tasksCalendar") }
            model.tab = tab
        }
    }
}

/// The bar of places at the bottom of the list beside a chat on a wide screen: Inbox, Tasks, Voice, More.
struct HomeTabBar: View {
    @Environment(AppModel.self) private var model
    var more: () -> Void

    var body: some View {
        let listing = model.homeListing
        HStack(spacing: 0) {
            tab("Inbox", symbol: "tray", id: "inbox", selected: true, badge: model.stateGroups.first { $0.id == "needs_you" }?.topics.count ?? 0) {}
            if listing.personalHub {
                tab("Tasks", symbol: "checkmark.circle", id: "tasks") {
                    // Tasks opens in its list, not its calendar.
                    UserDefaults.standard.set(false, forKey: "tasksCalendar")
                    model.show(.tasks)
                }
            }
            if listing.transcription {
                tab("Voice", symbol: "waveform", id: "voice") {
                    model.startVoiceMode(topic: listing.topics.values.first { $0.master }?.id)
                }
            }
            tab("More", symbol: "ellipsis", id: "more", action: more)
        }
        .padding(.top, 6)
        .frame(maxWidth: .infinity)
        .background(alignment: .top) { Quiet.paper.ignoresSafeArea(edges: .bottom) }
    }

    private func tab(
        _ label: String, symbol: String, id: String, selected: Bool = false, badge: Int = 0, action: @escaping () -> Void
    ) -> some View {
        Button {
            Haptics.select()
            action()
        } label: {
            VStack(spacing: 3) {
                Image(systemName: symbol)
                    .font(.system(size: 21, weight: .regular))
                    .frame(height: 26)
                    .overlay(alignment: .topTrailing) {
                        if badge > 0 { DockBadge(count: badge).offset(x: 12, y: -5) }
                    }
                Text(label).font(.system(size: 11, weight: .medium))
            }
            .foregroundStyle(selected ? Quiet.ink : Quiet.muted)
            .frame(maxWidth: .infinity, minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityValue(badge > 0 ? "\(badge) need you" : "")
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("tab-\(id)")
    }
}

/// More beside the list on a wide screen: a sheet. What it picks runs once the sheet is gone.
struct MoreSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    /// Set to what runs after the sheet closes.
    @Binding var after: (() -> Void)?

    var body: some View {
        NavigationStack {
            MoreContent { action in
                after = {
                    if let route = AppModel.route(action) { model.show(route) } else { model.perform(action) }
                }
                dismiss()
            }
            .navigationTitle("More")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDragIndicator(.visible)
    }
}

/// Every conversation, live and exited, from More: the History list on its own screen.
struct HistoryScreen: View {
    @State private var query = ""

    var body: some View {
        HistoryList(query: query)
            .navigationTitle("History")
            .navigationBarTitleDisplayMode(.inline)
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .automatic), prompt: "History")
    }
}

/// The times Snooze offers, from the kit, and a time of the owner's own. Sized to its content.
struct SnoozeSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    var pick: SnoozePick
    @State private var custom = Date().addingTimeInterval(3600)
    @State private var choosing = false
    @State private var detent: PresentationDetent?

    var body: some View {
        let small = PresentationDetent.height(Self.header + CGFloat(pick.choices.count) * Self.row + 20)
        let tall = PresentationDetent.height(Self.header + CGFloat(pick.choices.count + 2) * Self.row + 20)
        VStack(spacing: 0) {
            ZStack {
                Text("Snooze until").font(.headline).foregroundStyle(Quiet.ink)
                HStack {
                    Button("Cancel") { dismiss() }
                        .foregroundStyle(Quiet.ink)
                        .accessibilityIdentifier("snooze-cancel")
                    Spacer()
                }
            }
            .padding(.horizontal, Quiet.Metrics.gutter)
            .frame(height: Self.header)
            VStack(spacing: 0) {
                ForEach(pick.choices) { choice in
                    Button {
                        if let ms = choice.untilMs {
                            snooze(Date(timeIntervalSince1970: Double(ms) / 1000))
                        } else {
                            withAnimation(.quietMotion) { choosing = true; detent = tall }
                        }
                    } label: {
                        HStack {
                            Text(choice.title).foregroundStyle(Quiet.ink)
                            Spacer()
                            if let ms = choice.untilMs {
                                Text(Self.when(ms)).font(Quiet.Fonts.meta).foregroundStyle(Quiet.faint)
                            }
                        }
                        .padding(.horizontal, Quiet.Metrics.gutter)
                        .frame(height: Self.row)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("snooze-\(choice.id)")
                }
                if choosing {
                    HStack {
                        DatePicker("Until", selection: $custom, in: Date()..., displayedComponents: [.date, .hourAndMinute])
                            .datePickerStyle(.compact)
                            .accessibilityIdentifier("snooze-picker")
                    }
                    .padding(.horizontal, Quiet.Metrics.gutter)
                    .frame(height: Self.row)
                    Button("Snooze") { snooze(custom) }
                        .fontWeight(.semibold)
                        .foregroundStyle(Quiet.ink)
                        .frame(maxWidth: .infinity, minHeight: Self.row, alignment: .leading)
                        .padding(.horizontal, Quiet.Metrics.gutter)
                        .accessibilityIdentifier("snooze-custom-done")
                }
            }
            Spacer(minLength: 0)
        }
        .background(Quiet.paper)
        .presentationDetents([small, tall], selection: Binding(get: { detent ?? small }, set: { detent = $0 }))
        .presentationDragIndicator(.hidden)
        .tint(Quiet.ink)
    }

    private static let header: CGFloat = 56
    private static let row: CGFloat = 48

    private func snooze(_ until: Date) {
        Haptics.select()
        Task { await model.setSnoozed(topic: pick.topic, until: until) }
        dismiss()
    }

    private static func when(_ ms: Int64) -> String {
        let date = Date(timeIntervalSince1970: Double(ms) / 1000)
        let format = DateFormatter()
        format.setLocalizedDateFormatFromTemplate(Calendar.current.isDateInToday(date) ? "jmm" : "EEE jmm")
        return format.string(from: date)
    }
}
