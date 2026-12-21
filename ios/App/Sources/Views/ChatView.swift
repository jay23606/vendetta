import VendettaKit
import SwiftUI
import UIKit
import os

/// A chat. Where one chat can take another's place, it is shown with `.id(topic)`:
/// its list, scroll, and window are its own, never the last chat's.
struct ChatView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var colorScheme
    let topic: String?
    @State private var replyTo: Message?
    /// A Progress item replied to instead of a message: one reference at a time.
    @State private var replyItem: ProgressReply?
    /// The chat's width, at first the window's: the title, built for its width, is
    /// built once as the chat opens, not again once the chat is first laid out.
    @State private var chatWidth: CGFloat = ChatView.windowWidth
    /// Where the bars below the list start and where the list ends, on screen: the list clears
    /// whatever of the bars it reaches into, however the safe area reports them.
    @State private var barsTop: CGFloat = .infinity
    /// What the lists above the message box have between it and the title.
    @State private var pickerSpace = PickerSpace()
    @State private var listBottom: CGFloat = 0
    /// How many of the newest rows the chat holds, a folded run one of them; more
    /// as the reader reaches the top, a page again once they are back at the end.
    /// The list lays out only the rows that show, whatever it holds.
    @State private var shown = 0
    /// The routine team update runs opened here, by the run's first card; folded again on leaving the chat.
    @State private var openRuns: Set<String> = []
    static let page = 60

    /// How many rows the chat holds: those set, or a page.
    private var window: Int { shown > 0 ? shown : Self.page }
    /// Whether a new newest message takes the chat to its end: while it follows, or one
    /// this device just sent. Owner messages from elsewhere (another device, a relay,
    /// an agent's send to the Master) leave a scrolled-up reader where they are.
    static func follows(_ newest: Message?, following: Bool) -> Bool {
        following || newest?.id.hasPrefix("local-") == true
    }


    @State private var confirmStop = false
    /// Force stop, asked once its agent ran on after a Stop.
    @State private var confirmForceStop = false
    /// Now, ticking while its agent is stopping, so Stop's label counts.
    @State private var stopNow = Date()
    /// A Restart the worker refused as busy, asking to force it.
    @State private var restartAsking: String?
    @State private var confirmDelete = false
    @State private var renaming = false
    @State private var picturing = false
    @State private var inspecting = false
    /// The chat's Changes screen, open.
    @State private var viewingChanges = false
    /// The agent's model, effort and context use, read as the chat opens and its turns end.
    @State private var facts = ChatFacts()
    /// A manager's team model and effort, open.
    @State private var choosingTeam = false
    /// A new agent in this manager's team, its screen open.
    @State private var addingToTeam = false
    @State private var choosingManagers = false
    /// The menu's Refresh, shown like a pull.
    @State private var refreshes = 0
    @State private var puller = ChatScroll()
    @State private var reading: Message?
    @State private var photos = false
    /// Searching inside this chat: the query and which match is shown.
    @State private var finding: String?
    @State private var match = 0
    /// What agents write between a prompt and the final reply folds into one row, in every chat.
    /// The agents' thinking in chats, on this device.
    @AppStorage(ChatView.thinkingKey) private var thinkingSetting = true
    /// The tool calls agents made, between their responses, on this device.
    @AppStorage(ChatView.toolCallsKey) private var toolCallsSetting = true
    /// A running turn's code changes as cards, on this device; off, the server sends no diffs.
    @AppStorage(ChatView.liveDiffsKey) private var liveDiffsSetting = true
    /// What this chat shows, on this device: Reply, Normal, or All.
    @AppStorage(ChatViewMode.key) private var modeSetting = ChatViewMode.normal.rawValue
    private var mode: ChatViewMode { ChatViewMode(rawValue: modeSetting) ?? .normal }
    private var showThinking: Bool { mode.resolves(thinkingSetting, reply: false, all: true) }
    private var showToolCalls: Bool { mode.resolves(toolCallsSetting, reply: false, all: true) }
    private var showLiveDiffs: Bool { mode.resolves(liveDiffsSetting, reply: false, all: true) }
    /// A pinned page open full screen.
    @State private var openPage: PageRef?
    /// The list of the chat's pinned pages, opened from its bar.
    @State private var pinsOpen = false
    /// The reply a reference link opened, highlighted for a moment.
    @State private var highlighted: String?
    static let thinkingKey = "showThinking"
    static let toolCallsKey = "showToolCalls"
    static let liveDiffsKey = "showLiveDiffs"
    @Environment(\.dynamicTypeSize) private var typeSize

    /// This chat's part of the state: the chat redraws when it changes, not when any chat does.
    private var feed: ChatFeed { model.feed(topic) }
    private var info: Topic? { feed.topic }

    private var messages: [Message] { feed.messages }

    /// How this chat shows its newest `rows` rows. Searching shows every
    /// message, so each match can be scrolled to.
    private func options(rows: Int) -> RowsOptions {
        RowsOptions(
            rows: rows, showThinking: showThinking, showToolCalls: showToolCalls, showLiveDiffs: showLiveDiffs,
            running: info?.state == .running, mode: mode.kit)
    }

    private var chatMedia: [MediaItem] { feed.media }

    private static func marked(_ row: ChatRow, _ marks: Set<String>) -> Bool {
        row.messages.contains { marks.contains($0.id) }
    }

    /// The key window's width, where a chat opening takes all of it.
    static var windowWidth: CGFloat {
        UIApplication.shared.connectedScenes.lazy.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first?.bounds.width ?? 0
    }

    var body: some View {
        // The chat redraws as its messages change.
        let _ = messages
        // A tool call opening or answering changes its row's height.
        let _ = model.toolDetails.version
        // Out of reach: neither working nor taking input until the coordinator is back.
        let away: WireTopicWorker? = model.unreachableWorker(info)
        let running: Bool = info?.state == .running && away == nil
        // A new agent's start shows in its own bar until it is ready, and the composer queues meanwhile.
        let starting = info?.starting == true
        // At its provider's usage limit: its own bar says until when.
        let limited: Bool = info?.state == .limited && away == nil && !starting
        // The message box draws its own rule only with no bar above it.
        let ruled: Bool = !(running || starting || limited || feed.progress != nil)
        let title = feed.title
        // The window, each response on its own, albums, a question's resolved
        // pages as one card, and the running turn's status, which
        // shows in a bar above the composer, not in the list.
        let drawn = feed.rows(options(rows: window)) { model.rows(topic, $0) }
        let messages = drawn.shown
        let threads = drawn.threads
        let found = matches(in: messages, runs: drawn.routine)
        let rows = drawn.rows
        // Where an app interrupted a turn: under the last shown message at or before it.
        let interruptMarks = drawn.interrupted
        let lastMarked = messages.last.map { interruptMarks.contains($0.id) } ?? false
        let items = chatItems(drawn, away: away, starting: starting, found: found)
        let _ = prerender(rows)
        decorated(
            messagesList(items, rows: rows, messages: messages, found: found)
        // Over the messages, below the bar it opens from, so nothing moves.
        .overlay(alignment: .top) {
            if pinsOpen, let topic, let pins = info?.pins, pins.count > 1 {
                PinnedPagesList(
                    topic: topic, pins: pins,
                    open: { pin in
                        pinsOpen = false
                        openPage = PageRef(pin)
                    },
                    close: { withAnimation(.quietMotion) { pinsOpen = false } }
                )
                .transition(.opacity)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                if finding != nil {
                    FindBar(
                        query: Binding(get: { finding ?? "" }, set: { finding = $0 }),
                        count: found.count, index: match,
                        move: { step in
                            guard !found.isEmpty else { return }
                            match = (match + step + found.count) % found.count
                            showMatch(found[match])
                        },
                        done: { finding = nil })
                }
                ConnectionBanner()
                if let info, info.state == .approval {
                    ChatApprovalBanner(
                        info: info,
                        answerable: model.unreachableWorker(info) == nil
                            && messages.contains { $0.approval != nil && $0.approval?.decision == nil && drawn.looks[$0.id]?.showsButtons(shared: info.shared) == true })
                }
                if let topic, let pins = info?.pins, !pins.isEmpty {
                    PinnedPagesBar(
                        pins: pins, expanded: pinsOpen && pins.count > 1,
                        tap: {
                            if pins.count == 1 {
                                openPage = PageRef(pins[0])
                            } else {
                                withAnimation(.quietMotion) { pinsOpen.toggle() }
                            }
                        },
                        unpin: { pin in Task { await model.unpin(pin, topic: topic) } })
                }
            }
            .modifier(GivesWay(part: .titled, space: pickerSpace))
            .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).minY } action: { pickerSpace.title = $0 }
        }
        // The chat's width, which the bars below never change: the Progress line fits itself to it.
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { chatWidth = $0 }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: 0) {
                VStack(spacing: 0) {
                    if let voice = model.voiceMode, voice.topic != topic {
                        VoicePill(voice: voice).padding(.bottom, 8)
                    }
                    if let call = model.voiceCall, !model.callTalks(to: topic) {
                        VoiceCallPill(call: call).padding(.bottom, 8)
                    }
                    if let current = model.speaker.current, current.topic == topic, model.voiceMode == nil {
                        ListenBar(text: current.text)
                            .transition(.opacity)
                    }
                    if let plan = feed.plan { PlanBarLine(bar: plan, progress: feed.progress) }
                    if let topic, let cards = feed.cards { QueuedCardsView(topic: topic, queued: cards) }
                    // The cards are the queue; this line stays for a queue with none, such as one a restart dropped.
                    if let topic, feed.queued, feed.cards == nil, !running {
                        QueueBar(topic: topic)
                            .transition(.opacity)
                    }
                    if let info, starting {
                        StartBar(topic: info)
                            .transition(.opacity)
                    }
                    // At its usage limit: when it can work again; messages still send.
                    if limited {
                        UsageLimitBar(resetsMs: info?.limitResetsMs)
                            .transition(.opacity)
                    }
                    // Its subagents, whatever its state: background ones outlive a turn.
                    SubagentsBar(feed: feed)
                    // Working, and the agent's Progress while it has one, all done included.
                    if running {
                        WorkingBar(
                            working: running, progress: nil, width: chatWidth,
                            queued: feed.queued && feed.cards == nil ? topic : nil,
                            turn: { [feed] in TurnMark(feed.messages) },
                            turnStart: { [model] in model.state.turnStart(topic, seen: $0, started: $1) },
                            label: running ? "Working" : AgentState.starting.label,
                            background: running ? info?.background : nil,
                            started: running ? info?.turnStartedMs : nil
                        ) {
                            if (running) && model.voiceMode?.topic != topic && !model.callTalks(to: topic) {
                                ComposerModes(topic: topic, compact: true)
                            }
                        }
                            .transition(.opacity)
                    }
                }
                .modifier(GivesWay(part: .bars, space: pickerSpace))
                if let call = model.voiceCall, model.callTalks(to: topic) {
                    VoiceCallBar(call: call)
                        .transition(.opacity)
                } else if let voice = model.voiceMode, voice.topic == topic {
                    VoiceModeBar(voice: voice)
                        .transition(.opacity)
                } else if let ended = info?.ended {
                    // Its conversation can't continue: said before anything is written.
                    EndedComposerNote(note: ended) { confirmDelete = true }
                } else if let away {
                    UnreachableComposerNote(note: model.unreachableNote(away.name))
                } else if let note = info?.access.composerNote {
                    // A Viewer, or a sharer who cannot be reached: nothing to send.
                    SharedComposerNote(note: note)
                } else {
                    Composer(
                        topic: topic, replyTo: $replyTo, replyItem: $replyItem, facts: facts, running: running,
                        queues: feed.start?.view().queues == true, showsModes: !starting,
                        ruled: ruled)
                        .environment(\.pickerSpace, pickerSpace)
                }
            }
            .animation(.quietMotion, value: running)
            .animation(.quietMotion, value: starting)
            .animation(.quietMotion, value: limited)
            .animation(.quietMotion, value: feed.progress == nil)
            .animation(.quietMotion, value: model.speaker.current?.id)
            .animation(.quietMotion, value: model.voiceMode?.topic)
            .animation(.quietMotion, value: model.voiceCall == nil)
            .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).minY } action: { barsTop = $0 }
        }
            ,
            title: title, running: running, messages: messages)
    }

    private func decorated<V: View>(_ base: V, title: String, running: Bool, messages: [Message]) -> some View {
        base
        .sheet(item: $reading) { MessageReader(message: $0) }

        .fullScreenCover(item: $openPage) { PageViewer(page: $0, topic: topic).environment(model) }
        .onChange(of: info?.pins.count ?? 0) { _, count in
            if count < 2 { pinsOpen = false }
        }
        .sheet(isPresented: $photos) { ChatPhotos(items: chatMedia.filter(\.blob.isMedia)) }
        .environment(\.chatMedia, chatMedia)
        .environment(\.openReference) { reference, refs in
            Task { await model.openReference(reference, refs: refs, from: topic) }
        }
        .environment(\.openPluginPage) { plugin, page in model.push(.plugin(plugin: plugin, page: page)) }
        .environment(\.replyToProgressItem) { item in
            replyTo = nil
            replyItem = item
        }
        .onChange(of: replyTo?.id) { _, id in if id != nil { replyItem = nil } }
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { chatToolbar(title: title, running: running) }
        .modifier(ChatAlerts(
            topic: topic ?? "", title: title, stoppingMs: info?.stoppingMs, renaming: $renaming, stopNow: $stopNow,
            restartAsking: $restartAsking))
        .modifier(ChatDialogs(
            topic: topic, title: title, info: info,
            picturing: $picturing, inspecting: $inspecting, viewingChanges: $viewingChanges, facts: facts, running: running, choosingTeam: $choosingTeam,
            choosingManagers: $choosingManagers, addingToTeam: $addingToTeam,
            confirmStop: $confirmStop, confirmForceStop: $confirmForceStop, confirmDelete: $confirmDelete))
        .onAppear {
            #if DEBUG
            if let shown = ProcessInfo.processInfo.environment["MUX_OPEN_CHANGES"], shown == topic { viewingChanges = true }
            if let mode = ProcessInfo.processInfo.environment["MUX_CHAT_MODE"] { modeSetting = mode }
            #endif
            model.pruneMarkDrafts()
            model.markRead(topic)
            model.sendPresence()
        }
        .onDisappear(perform: closed)
        .environment(\.hidesToolCalls, !showToolCalls)
        .sensoryFeedback(.impact(weight: .light), trigger: messages.last?.id)
        .tint(Quiet.ink)
    }

    @ToolbarContentBuilder
    private func chatToolbar(title: String, running: Bool) -> some ToolbarContent {
            ToolbarItem(placement: .principal) {
                // The system bar keeps a title item it already shows, at the size it
                // first had: a new name, as after a rename, or a new width builds a new one.
                titleMenu(title)
            }
            ToolbarItem(placement: .topBarTrailing) {
                ChatMenu(
                    topic: topic, running: running, stopNow: stopNow, photos: $photos, refreshes: $refreshes,
                    finding: $finding, inspecting: $inspecting, renaming: $renaming, choosingManagers: $choosingManagers,
                    choosingTeam: $choosingTeam, addingToTeam: $addingToTeam, picturing: $picturing, confirmStop: $confirmStop,
                    confirmForceStop: $confirmForceStop, confirmDelete: $confirmDelete, restartAsking: $restartAsking)
            }
            }

    private func titleMenu(_ title: String) -> some View {
        ChatTitleMenu(
            topic: topic, mode: $modeSetting, changes: $viewingChanges, inspecting: $inspecting, choosingTeam: $choosingTeam
        ) {
            ChatTitle(topic: topic, title: title, width: ChatTitle.width(in: chatWidth), facts: facts)
        }
        .id("\(title) \(Int(chatWidth))")
    }

    /// The chat left the screen: its presence goes, and the tool calls opened in it are forgotten.
    private func closed() {
        model.sendPresence()
        model.toolDetails.clear(topic: topic)
    }

    /// The list's insets, with the bottom raised by whatever of the bars the list reaches under.
    private func clearing(_ insets: EdgeInsets) -> EdgeInsets {
        var insets = insets
        let reach = listBottom - barsTop
        if reach.isFinite { insets.bottom = max(insets.bottom, reach) }
        return insets
    }

    /// The chat's list and what it does as it changes.
    @ViewBuilder private func messagesList(_ items: [ChatItem], rows: [ChatRow], messages: [Message], found: [String]) -> some View {
            GeometryReader { geometry in
                ChatListView(
                    scroll: puller, items: items, insets: clearing(geometry.safeAreaInsets), render: { item in AnyView(cell(item)) },
                    native: native, actions: bubbleActions
                )
                .ignoresSafeArea()
            }
            .onGeometryChange(for: CGFloat.self) { $0.frame(in: .global).maxY } action: { listBottom = $0 }
            #if DEBUG
                // UI tests read how many frames showed a following chat away from its end;
                // only theirs (MUX_FRAME_PROBE): isim redraws the whole chat at each of its ticks.
                .overlay(alignment: .topLeading) {
                    if VendettaApp.testing && PerfProbe.on {
                        TimelineView(.periodic(from: .now, by: 0.25)) { _ in
                            Text(puller.probe.frames).font(.system(size: 2)).opacity(0.02)
                                .accessibilityIdentifier("chat-frames")
                        }
                    }
                }
            #endif
            .background { Quiet.paper.ignoresSafeArea() }
            .environment(\.chatScroll, puller)
            .onAppear {
                puller.follow()
                // Back at the end, the chat holds a page again: rows leave above what shows.
                puller.restedAtEnd = { [model] in
                    guard shown > Self.page, finding == nil, model.referenceTarget == nil else { return }
                    var transaction = Transaction()
                    transaction.disablesAnimations = true
                    withTransaction(transaction) { shown = 0 }
                }
                puller.prefetch = { ids in prefetch(ids) }
            }
            .onChange(of: model.referenceTarget?.id, initial: true) { _, _ in reveal() }
            .onChange(of: rows.isEmpty, initial: true) { _, empty in puller.holdsRows = !empty }
            // Read in a view of its own: the chat's body never redraws as the reader scrolls.
            .background { NearTop(scroll: puller) { loadOlder() } }
            .onChange(of: model.loadingOlder(topic)) { was, loading in
                guard was, !loading else { return }
                // A short page still at the top asks for the next.
                Task { @MainActor in
                    try? await Task.sleep(nanoseconds: 300_000_000)
                    if puller.nearTop { loadOlder() }
                }
            }
            .modifier(PullUpToRefresh(trigger: refreshes, tracker: puller) { await model.refreshAll() })
            .onChange(of: found) { _, found in
                // A new search starts at the newest match.
                match = max(0, found.count - 1)
                if let newest = found.last { showMatch(newest) }
            }
            .onChange(of: messages.last?.id) { previous, _ in
                // History fills in at the end already; a new newest message is followed while
                // the reader follows, or when this device sent it.
                if previous != nil, messages.last?.isHistory != true, Self.follows(messages.last, following: puller.following) {
                    puller.follow()
                }
                if model.isViewing(topic) { model.markRead(topic) }
            }
            .onChange(of: rows.last?.id) { previous, _ in
                // Scrolled up, the window keeps its top row as rows arrive below:
                // a new message, or a response of the running turn.
                guard previous != nil, !puller.following else { return }
                var transaction = Transaction()
                transaction.disablesAnimations = true
                withTransaction(transaction) { shown = window + 1 }
            }
            .overlay(alignment: .bottomTrailing) { JumpOverlay(scroll: puller, unread: feed.unread) }
    }

    /// The chat's entries: what shows above its rows, the rows, and what shows below them.
    func chatItems(_ drawn: ChatRows, away: WireTopicWorker?, starting: Bool, found: [String]) -> [ChatItem] {
        #if DEBUG
            PerfProbe.counts.bodies += 1
        #endif
        let messages = drawn.shown
        let rows = drawn.rows
        var items: [ChatItem] = []
        items.reserveCapacity(rows.count + 3)
        // Its history could not be read: said above what it has, never an empty chat.
        if let history = info?.history, !messages.isEmpty {
            items.append(ChatItem(id: "~history", look: .line("history \(history)")))
        }
        if model.hasOlder(topic) || drawn.earlier {
            // Earlier ones load as the reader reaches the top.
            items.append(ChatItem(id: "~older", look: .line("older \(model.loadingOlder(topic) || drawn.earlier)")))
        }
        if messages.isEmpty, let empty = emptyKind(away: away, starting: starting) {
            items.append(ChatItem(id: "~empty", look: .line(empty)))
        }
        // Approvals in a row share one panel.
        let places = Approvals.places(rows.map { row in
            if case .message(let message) = row { message.approval != nil } else { false }
        })
        let newest = messages.last?.id
        let running = info?.state == .running
        let collapsed = Set(model.collapsed)
        let current = found.indices.contains(match) ? found[match] : nil
        let speaking = model.speaker.current?.id
        let plan = feed.progress
        let readOnly = model.unreachableWorker(info) != nil
        for (index, row) in rows.enumerated() {
            let start = row.messages[0]
            var look = RowLook(row: Self.steady(row))
            if drawn.days[index] { look.day = start.date }
            let ids = row.messages.map(\.id)
            look.first = drawn.looks[start.id]?.first ?? true
            look.last = drawn.looks[start.id]?.last ?? true
            look.thread = drawn.threads[start.id]
            look.routine = drawn.routine[start.id]
            look.routineOpen = openRuns.contains(start.id)
            look.place = places[index]
            if let newest, ids.contains(newest) {
                look.latest = newest
                look.running = running
            }
            for message in row.messages {
                look.looks[message.id] = drawn.looks[message.id]
                if collapsed.contains(message.id) { look.collapsed.insert(message.id) }
                if let progress = message.progress, let plan, plan.id == progress.id {
                    for phase in progress.phases {
                        for item in phase.items where plan.item(item.id) != nil { look.replies.insert(item.id) }
                    }
                }
            }
            if let current, ids.contains(current) { look.match = current }
            if let highlighted, ids.contains(highlighted) { look.highlighted = highlighted }
            if let speaking, ids.contains(speaking) { look.speaking = speaking }
            look.shared = info?.shared
            look.readOnly = readOnly
            look.marked = Self.marked(row, drawn.interrupted)
            look.tools = Self.toolState(row, topic: topic, details: model.toolDetails)
            items.append(ChatItem(id: row.id, revision: Self.revision(row, look), look: .row(look)))
        }
        // This device ended the turn: said under its last message, until a newer one
        // or until the server marks that message itself.
        let lastMarked = messages.last.map { drawn.interrupted.contains($0.id) } ?? false
        if let topic, let at = model.interrupted[topic], !messages.contains(where: { $0.date > at }), !lastMarked {
            items.append(ChatItem(id: "~interrupted", look: .line("interrupted")))
        }
        return items
    }

    /// What an empty chat shows, by name; nil while its rows are on their way.
    private func emptyKind(away: WireTopicWorker?, starting: Bool) -> String? {
        if let history = info?.history { return "history \(history)" }
        if let topic, model.awaitingHistory.contains(topic) { return "loading history" }
        // Its start shows above the composer.
        if starting { return "starting" }
        if let info, model.shownState(info) == .starting { return "starting state" }
        // Before the first sync, an empty chat is one not loaded yet.
        if !model.isOnline && !model.synced { return "loading" }
        if let away, !model.hasOlder(topic) {
            return "away \(away.name) \(model.pairedWorker != nil) \(model.unreachableDirect)"
        }
        return "none \(info?.ended == nil)"
    }

    /// One entry of the chat's list, as its look says.
    @ViewBuilder func cell(_ item: ChatItem) -> some View {
        Group {
            switch item.look {
            case .row(let look): rowView(look).environment(\.chatRowID, look.row.id)
            case .line(let line): lineView(item.id, line)
            }
        }
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity)
    }

    @ViewBuilder private func lineView(_ id: String, _ line: String) -> some View {
        switch id {
        case "~history":
            if let info, let history = info.history {
                ChatHistoryRow(history: history) { model.retryHistory(info.id) }
            }
        case "~older":
            OlderRow(loading: line.hasSuffix("true"))
        case "~interrupted":
            InterruptedMark()
        default:
            emptyView(line)
        }
    }

    @ViewBuilder private func emptyView(_ kind: String) -> some View {
        if kind.hasPrefix("history"), let info, let history = info.history {
            ChatHistoryUnavailable(history: history) { model.retryHistory(info.id) }
                .padding(.top, 80)
        } else if kind == "loading history" {
            ProgressView("Loading history")
                .padding(.top, 120)
        } else if kind == "starting" {
            Color.clear.frame(height: 120)
        } else if kind == "starting state" {
            ProgressView(AgentState.starting.label)
                .padding(.top, 120)
        } else if kind == "loading" {
            ProgressView("Loading messages")
                .padding(.top, 120)
        } else if kind.hasPrefix("away"), let away = model.unreachableWorker(info) {
            ContentUnavailableView(
                "\(away.name) can't be reached", systemImage: "server.rack",
                description: model.pairedWorker != nil ? nil
                    : Text(model.unreachableDirect ? "Its messages show once the coordinator is back." : "Its messages show once it links again."))
                .padding(.top, 80)
        } else {
            ContentUnavailableView(
                "No messages yet", systemImage: "bubble.left.and.bubble.right",
                description: info?.ended == nil ? Text("Send a prompt to start.") : nil)
                .padding(.top, 80)
        }
    }

    /// A row, with a day header above it where the day changes.
    @ViewBuilder private func rowView(_ look: RowLook) -> some View {
        VStack(spacing: 2) {
            if let day = look.day { DayHeader(date: day) }
            switch look.row {
            case .message(let message):
                if let run = look.routine {
                    RoutineRunRow(
                        run: run, open: look.routineOpen, readOnly: look.readOnly,
                        toggle: { toggleRun(run.id) }, reading: { reading = $0 })
                } else {
                    messageRow(message, look, first: look.first)
                }
            }
            // Where an app interrupted the turn, kept with the chat for every device.
            if look.marked { InterruptedMark() }
        }
    }

    @ViewBuilder private func messageRow(_ message: Message, _ look: RowLook, first: Bool) -> some View {
        if let drawn = look.looks[message.id] { messageRow(message, drawn, look, first: first) }
    }

    private func messageRow(_ message: Message, _ drawn: MessageLook, _ look: RowLook, first: Bool) -> some View {
        MessageRow(
            message: message, look: drawn,
            latest: message.id == look.latest, running: message.id == look.latest && look.running,
            reply: { replyTo = $0 }, open: { reading = $0 },
            toggle: { toggleCollapsed(message.id) }, thread: look.thread, place: look.place,
            collapsed: look.collapsed.contains(message.id), shared: look.shared,
            readOnly: look.readOnly, speaking: look.speaking == message.id
        )
        .equatable()
        .padding(.top, first ? 8 : 0)
        .overlay {
            if look.match == message.id {
                RoundedRectangle(cornerRadius: 20, style: .continuous)
                    .strokeBorder(Color.app, lineWidth: 2)
                    .padding(.top, first ? 8 : 0)
                    .allowsHitTesting(false)
            }
        }
        .background {
            // The reply a reference opened, lit up for a moment.
            if look.highlighted == message.id {
                RoundedRectangle(cornerRadius: 20, style: .continuous)
                    .fill(Color.app.opacity(0.16))
                    .padding(.top, first ? 8 : 0)
                    .padding(-6)
                    .allowsHitTesting(false)
                    .transition(.opacity)
                    .accessibilityIdentifier("reference-highlight")
            }
        }
        .id(message.id)
    }

    /// A row UIKit draws (`ChatBubble`): one message shown plainly, not lit up by a search,
    /// a reference, or the speaker, with no question thread around it.
    func native(_ item: ChatItem) -> ChatBubble.Row? {
        guard case .row(let look) = item.look, case .message(let message) = look.row, look.match != message.id,
            look.highlighted != message.id, look.routine == nil, !look.marked, look.speaking != message.id, look.thread == nil,
            let drawn = look.looks[message.id]
        else { return nil }
        let sender = message.origin?.topic.flatMap { model.listing.topics[$0] != nil ? $0 : nil }
        return ChatBubble.Row(
            message: message, look: drawn, day: look.day,
            collapsed: look.collapsed.contains(message.id), active: message.id == look.latest && look.running,
            hidesToolCalls: !showToolCalls, dark: colorScheme == .dark, sender: sender, replies: look.replies, names: names(message))
    }

    /// What the rows UIKit draws do, as `MessageRow` does.
    /// The chats a plan's items link to, by their names here.
    private func names(_ message: Message) -> [String: String] {
        guard let progress = message.progress else { return [:] }
        var names: [String: String] = [:]
        for phase in progress.phases {
            for item in phase.items {
                if let topic = item.link?.topic { names[topic] = model.listing.displayName(topic) }
            }
        }
        return names
    }

    var bubbleActions: ChatBubble.Actions {
        ChatBubble.Actions(
            reply: { replyTo = $0 },
            read: { reading = $0 },
            toggle: { toggleCollapsed($0) },
            think: { [model, puller] id in
                puller.holdPlace()
                model.toggleCollapsed(id)
            },
            listen: { [model, showToolCalls] message in
                let text = model.state.spokenText(message, toolCalls: showToolCalls)
                if !model.speaker.speak(message, text: text, server: model.state.narrationText(message)) { model.toast = .init(text: "Nothing to read aloud") }
            },
            open: { [model, topic] url, refs in
                if let link = PageMarks.link(url) {
                    model.push(.plugin(plugin: link.plugin, page: link.page))
                    return true
                }
                if let target = Reference(url) {
                    Task { await model.openReference(target, refs: refs, from: topic) }
                    return true
                }
                return false
            },
            chat: { [model] topic in
                Haptics.select()
                model.push(.topic(topic))
            },
            replyItem: { item in
                replyTo = nil
                replyItem = item
            })
    }

    /// The entry a message shows in: its own row, or its folded run's.
    /// Scrolls to a search match; one inside a folded run opens the run first.
    func showMatch(_ id: String) {
        let drawn = feed.rows(options(rows: window)) { model.rows(topic, $0) }
        if let run = drawn.run(holding: id), !openRuns.contains(run) {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) { openRuns.insert(run) }
        }
        puller.scroll(to: rowId(for: id), center: true, animated: true)
    }

    func rowId(for message: String) -> String {
        let drawn = feed.rows(options(rows: window)) { model.rows(topic, $0) }
        if let run = drawn.run(holding: message) { return run }
        let rows = drawn.rows
        return rows.first { row in row.messages.contains { $0.id == message } }?.id ?? message
    }
}

