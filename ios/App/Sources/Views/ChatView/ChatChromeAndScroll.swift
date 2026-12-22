import SwiftUI
import UIKit
import VendettaKit

/// The chat's actions, in its bar: apart from the chat, as they read what changes
/// with any chat (the listing, unread chats), so those never redraw its messages.
struct ChatMenu: View {
    @Environment(AppModel.self) private var model
    let topic: String?
    let running: Bool
    let stopNow: Date
    @Binding var photos: Bool
    @Binding var refreshes: Int
    @Binding var finding: String?
    @Binding var inspecting: Bool
    @Binding var renaming: Bool
    @Binding var choosingManagers: Bool
    @Binding var choosingTeam: Bool
    @Binding var addingToTeam: Bool
    @Binding var picturing: Bool
    @Binding var confirmStop: Bool
    @Binding var confirmForceStop: Bool
    @Binding var confirmDelete: Bool
    @Binding var restartAsking: String?
    private var info: Topic? { model.feed(topic).topic }

    var body: some View {
        Menu {
            ChatBarMenuItems(
                topic: topic, stopNow: stopNow, photos: $photos, refreshes: $refreshes, finding: $finding,
                inspecting: $inspecting, renaming: $renaming, choosingManagers: $choosingManagers,
                choosingTeam: $choosingTeam, addingToTeam: $addingToTeam, picturing: $picturing,
                confirmStop: $confirmStop, confirmForceStop: $confirmForceStop, restartAsking: $restartAsking,
                confirmDelete: $confirmDelete)
        } label: {
            let updateBadge = info.map { restartable($0) && model.updateLine($0) != nil } ?? false
            ZStack(alignment: .topTrailing) {
                Image(systemName: "ellipsis.circle").foregroundStyle(Quiet.ink)
                if updateBadge {
                    Text("1")
                        .font(.system(size: 9, weight: .bold))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 4)
                        .frame(minWidth: 14, minHeight: 14)
                        .background(Color.accentColor, in: Capsule())
                        .offset(x: 6, y: -5)
                        .accessibilityLabel("1 update available")
                }
            }
        }
        .tint(Quiet.ink)
        .accessibilityIdentifier("chat-actions")
    }
}

extension ChatMenu {
    /// Whether this chat's agent can restart from its menu: live, not starting, managed, in reach.
    private func restartable(_ info: Topic) -> Bool {
        info.state != .exited && !info.starting && info.access.manages && model.unreachableWorker(info) == nil
    }
}

