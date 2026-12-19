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

/// The chats of the By State list: those that need the owner first, then those ready to review, then those working,
/// then the settled ones, folded.
struct StateGroup: Identifiable {
    var id: String
    var title: String
    var topics: [Topic]
    /// Folded away until the owner opens it.
    var folds: Bool
}

enum HomeGroups {
    /// Each chat once, in its group; the master is the list's own row. `wait` is when a chat's newest message came.
    @MainActor static func byState(_ listing: Listing, model: AppModel) -> [StateGroup] {
        var needs: [(Topic, Int64)] = [], review: [(Topic, Int64)] = [], working: [(Topic, Int64)] = [], settled: [(Topic, Int64)] = []
        for topic in listing.topics.values where !topic.master {
            let feed = model.feed(topic.id)
            let since = feed.lines.sinceMs ?? topic.createdMs
            switch model.shownState(topic) {
            case .question, .approval: needs.append((topic, since))
            case .running, .starting, .teamWorking: working.append((topic, since))
            case .exited where feed.homeUnread == 0: settled.append((topic, since))
            default: review.append((topic, since))
            }
        }
        // Longest wait first among those asking; the newest first elsewhere.
        func ordered(_ list: [(Topic, Int64)], oldest: Bool = false) -> [Topic] {
            list.sorted { oldest ? $0.1 < $1.1 : $0.1 > $1.1 }.map(\.0)
        }
        return [
            StateGroup(id: "needs", title: "Needs you", topics: ordered(needs, oldest: true), folds: false),
            StateGroup(id: "review", title: "Review", topics: ordered(review), folds: false),
            StateGroup(id: "working", title: "Working", topics: ordered(working), folds: false),
            StateGroup(id: "settled", title: "Settled", topics: ordered(settled), folds: true),
        ].filter { !$0.topics.isEmpty }
    }
}

/// A By State section's label: its name and count; a folding one opens and closes.
struct StateHeader: View {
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
            Text(group.title).font(Quiet.Fonts.section).foregroundStyle(Quiet.muted)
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
        .padding(.top, 10)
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

    var body: some View {
        HStack(spacing: 16) {
            Text(selecting ? "Choose agents" : grouping.title)
                .font(.system(size: 30, weight: .bold))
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
                    .overlay(
                        RoundedRectangle(cornerRadius: Quiet.Metrics.controlRadius, style: .continuous).stroke(Quiet.rule2, lineWidth: Quiet.Metrics.hairline))
                }
                .accessibilityLabel("Group by")
                .accessibilityValue(grouping.menu)
                .accessibilityIdentifier("home-grouping")
                Spacer(minLength: 0)
                Button {
                    Haptics.select()
                    model.openSearch()
                } label: {
                    Image(systemName: "magnifyingglass").font(.system(size: 19, weight: .medium))
                }
                .accessibilityLabel("Search")
                .accessibilityIdentifier("home-search")
                Button {
                    Haptics.select()
                    compose()
                } label: {
                    Image(systemName: "square.and.pencil").font(.system(size: 19, weight: .medium))
                }
                .accessibilityLabel("New Agent")
                .accessibilityIdentifier("new-agent")
            }
        }
        .foregroundStyle(Quiet.ink)
        .padding(.horizontal, Quiet.Metrics.gutter)
        .padding(.top, 6)
        .padding(.bottom, 6)
    }
}

/// The bar of places at the bottom of the home screen: Inbox, Tasks, Voice, More. Inbox is where it sits and
/// counts what needs the owner.
struct HomeTabBar: View {
    @Environment(AppModel.self) private var model
    var more: () -> Void

    var body: some View {
        let listing = model.homeListing
        let counts = HomeStatus.counts(model)
        HStack(spacing: 0) {
            tab("Inbox", symbol: "tray", id: "inbox", selected: true, badge: counts.asking + counts.approvals) {}
            if listing.personalHub {
                tab("Tasks", symbol: "checkmark.circle", id: "tasks") {
                    // Tasks opens in its list, not its calendar.
                    UserDefaults.standard.set(false, forKey: "tasksCalendar")
                    model.show(.tasks)
                }
            }
            if listing.transcription {
                tab("Voice", symbol: "waveform", id: "voice") {
                    // Talk to Master without leaving the screen you are on.
                    model.startVoiceMode(topic: listing.tree(filter: "").master?.id)
                }
            }
            tab("More", symbol: "ellipsis", id: "more", action: more)
        }
        .padding(.top, 6)
        .frame(maxWidth: .infinity)
        .background(alignment: .top) {
            Quiet.paper.ignoresSafeArea(edges: .bottom)
                .overlay(alignment: .top) { Rectangle().fill(Quiet.rule).frame(height: Quiet.Metrics.hairline) }
        }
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

/// Where the tab bar's More leads: the places that have no tab, and the list's own actions.
struct MoreSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    var select: () -> Void
    var editPins: () -> Void
    var newAgent: () -> Void

    var body: some View {
        let listing = model.homeListing
        let items = HomePlaces.items(model).filter { !["compose", "chats", "tasks", "settings"].contains($0.id) }
        NavigationStack {
            List {
                Section {
                    if listing.personalHub {
                        row("Calendar", symbol: "calendar", id: "calendar") {
                            // Tasks opens in its calendar view.
                            UserDefaults.standard.set(true, forKey: "tasksCalendar")
                            model.show(.tasks)
                        }
                    }
                    ForEach(items) { item in
                        row(item.label, symbol: item.symbol, id: item.identifier ?? item.id, badge: item.status == nil ? item.badge : 0) {
                            HomePlaces.open(item, model: model, newAgent: newAgent)
                        }
                    }
                    row("History", symbol: "clock.arrow.circlepath", id: "history") { model.show(.history) }
                    row("Settings", symbol: "gearshape", id: "dock-settings") { model.push(.settings) }
                }
                Section("List") {
                    row("Select Agents", symbol: "checkmark.circle", id: "select-agents", later: false, action: select)
                    row("Edit Pins", symbol: "pin", id: "edit-pins", later: false, action: editPins)
                    if model.hasHomeUnreadChats {
                        row("Mark All as Read", symbol: "checkmark.message", id: "mark-all-read") { _ = model.markAllRead() }
                    }
                    if listing.transcription {
                        row("Command Mode", symbol: "headphones", id: "command-enter") { model.enterCommand() }
                    }
                }
            }
            .listStyle(.insetGrouped)
            .navigationTitle("More")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .presentationDragIndicator(.visible)
    }

    /// A place or action: the sheet closes, then it opens.
    private func row(
        _ label: String, symbol: String, id: String, badge: Int = 0, later: Bool = true, action: @escaping () -> Void
    ) -> some View {
        Button {
            Haptics.select()
            dismiss()
            if later {
                Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(250))
                    action()
                }
            } else {
                action()
            }
        } label: {
            HStack(spacing: 12) {
                Image(systemName: symbol).frame(width: 26).foregroundStyle(Quiet.ink2)
                Text(label).foregroundStyle(Quiet.ink)
                Spacer()
                if badge > 0 { DockBadge(count: badge) }
            }
            .contentShape(Rectangle())
        }
        .accessibilityIdentifier("more-\(id)")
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