extension ChatView {
    /// Rows render their text one at a time on this thread. The newest rows not ready
    /// yet render here first on every core, once per message until the chat's messages
    /// change; the rest render in the background, and as the reader scrolls to them
    /// (`prefetch`).
    func prerender(_ rows: [ChatRow]) {
        let pending = rows.flatMap(\.messages)
            .filter { !feed.prerendered.contains($0.id) }
        guard !pending.isEmpty else { return }
        // In the background, newest first: what shows first. Never on the main thread
        // while the chat draws, as a page of older rows arrives mid-scroll.
        Prerender.soon(pending.reversed())
        feed.prerendered.formUnion(pending.map(\.id))
    }

    /// The messages of entries about to show, rendered in the background.
    func prefetch(_ ids: [String]) {
        let wanted = Set(ids)
        let rows = feed.rows(options(rows: window)) { model.rows(topic, $0) }.rows
        let messages = rows.filter { wanted.contains($0.id) }.flatMap(\.messages)
        Prerender.soon(messages)
    }

    /// Messages matching the in-chat search, oldest first.
    func matches(in messages: [Message], runs: [String: RoutineRun] = [:]) -> [String] {
        guard let finding, finding.trimmingCharacters(in: .whitespaces).count >= 2 else { return [] }
        // A folded run's messages are searched in its place, in chat order.
        var ids: [String] = []
        for shown in messages {
            for message in runs[shown.id]?.messages ?? [shown] {
                let text: String = message.text + "\n" + (message.transcript ?? "")
                if text.range(of: finding, options: [.caseInsensitive, .diacriticInsensitive]) != nil { ids.append(message.id) }
            }
        }
        return ids
    }