/// The chat's name and, below it, its state, in its bar: apart from the chat,
/// as they read what changes with any chat (project names, history), so those
/// never redraw its messages. As wide as the room between the bar's buttons, so
/// it stays centred and a long name truncates in every state.
struct ChatTitle: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    let topic: String?
    let title: String
    /// The room between the bar's buttons; nil until the chat's width is known.
    let width: CGFloat?
    /// The agent's model, shown beside its project.
    var facts: ChatFacts? = nil
    @AppStorage(ChatViewMode.key) private var modeSetting = ChatViewMode.normal.rawValue
    private var info: Topic? { model.feed(topic).topic }

    /// What the bar's buttons take on each side of the title: the margin, a button, and a gap.
    static let buttons: CGFloat = 72

    /// The title's width in a chat `chat` points wide; nil before that is known.
    static func width(in chat: CGFloat) -> CGFloat? {
        chat > 0 ? max(120, chat - 2 * buttons) : nil
    }

    var body: some View {
        chatTitle(title)
            // Like system bars, the title stops growing before accessibility sizes.
            .dynamicTypeSize(...DynamicTypeSize.xLarge)
            .frame(width: width)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("chat-title")
    }


    /// The chat's avatar as its row draws it (state ring, harness chip, dimmed while muted),
    /// its name, and its host; below, its state, and a manager's team by state.
    @ViewBuilder
    private func chatTitle(_ title: String) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                if let info {
                    // No state ring: the line below says the state.
                    AgentMark(topic: info, state: avatarState(info), symbol: masterSymbol, size: 26, dimmed: info.muted)
                }
                Text(title).font(.headline).lineLimit(1).minimumScaleFactor(0.7)
                if let info {
                    if typeSize.isAccessibilitySize { ManagerLink(topic: info, tinted: false) }
                    ReloadMark(topic: info)
                    DeclaredMark(declared: info.declared, state: false)
                    // Beside the name only at accessibility sizes, which have no line below.
                    if typeSize.isAccessibilitySize { SharedMark(shared: info.shared) }
                }
                if let busy = model.feed(topic).busy {
                    Spinner(color: .secondary, lineWidth: 1.5).frame(width: 11, height: 11)
                        .accessibilityLabel(busy)
                }
            }
            // The host keeps the line's end, its room on both sides so the name stays centred.
            .frame(maxWidth: .infinity)
            .padding(.horizontal, 20)
            .overlay(alignment: .trailing) {
                if let info { HostIcon(topic: info) }
            }
            if let info, !typeSize.isAccessibilitySize {
                // A sub-manager's tag may leave no room for the state's
                // name; its dot stays, and VoiceOver reads it.
                ViewThatFits(in: .horizontal) {
                    stateLine(info, label: true, meta: true)
                    stateLine(info, label: true, meta: false)
                    stateLine(info, label: false, meta: false)
                }
            }
        }
    }

    /// Its harness, for its avatar's chip.
    private func provider(_ info: Topic) -> String {
        info.provider ?? model.historyProvider(for: info.id) ?? ""
    }

    /// A manager's team, everyone beneath it at any depth, by state, as its folded row counts them.
    private func team(_ info: Topic) -> [StateCount] {
        guard info.manager else { return [] }
        func find(_ rows: [TreeRow]) -> TreeRow? {
            for row in rows {
                if row.id == info.id { return row }
                if let found = find(row.team) { return found }
            }
            return nil
        }
        let row = model.listing.tree().sections.lazy.compactMap { find($0.rows) }.first
        return StateCount.of(row?.members.map(\.state) ?? [])
    }

    /// The Master's crown, as its row draws it.
    private var masterSymbol: String? { info?.master == true ? "crown" : nil }

    /// The state its avatar shows, as its row's: none known while its worker is out of reach.
    private func avatarState(_ info: Topic) -> AgentState {
        if model.unreachableWorker(info) != nil { return .unknown }
        return model.shownState(info)
    }

    /// Below the chat's name: its state (omitted for a manager whose team works: its counts
    /// say so), a manager's team by state, and its member link. The avatar and the title's
    /// end show its harness and host.
    private func stateLine(_ info: Topic, label: Bool, meta: Bool) -> some View {
        let state = model.shownState(info)
        let quiet = info.manager && state == .teamWorking
        let word = info.declared?.stateLabel ?? state.label
        let team = meta ? team(info) : []
        let reachable = model.unreachableWorker(info) == nil
        // What stands first on the line, so a dot never leads it nor goes missing between items.
        let hasState = reachable ? (model.feed(info.id).start != nil || !quiet) : label
        let hasMeta = meta && !info.master && reachable
        return HStack(spacing: 4) {
            // A new agent's start stands in for its state, worded and toned as the start bar.
            if model.unreachableWorker(info) != nil {
                // Out of reach: its last state is no longer known.
                if label { Text("Unreachable").accessibilityIdentifier("chat-unreachable") }
            } else if let start = model.feed(info.id).start?.view() {
                StartMark(view: start, size: 8)
                if label { Text(start.title).foregroundStyle(start.tone == .quiet ? Quiet.muted : start.tone.ink) }
            } else if !quiet {
                StateGlyph(state: state, size: 8)
                    .accessibilityHidden(label)
                if label { Text(word) }
            }
            if hasMeta {
                if hasState { Text("·") }
                Text(model.listing.projectName(info))
                if let name = facts?.modelName {
                    Text("·")
                    Text(name)
                }
            }
            if !team.isEmpty {
                if hasState || hasMeta { Text("·") }
                GlyphCounts(counts: team).accessibilityIdentifier("chat-team-counts")
            }
            // A sub-manager names its own manager here too.
            if !info.managers.isEmpty { ManagerLink(topic: info, separated: true, tinted: false) }
            if let sandbox = info.sandbox, sandbox.dimmed {
                Text("·")
                SandboxMark(sandbox: sandbox, name: false)
            }
            let sharing = model.listing.sharing[info.id]
            if let shared = info.shared {
                Text("·")
                Text(sharing?.note == nil ? shared.label : "\(shared.by) · not reachable")
                    .accessibilityLabel(sharing?.spoken ?? shared.label)
                    .accessibilityIdentifier("chat-shared-by")
            } else if let line = sharing?.with {
                Text("·")
                Text(line).accessibilityIdentifier("chat-shared-with")
            }
            // An agent whose status went unreported says for how long.
            if info.staleMs != nil {
                Text("·")
                StaleFor(staleMs: info.staleMs)
            }
            // A stopped chat auto-delete will remove says when, as does an idle ephemeral one.
            if state == .exited || info.ephemeral, info.deletesMs != nil, !info.starting {
                Text("·")
                DeletesIn(deletesMs: info.deletesMs)
            }
            // How much of the chat shows; the title opens the menu that changes it.
            if label {
                HStack(spacing: 3) {
                    if let mode = ChatViewMode(rawValue: modeSetting), mode != .normal {
                        Text("·")
                        Text(mode.label).fixedSize()
                    }
                    Image(systemName: "chevron.down").font(.system(size: 8, weight: .semibold))
                }
                .accessibilityIdentifier("chat-view-mode")
            }
        }
        .font(.caption)
        .foregroundStyle(Quiet.muted)
        .lineLimit(1)
        .contentTransition(.opacity)
        .fixedSize(horizontal: true, vertical: false)
    }
}