    /// Shows the reply a reference link opened in this chat: held, even if
    /// older than the page shown, scrolled to the middle and lit up for a
    /// moment; with no reply to show, the chat's end.
    func reveal() {
        guard let target = model.referenceTarget, target.topic == topic else { return }
        model.reachedReference(target.id)
        guard let id = target.message, let index = messages.lastIndex(where: { $0.id == id }) else {
            puller.follow()
            return
        }
        // Rows from it to the end and a few above it for context.
        let needed = max(model.rowCount(topic, from: index - 3, options(rows: window)), Self.page)
        if needed > window {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) { shown = needed }
        }
        // A message folded in a routine run opens it first, drawn at the window the jump needs.
        if let run = model.state.run(holding: id, topic, options(rows: max(needed, window))) {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) { openRuns.insert(run) }
        }
        // Scrolled to once its row is in the list.
        puller.scroll(to: rowId(for: id), center: true, animated: false)
        Task { @MainActor in
            withAnimation(.easeIn(duration: 0.2)) { highlighted = id }
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            withAnimation(.easeOut(duration: 0.6)) { if highlighted == id { highlighted = nil } }
        }
    }

    /// Collapsing shrinks the content under the reader; keep the message in view.
    /// Opens or folds a routine run; where the reader is stays.
    func toggleRun(_ id: String) {
        Haptics.select()
        puller.holdPlace()
        withAnimation(.quietMotion) {
            if !openRuns.insert(id).inserted { openRuns.remove(id) }
        }
    }

    func toggleCollapsed(_ id: String) {
        let collapsing = !model.isCollapsed(id)
        puller.holdPlace()
        model.toggleCollapsed(id)
        guard collapsing else { return }
        Task { @MainActor in
            await Task.yield()
            puller.scroll(to: rowId(for: id), center: true, animated: true)
        }
    }

    /// More of the chat as the reader reaches its top: rows it holds past the
    /// window, else the chat's messages before the oldest held, asked of Vendetta.
    /// Laid out above what shows, they leave it where it is.
    func loadOlder() {
        let total = model.rowCount(topic, from: 0, options(rows: window))
        var transaction = Transaction()
        transaction.disablesAnimations = true
        if total > window {
            withTransaction(transaction) { shown = min(total, window + Self.page) }
            return
        }
        guard model.hasOlder(topic), !model.loadingOlder(topic) else { return }
        withTransaction(transaction) { shown = total + Self.page }
        model.loadOlder(topic)
    }
}