/// The approval banner, saying where the agent runs: apart from the chat, as
/// project names change with any chat.
struct ChatApprovalBanner: View {
    @Environment(AppModel.self) private var model
    let info: Topic
    var answerable = false

    var body: some View {
        ApprovalBanner(kicker: model.runsIn(info), answerable: answerable)
    }
}

extension AppModel {
    /// Where a chat's agent runs: its project, its place (`arch · sandbox home`), and
    /// its provider, those the app knows. `provider: false` where the provider shows as
    /// its icon instead. A worker out of reach says so apart, by name.
    func runsIn(_ info: Topic, provider named: Bool = true) -> [String?] {
        let provider = named ? history.first { $0.topic == info.id }?.provider : nil
        let at = unreachableWorker(info) == nil ? place(of: info)?.full : nil
        return [info.group == nil ? nil : state.projectName(info), at, provider.map(harnessName)]
    }
}

struct DayHeader: View {
    var date: Date
    /// "Thursday, Dec 17"; `ChatBubble` draws its days in the same words.
    static let format = Date.FormatStyle.dateTime.weekday(.wide).day().month()

    var body: some View {
        Text(date, format: Self.format)
            .font(Quiet.Fonts.meta.weight(.medium))
            .foregroundStyle(Quiet.muted)
            .padding(.top, 16)
            .padding(.bottom, 6)
    }
}

/// Pulling up past the newest message reloads the chat from the server, for
/// a reply the app may have missed: a ring fills as it is pulled and, once
/// full, the arrow spins until the server answered, as the system's own pull
/// to refresh starts while the finger is still down.
struct PullUpToRefresh: ViewModifier {
    /// Changed by the chat's menu: refresh as if pulled.
    var trigger: Int
    /// The chat's list, which reports the pull.
    var tracker: ChatScroll
    var action: () async -> Bool
    @State private var phase = Phase.idle
    /// Past the end, so about twice that of finger travel against the bounce.
    static let distance: CGFloat = 100

    enum Phase: Equatable {
        case idle, refreshing, done(Bool)
    }

    func body(content: Content) -> some View {
        content
            .overlay(alignment: .bottom) {
                if #available(iOS 18, *) {
                    indicator
                        .allowsHitTesting(false)
                        .animation(.snappy, value: phase)
                }
            }
            .onChange(of: trigger) { _, _ in
                if phase == .idle { refresh() }
            }
            .onAppear {
                tracker.distance = Self.distance
                tracker.crossed = {
                    if phase == .idle { refresh() }
                }
            }
    }

    private func refresh() {
        Haptics.send()
        phase = .refreshing
        Task {
            let ok = await action()
            if ok { Haptics.success() } else { Haptics.error() }
            phase = .done(ok)
            try? await Task.sleep(nanoseconds: 1_400_000_000)
            phase = .idle
        }
    }

    @available(iOS 18, *)
    @ViewBuilder private var indicator: some View {
        let pull = tracker.pull
        let progress = min(pull / Self.distance, 1)
        switch phase {
        case .idle where pull > 6:
            ZStack {
                Circle().stroke(.quaternary, lineWidth: 3)
                Circle()
                    .trim(from: 0, to: progress)
                    .stroke(progress >= 1 ? Color.app : .secondary, style: StrokeStyle(lineWidth: 3, lineCap: .round))
                    .rotationEffect(.degrees(-90))
                Image(systemName: "arrow.clockwise")
                    .font(.footnote.weight(.bold))
                    .foregroundStyle(progress >= 1 ? Color.app : .secondary)
                    .rotationEffect(.degrees(progress * 270))
            }
            .frame(width: 30, height: 30)
            .scaleEffect(0.6 + 0.4 * progress)
            .opacity(progress)
            // In the middle of the space the pull opens below the last message.
            .padding(.bottom, max(6, (pull - 30) / 2))
            .accessibilityHidden(true)
        case .refreshing:
            pill(Image(systemName: "arrow.clockwise").symbolEffect(.rotate, options: .repeating), "Refreshing")
        case .done(let ok):
            pill(
                Image(systemName: ok ? "checkmark.circle.fill" : "exclamationmark.triangle.fill")
                    .foregroundStyle(ok ? Color.green : Color.orange)
                    .symbolEffect(.bounce, value: phase),
                ok ? "Up to date" : "Couldn't reach Vendetta")
        default:
            EmptyView()
        }
    }

    /// Only the icon moves; the words stay put.
    private func pill(_ icon: some View, _ text: String) -> some View {
        HStack(spacing: 6) {
            icon
            Text(text)
        }
        .font(.subheadline.weight(.medium))
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(.regularMaterial, in: Capsule())
        .padding(.bottom, 10)
        .transition(.move(edge: .bottom).combined(with: .opacity))
    }
}

/// Above a chat's oldest message while Vendetta holds older ones: a spinner
/// while they load, the same height either way so nothing shifts.
struct OlderRow: View {
    let loading: Bool

    var body: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text("Loading earlier messages").font(.footnote).foregroundStyle(Quiet.muted)
        }
        .opacity(loading ? 1 : 0)
        .frame(maxWidth: .infinity, minHeight: 36)
        .accessibilityHidden(!loading)
        .accessibilityIdentifier("older-messages")
    }
}

/// A chat with no messages whose history could not be read: says so with
/// Retry, or that it is read again.
struct ChatHistoryUnavailable: View {
    let history: WireTopicHistory
    let retry: () -> Void

    var body: some View {
        switch history {
        case .failed:
            ContentUnavailableView {
                Label(ChatHistoryRow.failed, systemImage: "exclamationmark.triangle")
                    .accessibilityIdentifier("chat-history-failed")
            } description: {
                Text("Vendetta reads it again on its own.")
            } actions: {
                Button("Retry", action: retry)
                    .buttonStyle(.bordered)
                    .accessibilityIdentifier("chat-history-retry")
            }
        case .retrying:
            ProgressView("Loading history")
                .padding(.top, 40)
                .accessibilityIdentifier("chat-history-retrying")
        }
    }
}

/// Above a chat's messages, while its history could not be read: says so
/// with Retry, or that it is read again.
struct ChatHistoryRow: View {
    static let failed = "Couldn't load this chat's history"
    let history: WireTopicHistory
    let retry: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            switch history {
            case .failed:
                Image(systemName: "exclamationmark.triangle").foregroundStyle(Quiet.muted)
                Text(Self.failed).font(Quiet.Fonts.meta).foregroundStyle(Quiet.ink2)
                    .accessibilityIdentifier("chat-history-failed")
                Spacer(minLength: 8)
                Button("Retry", action: retry)
                    .font(Quiet.Fonts.chip)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .accessibilityIdentifier("chat-history-retry")
            case .retrying:
                ProgressView().controlSize(.small)
                Text("Loading history").font(Quiet.Fonts.meta).foregroundStyle(Quiet.muted)
                    .accessibilityIdentifier("chat-history-retrying")
                Spacer(minLength: 0)
            }
        }
        .padding(.horizontal, 4)
        .frame(maxWidth: .infinity, minHeight: 44)
    }
}

/// The jump button, while the reader is away from the newest message: only this view
/// redraws as they scroll to or from it, not the chat.
struct JumpOverlay: View {
    let scroll: ChatScroll
    let unread: Int

    var body: some View {
        if !scroll.nearEnd {
            JumpButton(unread: unread) { scroll.jumpToEnd() }
                .padding(16)
                .transition(.scale.combined(with: .opacity))
        }
    }
}

/// Calls `reached` as the reader scrolls to the chat's top: only this view redraws for it.
struct NearTop: View {
    let scroll: ChatScroll
    let reached: () -> Void

    var body: some View {
        Color.clear
            .onChange(of: scroll.nearTop) { _, near in
                if near { reached() }
            }
    }
}

struct JumpButton: View {
    var unread: Int
    var action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: "chevron.down")
                .font(.body.weight(.semibold))
                .frame(width: 44, height: 44)
                .foregroundStyle(Quiet.ink)
                .background(Quiet.paper2, in: Circle())
                .overlay(Circle().strokeBorder(Quiet.rule2, lineWidth: 1))
                .overlay(alignment: .topTrailing) {
                    if unread > 0 {
                        Text(unread > 99 ? "99+" : "\(unread)")
                            .font(Quiet.Fonts.count)
                            .monospacedDigit()
                            .foregroundStyle(Quiet.paper)
                            .padding(.horizontal, 5)
                            .frame(minWidth: 18, minHeight: 18)
                            .background(Quiet.ink, in: Capsule())
                            .offset(x: 6, y: -6)
                            .accessibilityLabel("\(unread) unread")
                    }
                }
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Jump to latest")
        .accessibilityIdentifier("jump-to-latest")
    }
}

/// An agent waits on a permission dialog, which only the owner answers.
struct ApprovalBanner: View {
    /// Where the agent runs, as `project · provider`, when known.
    var kicker: [String?] = []
    /// The chat's approval card answers the dialog.
    var answerable = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                StateGlyph(state: .approval, size: 9)
                Text(MetaLine(["Approval"] + kicker).text)
                    .font(Quiet.Fonts.kicker)
                    .foregroundStyle(Quiet.alarm)
                    .lineLimit(1)
            }
            Text("Approval required").font(Quiet.Fonts.heading).foregroundStyle(Quiet.ink)
            Text(answerable
                ? "Answer it below, or in the agent's terminal."
                : "Answer it in the agent's terminal. Messages you send wait until its call is done.")
                .font(.footnote)
                .foregroundStyle(Quiet.muted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, Quiet.Metrics.gutter)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Quiet.paper)
        .overlay(alignment: .bottom) { Hairline() }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("approval-banner")
        .onAppear { Haptics.attention() }
    }
}

/// Search within one chat: a field, how many messages match, and stepping
/// between them.
struct FindBar: View {
    @Binding var query: String
    let count: Int
    let index: Int
    var move: (Int) -> Void
    var done: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 10) {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("Search in chat", text: $query)
                    .focused($focused)
                    .submitLabel(.search)
                    .onSubmit { move(1) }
                    .accessibilityIdentifier("chat-find")
                if query.count >= 2 {
                    Text(count == 0 ? "None" : "\(index + 1) of \(count)")
                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(Color(uiColor: .tertiarySystemFill), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            Button { move(-1) } label: { Image(systemName: "chevron.up") }
                .disabled(count == 0)
                .accessibilityLabel("Earlier match")
            Button { move(1) } label: { Image(systemName: "chevron.down") }
                .disabled(count == 0)
                .accessibilityLabel("Later match")
            Button("Done", action: done)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(.bar)
        .overlay(alignment: .bottom) { Divider() }
        .onAppear { focused = true }
    }
}
