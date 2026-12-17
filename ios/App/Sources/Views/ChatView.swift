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
    /// How many of the newest rows the chat holds, a folded run one of them; more
    /// as the reader reaches the top, a page again once they are back at the end.
    /// The list lays out only the rows that show, whatever it holds.
    @State private var shown = 0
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
    @AppStorage(ChatView.foldKey) private var foldSetting = false
    /// The agents' thinking in chats, on this device.
    @AppStorage(ChatView.thinkingKey) private var thinkingSetting = true
    /// The tool calls agents made, between their responses, on this device.
    @AppStorage(ChatView.toolCallsKey) private var toolCallsSetting = true
    private var foldResponses: Bool { foldSetting }
    private var showThinking: Bool { thinkingSetting }
    private var showToolCalls: Bool { toolCallsSetting }
    /// Folded runs opened in this chat.
    @State private var unfolded: Set<String> = []
    /// A pinned page open full screen.
    @State private var openPage: PageRef?
    /// The list of the chat's pinned pages, opened from its bar.
    @State private var pinsOpen = false
    /// The reply a reference link opened, highlighted for a moment.
    @State private var highlighted: String?
    static let foldKey = "foldResponses"
    static let thinkingKey = "showThinking"
    static let toolCallsKey = "showToolCalls"
    @Environment(\.dynamicTypeSize) private var typeSize

    /// This chat's part of the state: the chat redraws when it changes, not when any chat does.
    private var feed: ChatFeed { model.feed(topic) }
    private var info: Topic? { feed.topic }

    private var messages: [Message] { feed.messages }

    /// How this chat shows its newest `rows` rows. Searching shows every
    /// message, so each match can be scrolled to.
    private func options(rows: Int) -> RowsOptions {
        RowsOptions(
            rows: rows, showThinking: showThinking, showToolCalls: showToolCalls,
            foldResponses: foldResponses && finding == nil, running: info?.state == .running)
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
        // pages as one card, folded runs, and the running turn's status, which
        // shows in a bar above the composer, not in the list.
        let drawn = feed.rows(options(rows: window)) { model.rows(topic, $0) }
        let messages = drawn.shown
        let threads = drawn.threads
        let found = matches(in: messages)
        let rows = drawn.rows
        // The running turn's run: nothing the owner or a final reply said follows it.
        let working = drawn.working
        // Where an app interrupted a turn: under the last shown message at or before it.
        let interruptMarks = drawn.interrupted
        let lastMarked = messages.last.map { interruptMarks.contains($0.id) } ?? false
        let items = chatItems(drawn, away: away, starting: starting, found: found)
        let _ = prerender(rows)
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
                            puller.scroll(to: rowId(for: found[match]), center: true, animated: true)
                        },
                        done: { finding = nil })
                }
                ConnectionBanner()
                if let info, info.state == .approval {
                    ChatApprovalBanner(
                        info: info,
                        answerable: model.unreachableWorker(info) == nil
                            && messages.contains { $0.approval != nil && $0.approval?.decision == nil && $0.showsButtons(shared: info.shared) })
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
        }
        // The chat's width, which the bars below never change: the Progress line fits itself to it.
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { chatWidth = $0 }
        .safeAreaInset(edge: .bottom, spacing: 0) {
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
                // While the agent works, the working line counts what is queued.
                if let topic, feed.queued, !running {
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
                if running || feed.progress != nil {
                    WorkingBar(
                        working: running, progress: feed.progress, width: chatWidth,
                        queued: feed.queued && (running) ? topic : nil, turn: { feed.messages },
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
                        topic: topic, replyTo: $replyTo, replyItem: $replyItem, running: running,
                        queues: info?.startView()?.queues == true, showsModes: !running && !starting,
                        ruled: ruled)
                }
            }
            .animation(.quietMotion, value: running)
            .animation(.quietMotion, value: starting)
            .animation(.quietMotion, value: limited)
            .animation(.quietMotion, value: feed.progress == nil)
            .animation(.quietMotion, value: model.speaker.current?.id)
            .animation(.quietMotion, value: model.voiceMode?.topic)
            .animation(.quietMotion, value: model.voiceCall == nil)
        }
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
        .toolbar {
            ToolbarItem(placement: .principal) {
                // The system bar keeps a title item it already shows, at the size it
                // first had: a new name, as after a rename, or a new width builds a new one.
                ChatTitle(topic: topic, title: title, width: ChatTitle.width(in: chatWidth))
                    .id("\(title) \(Int(chatWidth))")
            }
            ToolbarItem(placement: .topBarTrailing) {
                ChatMenu(
                    topic: topic, running: running, stopNow: stopNow, photos: $photos, refreshes: $refreshes,
                    finding: $finding, inspecting: $inspecting, renaming: $renaming, choosingManagers: $choosingManagers,
                    choosingTeam: $choosingTeam, addingToTeam: $addingToTeam, picturing: $picturing, confirmStop: $confirmStop,
                    confirmForceStop: $confirmForceStop, confirmDelete: $confirmDelete, restartAsking: $restartAsking)
            }
        }
        .modifier(RenameAlert(topic: topic ?? "", title: title, isPresented: $renaming))
        .modifier(StopTicker(stoppingMs: info?.stoppingMs, now: $stopNow))
        .modifier(RestartConfirmation(topic: $restartAsking))
        .modifier(ChatDialogs(
            topic: topic, title: title, info: info,
            picturing: $picturing, inspecting: $inspecting, choosingTeam: $choosingTeam,
            choosingManagers: $choosingManagers, addingToTeam: $addingToTeam,
            confirmStop: $confirmStop, confirmForceStop: $confirmForceStop, confirmDelete: $confirmDelete))
        .onAppear {
            model.pruneMarkDrafts()
            model.markRead(topic)
            model.sendPresence()
        }
        .onDisappear { model.sendPresence() }
        .onChange(of: foldResponses) { _, _ in unfolded = [] }
        .environment(\.hidesToolCalls, !showToolCalls)
        .sensoryFeedback(.impact(weight: .light), trigger: messages.last?.id)
    }

    /// The chat's list and what it does as it changes.
    @ViewBuilder private func messagesList(_ items: [ChatItem], rows: [ChatRow], messages: [Message], found: [String]) -> some View {
            GeometryReader { geometry in
                ChatListView(
                    scroll: puller, items: items, insets: geometry.safeAreaInsets, render: { item in AnyView(cell(item)) },
                    native: native, actions: bubbleActions
                )
                .ignoresSafeArea()
            }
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
                if let newest = found.last { puller.scroll(to: rowId(for: newest), center: true, animated: true) }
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

    /// What a row of the chat draws from: an entry whose look is unchanged is never drawn again.
    struct RowLook: Equatable {
        var row: ChatRow
        /// The day it starts on, where the row before it ends on another.
        var day: Date?
        /// A message row starts or ends a run of one sender's messages.
        var first = false
        var last = false
        /// The chat's newest message, when the row holds it.
        var latest: String?
        /// The agent works: its newest message shows so.
        var running = false
        /// The messages the row's messages reply to, by replying message.
        var targets: [String: Message] = [:]
        var thread: QuestionThread?
        var place: GroupPlace = .none
        /// Its messages collapsed.
        var collapsed: Set<String> = []
        var shared: WireSharedFrom?
        var readOnly = false
        /// The search match shown among its messages.
        var match: String?
        /// Its message a reference link opened, lit up for a moment.
        var highlighted: String?
        /// A folded run, opened; the turn's run while it works.
        var open = false
        var active = false
        /// Where an app interrupted the turn.
        var marked = false
        /// Read aloud now.
        var speaking: String?
        /// Its plan's items still in the chat's current plan: they take a reply.
        var replies: Set<String> = []
    }

    /// A row as it draws: without what changes with every edit of its message and shows
    /// nothing, its revision, content keys, and when it was edited, so a streaming turn's
    /// earlier responses are not drawn again as each new one arrives.
    static func steady(_ row: ChatRow) -> ChatRow {
        switch row {
        case .message(let message): .message(steady(message))
        case .responses(let run): .responses(run.map(steady))
        }
    }

    static func steady(_ message: Message) -> Message {
        var message = message
        message.rev = nil
        message.same = nil
        if message.edited != nil { message.edited = 0 }
        return message
    }

    /// What a row's height depends on, as a number: its messages' revisions (before
    /// `steady` drops them) and what they and the row draw. Not what only lights it up,
    /// the search match or a highlight, nor the color scheme: those keep its height.
    static func revision(_ row: ChatRow, _ look: RowLook) -> UInt64 {
        var hasher = Hasher()
        hasher.combine(row.isFolded)
        for message in row.messages {
            hasher.combine(message.revision)
            layout(of: message, into: &hasher)
            hasher.combine(look.collapsed.contains(message.id))
            hasher.combine(message.progress == nil ? [] : look.replies.sorted())
            if let target = look.targets[message.id] {
                hasher.combine(target.id)
                hasher.combine(target.revision)
                layout(of: target, into: &hasher)
            } else {
                hasher.combine(0)
            }
        }
        hasher.combine(look.day)
        hasher.combine(look.first)
        hasher.combine(look.last)
        hasher.combine(look.latest != nil && look.running)
        if let thread = look.thread {
            hasher.combine(thread.ending)
            for message in thread.menus + thread.replies {
                hasher.combine(message.id)
                hasher.combine(message.revision)
                layout(of: message, into: &hasher)
            }
        } else {
            hasher.combine(0)
        }
        hasher.combine(look.place)
        hasher.combine(look.shared?.by)
        hasher.combine(look.shared?.state)
        hasher.combine(look.readOnly)
        hasher.combine(look.open)
        hasher.combine(look.active)
        hasher.combine(look.marked)
        hasher.combine(look.speaking != nil)
        return UInt64(bitPattern: Int64(hasher.finalize()))
    }

    /// What of a message changes the height it draws at: its text and parts, cards and
    /// their state, and the lines under it (delivery, receipt, buttons).
    private static func layout(of message: Message, into hasher: inout Hasher) {
        hasher.combine(message.from)
        hasher.combine(message.kind)
        hasher.combine(message.format)
        hasher.combine(message.text)
        hasher.combine(message.responses)
        hasher.combine(message.thinking)
        hasher.combine(message.isThinking)
        hasher.combine(message.step)
        hasher.combine(message.buttons)
        hasher.combine(message.replyPrompt)
        hasher.combine(message.replyTo)
        hasher.combine(message.blobs.count)
        for blob in message.blobs {
            hasher.combine(blob.id)
            hasher.combine(blob.mime)
            hasher.combine(blob.width)
            hasher.combine(blob.height)
        }
        hasher.combine(message.edited != nil)
        hasher.combine(message.delivery)
        hasher.combine(message.receipt)
        hasher.combine(message.cancellable)
        hasher.combine(message.error)
        hasher.combine(message.reason)
        hasher.combine(message.refusal)
        hasher.combine(message.history)
        hasher.combine(message.quiet)
        hasher.combine(message.transcript)
        hasher.combine(message.interrupted)
        if let progress = message.progress {
            hasher.combine(progress.rev)
            hasher.combine(progress.summary.done)
            hasher.combine(progress.summary.total)
            hasher.combine(progress.summary.blocked)
            hasher.combine(progress.phases.count)
            for phase in progress.phases {
                hasher.combine(phase.name)
                hasher.combine(phase.items.count)
                for item in phase.items {
                    hasher.combine(item.id)
                    hasher.combine(item.status)
                    hasher.combine(item.text)
                }
            }
        } else {
            hasher.combine(0)
        }
        if let update = message.progressUpdate {
            hasher.combine(update.plan)
            hasher.combine(update.done)
            hasher.combine(update.total)
            hasher.combine(update.changes.count)
            for change in update.changes {
                hasher.combine(change.kind)
                hasher.combine(change.item.id)
                hasher.combine(change.item.text)
            }
        } else {
            hasher.combine(0)
        }
        hasher.combine(message.progressItem?.text)
        hasher.combine(message.question?.prompt)
        hasher.combine(message.question?.options.count)
        hasher.combine(message.question?.actions.count)
        hasher.combine(message.question?.step)
        hasher.combine(message.question?.review)
        hasher.combine(message.answered?.cancelled)
        hasher.combine(message.answered?.items.count)
        if let approval = message.approval {
            hasher.combine(approval.tool)
            hasher.combine(approval.title)
            hasher.combine(approval.code)
            hasher.combine(approval.path)
            hasher.combine(approval.old)
            hasher.combine(approval.new)
            hasher.combine(approval.reason)
            hasher.combine(approval.decision)
        } else {
            hasher.combine(0)
        }
        if let secret = message.secret {
            hasher.combine(secret.request)
            hasher.combine(secret.reason)
            hasher.combine(secret.items?.count)
            hasher.combine(secret.save != nil)
            hasher.combine(secret.ask != nil)
            hasher.combine(secret.confirm != nil)
            // Its words as stored: asked again as the harnesses change, they may wrap anew.
            hasher.combine(message.secretWords.words)
        } else {
            hasher.combine(0)
        }
        hasher.combine(message.links)
        hasher.combine(message.refs?.count)
        hasher.combine(message.alert)
        hasher.combine(message.page)
        hasher.combine(message.timer != nil)
        hasher.combine(message.origin?.kind)
        hasher.combine(message.origin?.name)
        hasher.combine(message.origin?.topic)
        hasher.combine(message.marks?.count)
        hasher.combine(message.marked?.count)
        hasher.combine(message.spoken?.count)
        hasher.combine(message.pageMarks?.count)
        hasher.combine(message.mentions?.count)
        hasher.combine(message.note?.by.name)
        hasher.combine(message.note?.mentions.count)
        hasher.combine(message.isOwn)
        hasher.combine(message.offersSendAgain)
        hasher.combine(message.isStatus)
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
        let byId = Dictionary(messages.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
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
            if index == 0 || !Calendar.current.isDate(rows[index - 1].messages.last!.date, inSameDayAs: start.date) {
                look.day = start.date
            }
            let ids = row.messages.map(\.id)
            if case .message = row {
                look.first = index == 0 || !Self.sameRun(rows[index - 1], row)
                look.last = index == rows.count - 1 || !Self.sameRun(row, rows[index + 1])
                look.thread = drawn.threads[start.id]
                look.place = places[index]
            } else {
                look.open = unfolded.contains(row.id)
                look.active = index == drawn.working
            }
            if let newest, ids.contains(newest) {
                look.latest = newest
                look.running = running
            }
            for message in row.messages {
                if let reply = message.replyTo, let target = byId[reply] { look.targets[message.id] = target }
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
            case .row(let look): rowView(look)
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
                messageRow(message, look, first: look.first, last: look.last)
            case .responses(let run):
                let id = look.row.id
                FoldedResponses(run: run, active: look.active, open: look.open) {
                    puller.holdPlace()
                    withAnimation(.quietMotion) {
                        if unfolded.contains(id) { unfolded.remove(id) } else { unfolded.insert(id) }
                    }
                }
                .padding(.top, 8)
                if look.open {
                    ForEach(Array(run.enumerated()), id: \.element.id) { offset, message in
                        let last = offset == run.count - 1 || !Self.sameRun(message, run[offset + 1])
                        messageRow(message, look, first: false, last: last)
                    }
                }
            }
            // Where an app interrupted the turn, kept with the chat for every device.
            if look.marked { InterruptedMark() }
        }
    }

    private func messageRow(_ message: Message, _ look: RowLook, first: Bool, last: Bool) -> some View {
        MessageRow(
            message: message, target: look.targets[message.id],
            latest: message.id == look.latest, running: message.id == look.latest && look.running,
            lastInRun: last, reply: { replyTo = $0 }, open: { reading = $0 },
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
            look.highlighted != message.id, !look.marked, look.speaking != message.id, look.thread == nil
        else { return nil }
        let sender = message.origin?.topic.flatMap { model.listing.topics[$0] != nil ? $0 : nil }
        return ChatBubble.Row(
            message: message, quote: look.targets[message.id], day: look.day, first: look.first, last: look.last,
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
    func rowId(for message: String) -> String {
        let rows = feed.rows(options(rows: window)) { model.rows(topic, $0) }.rows
        return rows.first { row in row.messages.contains { $0.id == message } }?.id ?? message
    }
}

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
    @AppStorage(ChatView.foldKey) private var foldSetting = false
    private var info: Topic? { model.feed(topic).topic }

    var body: some View {
        Menu {
            let access = info?.access ?? ChatAccess(nil)
            // Its worker out of reach: read-only, its menu keeps what reads it, and the owner's mute and read marker.
            let away = model.unreachableWorker(info) != nil
            // A waiting update, which the ⋯ button counts, leads the menu with the same count.
            if let topic, let info, restartable(info), model.updateLine(info) != nil {
                restartButton(topic, update: true)
                Divider()
            }
            // Always first in an agent's chat, so it never moves; only a running turn can end.
            if let topic, access.drives, !away {
                Button { Task { await model.interrupt(topic: topic) } } label: {
                    Label("Interrupt", systemImage: "hand.raised")
                }
                .disabled(!running || model.interrupting.contains(topic))
            }
            if model.voiceModeOn && access.drives && !away {
                Button { model.startVoiceMode(topic: topic) } label: {
                    Label("Voice Mode", systemImage: "waveform")
                }
            }
            if !away {
                QuickActions(topic: topic, state: info?.state ?? .unknown)
            }
            Button { photos = true } label: { Label("Photos and Videos", systemImage: "photo.on.rectangle") }
            Button { refreshes += 1 } label: { Label("Refresh", systemImage: "arrow.clockwise") }
            Button { finding = "" } label: { Label("Search in Chat", systemImage: "magnifyingglass") }
            if topic != nil {
                Button { inspecting = true } label: { Label("Usage & Context", systemImage: "gauge.with.dots.needle.50percent") }
            }
            // Stored as folding, which Off here turns on.
            Toggle(isOn: Binding(get: { !foldSetting }, set: { foldSetting = !$0 })) {
                Label("Show In-Between Responses", systemImage: "rectangle.expand.vertical")
            }
            if topic == nil {
                Button { model.send(text: "/agents", topic: nil) } label: { Label("Agents", systemImage: "person.3") }
            }
            if let topic {
                Divider()
                // The Master is always first; a shared or read-only chat has none.
                if info?.master != true && access.manages && !away {
                    let action: ChatAction = model.pins.pinned(agent: topic) ? .unpin : .pin
                    Button { Task { await model.setPinned(topic: topic, action == .pin) } } label: {
                        Label(action.title, systemImage: action.symbol)
                    }
                    .accessibilityIdentifier(action == .pin ? "chat-pin" : "chat-unpin")
                }
                let muted = info?.muted == true
                Button { Task { await model.setMuted(topic: topic, !muted) } } label: {
                    Label(muted ? "Unmute" : "Mute", systemImage: muted ? "bell" : "bell.slash")
                }
                .disabled(model.muting.contains(topic))
                .accessibilityIdentifier(muted ? "chat-unmute" : "chat-mute")
                if away {
                    if model.hasUnread(chats: [topic]) {
                        Button { model.markRead(chats: [topic]) } label: {
                            Label(ChatAction.read.title, systemImage: ChatAction.read.symbol)
                        }
                        .accessibilityIdentifier("chat-read")
                    }
                } else {
                    PluginMenuItems(topic: topic, live: (info?.state ?? .unknown) != .exited)
                }
            }
            if let topic, access.manages, !away {
                // Auto-delete never removes the Master, so it is never kept.
                if let info, !info.master {
                    Button { Task { await model.setKept(topic: topic, !info.kept) } } label: {
                        Label(info.kept ? "Don’t Keep" : "Keep", systemImage: info.kept ? "bookmark.slash" : "bookmark")
                    }
                    .disabled(model.keeping.contains(topic))
                    .accessibilityIdentifier(info.kept ? "chat-unkeep" : "chat-keep")
                }
                // An ephemeral chat goes once idle; keeping it ends that, and back.
                if let info, !info.master, info.declared == nil {
                    let action: ChatAction = info.ephemeral ? .notEphemeral : .ephemeral
                    Button { Task { await model.setEphemeral(topic: topic, !info.ephemeral) } } label: {
                        Label(action.title, systemImage: action.symbol)
                    }
                    .disabled(model.keeping.contains(topic))
                    .accessibilityIdentifier(info.ephemeral ? "chat-not-ephemeral" : "chat-ephemeral")
                }
                // A declared agent is named in its file.
                if info?.master != true && info?.declared == nil {
                    Button { renaming = true } label: { Label("Rename…", systemImage: "pencil") }
                }
                if let info, !info.master, info.declared == nil {
                    Button { choosingManagers = true } label: {
                        Label(ChatAction.managers.title, systemImage: ChatAction.managers.symbol)
                    }
                    .accessibilityIdentifier("chat-managers")
                }
                // A manager's team may still hold unread chats while its own is open.
                if model.hasUnread(chats: [topic]) {
                    Button { model.markRead(chats: [topic]) } label: {
                        Label(ChatAction.read.title, systemImage: ChatAction.read.symbol)
                    }
                    .accessibilityIdentifier("chat-read")
                }
                if let info, info.manager, !info.master {
                    Button { choosingTeam = true } label: {
                        Label(ChatAction.teamChoices.title, systemImage: ChatAction.teamChoices.symbol)
                    }
                    .accessibilityIdentifier("chat-team-choices")
                    Button { addingToTeam = true } label: {
                        Label("New Agent in Team…", systemImage: "person.badge.plus")
                    }
                    .accessibilityIdentifier("chat-new-in-team")
                }
                Button { picturing = true } label: { Label("Change Picture…", systemImage: "face.smiling") }
                if let declared = info?.declared, declared.startable {
                    Button {
                        Task { await model.startDeclared(folder: declared.folder, id: declared.id) }
                    } label: {
                        Label(ChatAction.start.title, systemImage: ChatAction.start.symbol)
                    }
                    .accessibilityIdentifier("chat-start-declared")
                }
                // Restart: it stops and resumes its conversation on the newest build.
                if let info, restartable(info), model.updateLine(info) == nil {
                    restartButton(topic, update: false)
                }
                if model.unreachableWorker(info) == nil, info?.state != .exited || info?.declared == nil {
                    let control = stopControl(info, now: stopNow)
                    if control.phase == "stop" {
                        Button(role: .destructive) { confirmStop = true } label: {
                            info?.declared != nil
                                ? Label("Pause agent", systemImage: "pause.circle") : Label("Stop agent", systemImage: "stop.circle")
                        }
                    } else {
                        // Stopping counts, then Force stop, which asks first.
                        Button(role: control.destructive ? .destructive : nil) { confirmForceStop = true } label: {
                            Label(control.label, systemImage: StopControlSymbol.of(control))
                        }
                        .disabled(control.action == nil)
                        .accessibilityIdentifier("chat-force-stop")
                    }
                }
                Button(role: .destructive) { confirmDelete = true } label: {
                    Label("Delete agent and chat…", systemImage: "trash")
                }
            }
        } label: {
            let updateBadge = info.map { restartable($0) && model.updateLine($0) != nil } ?? false
            ZStack(alignment: .topTrailing) {
                Image(systemName: "ellipsis.circle")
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
        .accessibilityIdentifier("chat-actions")
    }
}

extension ChatMenu {
    /// Whether this chat's agent can restart from its menu: live, not starting, managed, in reach.
    private func restartable(_ info: Topic) -> Bool {
        info.state != .exited && !info.starting && info.access.manages && model.unreachableWorker(info) == nil
    }

    /// Restart, or with `update` the waiting update's restart, its icon the ⋯ button's "1":
    /// a menu item draws no badge of its own.
    private func restartButton(_ topic: String, update: Bool) -> some View {
        Button { requestRestart(topic, asking: $restartAsking, model: model) } label: {
            Label(update ? "Restart · Update Available" : ChatAction.restart.title, systemImage: update ? "1.circle.fill" : ChatAction.restart.symbol)
        }
        .disabled(model.restarting.contains(topic))
        .accessibilityIdentifier("chat-restart")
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

    /// The change on its way to the chat, worded as its row's mark where the kit words it.
    private func busy(_ topic: String) -> String? {
        let words = RowLook.words
        if model.stopping.contains(topic) || info?.stoppingMs != nil { return words.stopping }
        if model.forceStopping.contains(topic) { return words.forceStopping }
        if model.restarting.contains(topic) { return words.restarting }
        if model.interrupting.contains(topic) { return words.interrupting }
        if model.renaming.contains(topic) { return words.renaming }
        if model.muting.contains(topic) { return words.muting(muted: info?.muted == true) }
        if model.keeping.contains(topic) { return words.keeping(kept: info?.kept == true) }
        return nil
    }

    /// The chat's avatar as its row draws it (state ring, harness chip, dimmed while muted),
    /// its name, and its host; below, its state, and a manager's team by state.
    @ViewBuilder
    private func chatTitle(_ title: String) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                if let info {
                    AgentMark(
                        topic: info, state: avatarState(info), symbol: masterSymbol, size: 26, bare: false,
                        badges: AvatarBadges(provider: provider(info), muted: info.muted))
                }
                Text(title).font(.headline).lineLimit(1).minimumScaleFactor(0.7)
                if let info {
                    if typeSize.isAccessibilitySize { ManagerLink(topic: info) }
                    ReloadMark(topic: info)
                    DeclaredMark(declared: info.declared, state: false)
                    // Beside the name only at accessibility sizes, which have no line below.
                    if typeSize.isAccessibilitySize { SharedMark(shared: info.shared) }
                }
                if let topic, let busy = busy(topic) {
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
        return HStack(spacing: 4) {
            // A new agent's start stands in for its state, worded and toned as the start bar.
            if model.unreachableWorker(info) != nil {
                // Out of reach: its last state is no longer known.
                if label { Text("Unreachable").accessibilityIdentifier("chat-unreachable") }
            } else if let start = info.startView() {
                StartMark(view: start, size: 8)
                if label { Text(start.title).foregroundStyle(start.tone == .quiet ? Quiet.muted : start.tone.ink) }
            } else if !quiet {
                StateGlyph(state: state, size: 8)
                    .accessibilityHidden(label)
                if label { Text(word) }
            }
            if !team.isEmpty {
                if !quiet || info.starting { Text("·") }
                GlyphCounts(counts: team).accessibilityIdentifier("chat-team-counts")
            }
            // A sub-manager names its own manager here too.
            if !info.managers.isEmpty { ManagerLink(topic: info, separated: true) }
            if let sandbox = info.sandbox, sandbox.dimmed {
                Text("·")
                SandboxMark(sandbox: sandbox, name: false)
            }
            if let shared = info.shared {
                Text("·")
                Text(shared.stateNote == nil ? shared.label : "\(shared.by) · not reachable")
                    .accessibilityLabel(shared.accessibilityLabel)
                    .accessibilityIdentifier("chat-shared-by")
            } else if let line = sharedWith(info.shares) {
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
        }
        .font(.caption)
        .foregroundStyle(Quiet.muted)
        .lineLimit(1)
        .contentTransition(.opacity)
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

extension ChatView {
    /// Rows render their text one at a time on this thread. The newest rows not ready
    /// yet render here first on every core, once per message until the chat's messages
    /// change; the rest render in the background, and as the reader scrolls to them
    /// (`prefetch`). A folded run draws its messages only once opened.
    func prerender(_ rows: [ChatRow]) {
        let pending = rows.flatMap { $0.isFolded && !unfolded.contains($0.id) ? [] : $0.messages }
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
        let messages = rows.filter { wanted.contains($0.id) && !($0.isFolded && !unfolded.contains($0.id)) }.flatMap(\.messages)
        Prerender.soon(messages)
    }

    /// Messages matching the in-chat search, oldest first.
    func matches(in messages: [Message]) -> [String] {
        guard let finding, finding.trimmingCharacters(in: .whitespaces).count >= 2 else { return [] }
        return messages.filter {
            ($0.text + "\n" + ($0.transcript ?? "")).range(of: finding, options: [.caseInsensitive, .diacriticInsensitive]) != nil
        }
        .map(\.id)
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
        // Scrolled to once its row is in the list.
        puller.scroll(to: rowId(for: id), center: true, animated: false)
        Task { @MainActor in
            withAnimation(.easeIn(duration: 0.2)) { highlighted = id }
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            withAnimation(.easeOut(duration: 0.6)) { if highlighted == id { highlighted = nil } }
        }
    }

    /// Collapsing shrinks the content under the reader; keep the message in view.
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
    /// A folded run stands alone.
    static func sameRun(_ a: ChatRow, _ b: ChatRow) -> Bool {
        guard case .message(let a) = a, case .message(let b) = b else { return false }
        return sameRun(a, b)
    }

    /// Consecutive messages from one sender, a few minutes apart, on one day.
    static func sameRun(_ a: Message, _ b: Message) -> Bool {
        // A prompt someone else sent starts its own run, apart from the owner's;
        // a note is apart from both, and from notes by someone else.
        a.from == b.from && a.origin == b.origin && a.note?.by == b.note?.by && abs(b.ts - a.ts) < 5 * 60 * 1000
            && Calendar.current.isDate(a.date, inSameDayAs: b.date)
            && a.format != .progress && b.format != .progress
    }
}

/// A run of in-between responses as one row. While the turn works, it shows
/// the newest line; tapping opens or folds the run.
struct FoldedResponses: View {
    var run: [Message]
    var active: Bool
    var open: Bool
    var toggle: () -> Void

    var body: some View {
        let line = active ? run.last?.latestLine ?? "" : ""
        Button {
            Haptics.select()
            toggle()
        } label: {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        if active { StateGlyph(state: .running, size: 8) }
                        Text(run.count == 1 ? "1 in-between response" : "\(run.count) in-between responses")
                            .font(Quiet.Fonts.kicker)
                            .foregroundStyle(active ? Quiet.ink2 : Quiet.muted)
                    }
                    // A tool call shows as one, with its icon, never as its line's mark.
                    if !open, let call = ToolCalls.parse(line) {
                        ToolCallLine(name: call.name, detail: call.detail)
                    } else if !open, !line.isEmpty {
                        Text(line)
                            .font(.footnote)
                            .foregroundStyle(Quiet.muted)
                            .lineLimit(2)
                            .contentTransition(.opacity)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.down")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(Quiet.muted)
                    .rotationEffect(.degrees(open ? 180 : 0))
            }
            .turnRule()
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityLabel(
            "\(run.count) in-between \(run.count == 1 ? "response" : "responses")\(line.isEmpty ? "" : ", working: \(line)")")
        .accessibilityHint(open ? "Folds them" : "Shows them")
        .accessibilityIdentifier("folded-responses")
    }
}

struct DayHeader: View {
    var date: Date

    var body: some View {
        Text(date, format: .dateTime.weekday(.wide).day().month())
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
private struct OlderRow: View {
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
private struct ChatHistoryUnavailable: View {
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
private struct ChatHistoryRow: View {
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
private struct JumpOverlay: View {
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
private struct NearTop: View {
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

/// Approvals are human-only and happen in the provider terminal.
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
                : "Review it in the agent's terminal. The app never approves provider dialogs.")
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

/// The line above the composer while the agent is at its provider's usage
/// limit: "Usage limit · Resets in 2h 10m" in the limit's tone, counting down
/// each minute.
struct UsageLimitBar: View {
    var resetsMs: Int64?

    var body: some View {
        TimelineView(.everyMinute) { context in
            HStack(spacing: 8) {
                StateGlyph(state: .limited, size: 9)
                    .accessibilityHidden(true)
                Text(VendettaKit.limitedLine(resetsMs, now: context.date))
                    .font(Quiet.Fonts.rowSecondary.monospacedDigit())
                    .foregroundStyle(Quiet.limit)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
        }
        .background(Quiet.paper)
        .overlay(alignment: .top) { Hairline() }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("limit-bar")
    }
}

/// Above the composer while its agent runs an older build of its harness:
/// "Claude 2.1.330 · update available" in quiet text, and Restart.
struct UpdateBar: View {
    @Environment(AppModel.self) private var model
    var text: String
    var canRestart: Bool
    var restarting: Bool
    var restart: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "arrow.up.circle")
                .font(Quiet.Fonts.rowSecondary)
                .foregroundStyle(Quiet.faint)
                .accessibilityHidden(true)
            Text(text)
                .font(Quiet.Fonts.rowSecondary)
                .foregroundStyle(Quiet.muted)
                .lineLimit(1)
                .accessibilityIdentifier("update-text")
            Spacer(minLength: 0)
            if canRestart {
                if restarting {
                    Spinner(color: Quiet.muted, lineWidth: 1.5).frame(width: 13, height: 13)
                        .accessibilityLabel("Restarting")
                } else {
                    Button("Restart", action: restart)
                        .font(Quiet.Fonts.rowSecondary.weight(.semibold))
                        .foregroundStyle(Color.app)
                        .accessibilityIdentifier("update-restart")
                }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(Quiet.paper)
        .overlay(alignment: .top) { Hairline() }
        // The harness's name comes with the history.
        .task { if model.history.isEmpty { await model.refreshHistory() } }
    }
}

/// The line above the composer: while the agent works, `Working` and how
/// long the turn has taken; while it has a Progress, its counts and the item
/// in progress, opening to every item by phase. What is queued and the
/// accessory sit on the right. The choice to open it is remembered.
struct WorkingBar<Accessory: View>: View {
    /// The agent works, or its conversation resumes: the dot, the label, and the time.
    var working = true
    /// The agent's Progress, while it has one.
    var progress: WireProgress?
    /// The width the bar spans, its padding included; 0 before it is known.
    var width: CGFloat = 0
    /// The chat whose queue the line counts, when anything is queued.
    var queued: String? = nil
    /// The chat's messages, read as the elapsed time is drawn: the owner's prompt starts the turn.
    var turn: () -> [Message] = { [] }
    /// What the line says while working: "Starting…" while a conversation resumes.
    var label = "Working"
    /// Running only for background work its ended turn left: the line says so,
    /// with the worker's time since the turn ended, never a turn's timer.
    var background: WireTopicBackground? = nil
    /// When the running turn began, by the worker: the elapsed time counts
    /// from it, the same on every open, reconnect, and device.
    var started: Int64? = nil
    /// Shown on the right of the line, such as the composer's modes.
    @ViewBuilder var accessory: Accessory
    @AppStorage("progressExpanded") private var expanded = false
    /// When this device first saw the turn running, the bar appearing with it.
    @State private var seen = Date()
    @State private var queueOpen = false
    /// What the accessory, the queue count, and the lead (working, time, or
    /// the word) take of the bar: none depends on the item's text, so
    /// measuring them never feeds back into how much text shows.
    @State private var aside: CGFloat = 0
    @State private var queueWidth: CGFloat = 0
    @State private var lead: CGFloat = 0

    /// What the summary has: the bar less the accessory, the queue count, the lead, and the chevron.
    private var summaryRoom: CGFloat? {
        guard width > 0 else { return nil }
        let whole = width - 28
        let others = (aside > 0 ? aside + 8 : 0) + (queued != nil ? queueWidth + 8 : 0)
        return max(0, whole - others - lead - 6 - 6 - chevron)
    }
    @ScaledMetric(relativeTo: .caption2) private var chevron: CGFloat = 12

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                line.frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 0) { accessory }
                    .fixedSize()
                    .modifier(MeasureWidthWhen(active: progress != nil, width: $aside))
            }
            if expanded, let progress {
                ScrollView {
                    ProgressList(progress: progress)
                        .padding(.top, 2)
                }
                .frame(maxHeight: 300)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.bottom, 8)
                .transition(.opacity)
                .accessibilityIdentifier("progress-list")
            }
        }
        // One quiet line on the message box, part of it: no rules around it.
        .padding(.horizontal, 14)
        .background(Quiet.paper)
        .sheet(isPresented: $queueOpen) {
            if let queued { QueueSheet(topic: queued) }
        }
    }

    private var line: some View {
        HStack(spacing: 8) {
            Button {
                Haptics.select()
                withAnimation(.quietMotion) { expanded.toggle() }
            } label: {
                HStack(spacing: 6) {
                    HStack(spacing: 6) {
                        if working {
                            StateGlyph(state: .running, size: 8)
                            if let background {
                                // Its jobs and how long since its turn ended, by the worker: the same on every open.
                                TimelineView(.periodic(from: .now, by: 15)) { context in
                                    Text(backgroundLine(background, now: context.date))
                                        .font(.subheadline.weight(.medium)).foregroundStyle(Quiet.ink)
                                        .fixedSize()
                                }
                                .accessibilityIdentifier("working-background")
                            } else {
                                // The words never break; the item gives way first.
                                Text(label).font(.subheadline.weight(.medium)).foregroundStyle(Quiet.ink)
                                    .fixedSize()
                                separator
                                // How long the turn has taken, each second.
                                TimelineView(.periodic(from: .now, by: 1)) { context in
                                    Text(Elapsed.text(context.date.timeIntervalSince(Elapsed.turnStart(turn(), seen: seen, started: started))))
                                        .font(Quiet.Fonts.time).monospacedDigit().foregroundStyle(Quiet.muted)
                                        .fixedSize()
                                }
                                .accessibilityIdentifier("working-elapsed")
                            }
                            if progress != nil { separator }
                        } else if progress != nil {
                            Text("Progress").font(.subheadline.weight(.medium)).foregroundStyle(Quiet.ink)
                                .fixedSize()
                        }
                    }
                    .fixedSize()
                    .modifier(MeasureWidthWhen(active: progress != nil, width: $lead))
                    if let progress {
                        // What the label leaves beside its lead and the chevron, measured.
                        ProgressSummaryLine(progress: progress, room: summaryRoom)
                    }
                    if progress != nil {
                        Image(systemName: expanded ? "chevron.down" : "chevron.up")
                            .font(.caption2.weight(.semibold)).foregroundStyle(Quiet.faint)
                            .frame(width: chevron)
                    }
                }
                // Its words and a little room above and below: the 44 points a tap needs.
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(progress == nil)
            .accessibilityHint(progress == nil ? "" : expanded ? "Hides the Progress" : "Shows the Progress")
            .accessibilityIdentifier("working-bar")
            if let queued {
                // Its own tap: it opens the queue, as the queue's line does.
                Button {
                    Haptics.select()
                    queueOpen = true
                } label: {
                    if progress != nil {
                        QueueCount(topic: queued, short: true)
                    } else {
                        // The words when they fit beside the lead, else the symbol and number:
                        // a long summary must never widen the line past the screen.
                        ViewThatFits(in: .horizontal) {
                            QueueCount(topic: queued)
                            QueueCount(topic: queued, short: true)
                        }
                    }
                }
                // Offered the line less the lead first, so the words show whenever they fit.
                .layoutPriority(1)
                .modifier(MeasureWidthWhen(active: progress != nil, width: $queueWidth))
                .buttonStyle(.plain)
                .accessibilityIdentifier("queue-bar")
            }
        }
    }

    private var separator: some View {
        Text("·").font(Quiet.Fonts.time).foregroundStyle(Quiet.faint)
    }
}

private struct MeasureWidthWhen: ViewModifier {
    var active: Bool
    @Binding var width: CGFloat

    func body(content: Content) -> some View {
        if active {
            content.onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        } else {
            content
        }
    }
}

/// The response being read aloud, as a compact player: what it reads, where
/// it is, and the controls to scrub, skip, pause, change speed, or stop.
struct ListenBar: View {
    @Environment(AppModel.self) private var model
    let text: String
    @State private var scrubbing: Double?

    var body: some View {
        let speaker = model.speaker
        VStack(spacing: 10) {
            HStack(spacing: 10) {
                Image(systemName: "waveform")
                    .font(.headline)
                    .foregroundStyle(Color.onApp)
                    .frame(width: 34, height: 34)
                    .background(Color.app.gradient, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                    .symbolEffect(.variableColor.iterative, isActive: !speaker.paused && !speaker.loading)
                VStack(alignment: .leading, spacing: 1) {
                    Text(speaker.loading ? "Preparing the voice…" : "Reading aloud").font(.subheadline.weight(.semibold))
                    Text(text).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 0)
                Button {
                    Haptics.select()
                    speaker.stop()
                } label: {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(.secondary)
                        .frame(width: 30, height: 30)
                        .background(Color(uiColor: .tertiarySystemFill), in: Circle())
                }
                .frame(minWidth: 44, minHeight: 44)
                .accessibilityLabel("Stop")
            }
            if speaker.seekable, let duration = speaker.duration {
                VStack(spacing: 2) {
                    Slider(
                        value: Binding(
                            get: { scrubbing ?? speaker.progress },
                            set: { scrubbing = $0 }),
                        in: 0...1,
                        onEditingChanged: { editing in
                            if !editing, let fraction = scrubbing {
                                speaker.seek(to: fraction)
                                scrubbing = nil
                            }
                        })
                    HStack {
                        Text(Self.time((scrubbing ?? speaker.progress) * duration))
                        Spacer()
                        Text("-" + Self.time(duration * (1 - (scrubbing ?? speaker.progress))))
                    }
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.secondary)
                }
            } else {
                ProgressView(value: speaker.loading ? nil : speaker.progress)
                    .tint(.app)
            }
            HStack(spacing: 28) {
                Button { speaker.seekable ? speaker.skip(-15) : speaker.replay() } label: {
                    Image(systemName: speaker.seekable ? "gobackward.15" : "backward.end.fill").font(.title3)
                }
                .accessibilityLabel(speaker.seekable ? "Back 15 seconds" : "From the start")
                Button {
                    Haptics.select()
                    speaker.togglePause()
                } label: {
                    Image(systemName: speaker.paused ? "play.fill" : "pause.fill")
                        .font(.title2)
                        .foregroundStyle(Color.onApp)
                        .frame(width: 52, height: 52)
                        .background(Color.app.gradient, in: Circle())
                        .contentTransition(.symbolEffect(.replace))
                }
                .disabled(speaker.loading)
                .accessibilityLabel(speaker.paused ? "Play" : "Pause")
                Button { speaker.skip(15) } label: {
                    Image(systemName: "goforward.15").font(.title3)
                }
                .disabled(!speaker.seekable)
                .accessibilityLabel("Forward 15 seconds")
            }
            .frame(maxWidth: .infinity)
            .overlay(alignment: .trailing) {
                Button { speaker.cycleRate() } label: {
                    Text(String(format: "%g×", speaker.rate))
                        .font(.caption.weight(.bold).monospacedDigit())
                        .padding(.horizontal, 9)
                        .padding(.vertical, 5)
                        .background(Color(uiColor: .tertiarySystemFill), in: Capsule())
                }
                .frame(minWidth: 44, minHeight: 44)
                .accessibilityLabel("Speed \(String(format: "%g", speaker.rate)) times")
            }
            .buttonStyle(.plain)
            .foregroundStyle(.primary)
        }
        .padding(14)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 22, style: .continuous))
        .shadow(color: .black.opacity(0.12), radius: 14, y: 4)
        .padding(.horizontal, 10)
        .padding(.bottom, 8)
        .accessibilityIdentifier("listen-bar")
    }

    static func time(_ seconds: TimeInterval) -> String {
        let total = Int(max(0, seconds).rounded())
        return String(format: "%d:%02d", total / 60, total % 60)
    }
}

/// Talking with the agent instead of typing: an orb that follows your voice,
/// what is happening now, and controls to pause or leave.
struct VoiceModeBar: View {
    @Environment(AppModel.self) private var model
    let voice: VoiceMode
    /// Shows whom voice mode talks to, for the panel outside that chat.
    var showsChat = false
    @State private var drag: CGFloat = 0

    var body: some View {
        VStack(spacing: 14) {
            Capsule().fill(Color.secondary.opacity(0.4)).frame(width: 36, height: 5)
                .accessibilityHidden(true)
            if showsChat {
                Text(model.listing.displayName(voice.topic)).font(.subheadline.weight(.semibold))
                    .foregroundStyle(.secondary)
            }
            ZStack {
                Circle()
                    .fill(color.opacity(0.18))
                    .frame(width: 112, height: 112)
                    .scaleEffect(voice.phase == .listening ? 1 + CGFloat(voice.level) * 0.35 : 1)
                    .animation(.easeOut(duration: 0.12), value: voice.level)
                Circle().fill(color.gradient).frame(width: 76, height: 76)
                Image(systemName: symbol).font(.system(size: 30, weight: .semibold)).foregroundStyle(.white)
                    .contentTransition(.symbolEffect(.replace))
            }
            .accessibilityElement()
            .accessibilityLabel(status)
            .accessibilityIdentifier("voice-orb")
            Text(status).font(.headline)
            Text(hint).font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            if voice.phase == .listening {
                Button {
                    voice.sendNow()
                } label: {
                    Label("Send Now", systemImage: "arrow.up.circle.fill")
                }
                .buttonStyle(.borderedProminent)
                .accessibilityIdentifier("voice-send")
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 8)
        .padding(.bottom, 18)
        .overlay(alignment: .topTrailing) {
            Button {
                Haptics.select()
                model.endVoiceMode()
            } label: {
                Image(systemName: "xmark")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(.secondary)
                    .frame(width: 32, height: 32)
                    .background(Color(uiColor: .tertiarySystemFill), in: Circle())
            }
            .frame(minWidth: 44, minHeight: 44)
            .padding(10)
            .accessibilityLabel("End Voice Mode")
            .accessibilityIdentifier("voice-end")
        }
        .background(.bar)
        .overlay(alignment: .top) { Divider() }
        .offset(y: max(0, drag))
        // Swiping the panel down ends voice mode.
        .gesture(
            DragGesture(minimumDistance: 10)
                .onChanged { drag = $0.translation.height }
                .onEnded { value in
                    if value.translation.height > 90 || value.predictedEndTranslation.height > 220 {
                        Haptics.select()
                        model.endVoiceMode()
                    }
                    withAnimation(.snappy) { drag = 0 }
                })
        .animation(.snappy, value: voice.phase)
        .accessibilityAction(named: "End Voice Mode") { model.endVoiceMode() }
    }

    private var color: Color {
        switch voice.phase {
        case .listening: return voice.heard ? .red : .app
        case .speaking: return .green
        case .needsScreen: return .orange
        default: return .gray
        }
    }

    private var symbol: String {
        switch voice.phase {
        case .listening: return "mic.fill"
        case .sending, .waiting: return "ellipsis"
        case .speaking: return "speaker.wave.2.fill"
        case .paused, .muted: return "mic.slash.fill"
        case .needsScreen: return "hand.raised.fill"
        }
    }

    private var status: String {
        switch voice.phase {
        case .listening: return voice.heard ? "Listening…" : "Speak now"
        case .sending: return "Sending"
        case .waiting: return "The agent is working"
        case .speaking: return "The agent is speaking"
        case .paused: return "Paused"
        case .muted: return "Muted"
        case .needsScreen: return "The agent needs you on screen"
        }
    }

    private var hint: String {
        switch voice.phase {
        case .listening:
            return voice.heard ? "Pause when you're done; it sends by itself." : "Start talking."
        case .speaking: return "Swipe down or tap ✕ to stop."
        case .paused: return "Allow the microphone to talk."
        case .muted: return "Unmute to talk."
        case .needsScreen: return "Answer on screen."
        case .sending, .waiting: return "Its reply will be read aloud."
        }
    }
}

/// Messages waiting for the end of the agent's turn: one line that opens the queue.
struct QueueBar: View {
    @Environment(AppModel.self) private var model
    let topic: String
    @State private var open = false

    var body: some View {
        let chat = model.feed(topic)
        let queue = chat.queue
        let dropped = chat.dropped?.count ?? 0
        let warn = queue?.paused == true || dropped > 0
        Button {
            Haptics.select()
            open = true
        } label: {
            HStack(spacing: 8) {
                Image(systemName: queue?.paused == true ? "pause.circle" : "clock.arrow.circlepath")
                    .foregroundStyle(warn ? Quiet.ask : Quiet.muted)
                Text(QueueCount.summary(queue, dropped: dropped)).font(Quiet.Fonts.time).monospacedDigit()
                    .foregroundStyle(warn ? Quiet.ask : Quiet.ink2).lineLimit(1).fixedSize()
                if let next = queue?.items.first {
                    Text(next.shown).font(.subheadline).foregroundStyle(Quiet.muted).lineLimit(1)
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.up").font(.caption.weight(.semibold)).foregroundStyle(Quiet.muted)
            }
            .frame(minHeight: 28)
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(Quiet.paper)
        .overlay(alignment: .top) { Hairline() }
        .accessibilityIdentifier("queue-bar")
        .sheet(isPresented: $open) { QueueSheet(topic: topic) }
    }
}

/// What is queued, as the working line counts it: `· 2 queued`, or `short`,
/// the queue's symbol and the number.
struct QueueCount: View {
    @Environment(AppModel.self) private var model
    let topic: String
    var short = false

    var body: some View {
        let chat = model.feed(topic)
        let queue = chat.queue
        let dropped = chat.dropped?.count ?? 0
        let warn = queue?.paused == true || dropped > 0
        let count = (queue?.items.isEmpty ?? true) ? (dropped > 0 ? dropped : 1) : queue?.items.count ?? 0
        HStack(spacing: 6) {
            Text("·").foregroundStyle(Quiet.faint)
            if short {
                Image(systemName: queue?.paused == true ? "pause.circle" : "clock.arrow.circlepath")
                    .imageScale(.small)
                Text("\(count)")
            } else {
                Text(Self.summary(queue, dropped: dropped)).lineLimit(1)
            }
        }
        .foregroundStyle(warn ? Quiet.ask : Quiet.muted)
        .font(Quiet.Fonts.time)
        .monospacedDigit()
        .fixedSize()
        .frame(minHeight: 44)
        .contentShape(Rectangle())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Self.summary(queue, dropped: dropped))
    }

    static func summary(_ queue: MessageQueue?, dropped: Int) -> String {
        if dropped > 0 && (queue?.items.isEmpty ?? true) { return "\(dropped) queued lost in a restart" }
        let count = queue?.items.count ?? 0
        if queue?.paused == true { return "Queue paused · \(count)" }
        if count == 0 { return "Sending the last queued message" }
        return count == 1 ? "1 queued" : "\(count) queued"
    }
}

/// The chat's queue: reorder by dragging, swipe to delete, tap to edit.
struct QueueSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let topic: String
    @State private var editing: MessageQueue.Item?
    @State private var draft = ""

    var body: some View {
        let feed = model.feed(topic)
        let queue = feed.queue
        let dropped = feed.dropped ?? []
        NavigationStack {
            List {
                if queue?.paused == true {
                    Section {
                        Label("A queued message was refused, so the queue stopped.", systemImage: "pause.circle.fill")
                            .foregroundStyle(.orange)
                        Button("Resume Queue") { Task { await model.queue("resume", topic: topic) } }
                    }
                }
                if queue?.sending != nil {
                    Section {
                        Label("A queued message is with the agent; the next waits for its turn to end.", systemImage: "paperplane")
                            .font(.subheadline).foregroundStyle(.secondary)
                    }
                }
                Section {
                    ForEach(queue?.items ?? []) { item in
                        Button {
                            draft = item.shown
                            editing = item
                        } label: {
                            Text(item.shown).lineLimit(4).foregroundStyle(Color.primary)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    .onMove { from, to in
                        guard let source = from.first, let item = queue?.items[source] else { return }
                        // The index after removing the moved item, as the server expects.
                        let index = to > source ? to - 1 : to
                        Task { await model.queue("move", topic: topic, id: item.id, index: index) }
                    }
                    .onDelete { offsets in
                        for offset in offsets {
                            if let item = queue?.items[offset] {
                                Task { await model.queue("remove", topic: topic, id: item.id) }
                            }
                        }
                    }
                } header: {
                    Text("Sent in order, each after the agent's turn ends")
                } footer: {
                    if (queue?.items ?? []).isEmpty { Text("Nothing is waiting.") }
                }
                if !dropped.isEmpty {
                    Section {
                        ForEach(dropped) { Text($0.shown).lineLimit(3).foregroundStyle(.secondary) }
                        Button("Queue Them Again") { model.restoreDropped(topic, queue: true) }
                        Button("Discard", role: .destructive) { model.restoreDropped(topic, queue: false) }
                    } header: {
                        Text("Lost when Vendetta restarted")
                    } footer: {
                        Text("These were never sent.")
                    }
                }
            }
            .navigationTitle("Queue")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
                ToolbarItem(placement: .primaryAction) { EditButton() }
                if !(queue?.items ?? []).isEmpty {
                    ToolbarItem(placement: .bottomBar) {
                        Button("Clear Queue", role: .destructive) { Task { await model.queue("clear", topic: topic) } }
                    }
                }
            }
            .alert("Edit Queued Message", isPresented: Binding(get: { editing != nil }, set: { if !$0 { editing = nil } })) {
                TextField("Message", text: $draft, axis: .vertical)
                Button("Save") {
                    if let item = editing {
                        // The agent still gets the references for the names the edit keeps.
                        let text = item.edited(draft)
                        Task { await model.queue("edit", topic: topic, id: item.id, text: text) }
                    }
                    editing = nil
                }
                Button("Cancel", role: .cancel) { editing = nil }
            }
        }
        .presentationDetents([.medium, .large])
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

/// What a chat's agent records about itself: its model and reasoning effort,
/// how much of its context window is in use, the session's tokens, and plan
/// limits, each read from the agent's own files. While it shows it reads them
/// again every 10 seconds, as the board does its canvas, and on returning to
/// the app; its title says when the figures shown were read.
struct AgentInfoSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.dynamicTypeSize) private var typeSize
    let topic: String
    @State private var info: AgentInfo?
    @State private var failure: String?
    /// When the figures shown arrived.
    @State private var readAt: Date?
    /// The last read failed, so the figures shown are older than it.
    @State private var stale = false
    /// The read that is out, which another joins rather than doubles.
    @State private var reading: Task<Void, Never>?
    /// The owner asked for the read that is out: it shows, and its failure says so.
    @State private var asked = false
    /// A model or effort change is out.
    @State private var changing = false
    @State private var typingModel = false
    @State private var typedModel = TypedModel()

    static let rereadNanoseconds: UInt64 = 10_000_000_000

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if let info {
                        content(info)
                    } else if let failure {
                        ContentUnavailableView(
                            "Couldn't Read Usage", systemImage: "exclamationmark.triangle", description: Text(failure))
                            .padding(.top, 40)
                    } else {
                        ProgressView().frame(maxWidth: .infinity).padding(.top, 40)
                    }
                }
                .padding(.horizontal, Quiet.Metrics.gutter)
                .padding(.bottom, 24)
            }
            .background { Quiet.paper.ignoresSafeArea() }
            // Below the bar, clear of its buttons; the app's own toasts are under this sheet.
            .overlay(alignment: .top) { ToastView() }
            .navigationTitle(model.listing.displayName(topic))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .principal) { title }
                ToolbarItem(placement: .topBarLeading) {
                    // A tap while a read is out waits for that read.
                    Button {
                        Haptics.select()
                        Task { await read(asked: true) }
                    } label: {
                        if asked {
                            Spinner(color: .app).frame(width: 15, height: 15)
                        } else {
                            Image(systemName: "arrow.clockwise")
                        }
                    }
                    .accessibilityLabel(asked ? "Refreshing" : "Refresh")
                    .accessibilityIdentifier("usage-refresh")
                }
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .refreshable { await read(asked: true) }
            .alert("Other Model", isPresented: $typingModel) {
                TextField("Model", text: $typedModel.text)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                Button("Use") {
                    if let typed = typedModel.model { change(LaunchPick(model: typed)) }
                }
                .disabled(typedModel.model == nil)
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Any model \(info?.providerName ?? "the agent") takes: one word, as its --model flag names it.")
            }
            .task { if model.launchOptions == nil { await model.refreshLaunchOptions() } }
            // At once, then every 10 seconds while the sheet shows and the app is
            // active; again on coming back to the app or back online.
            .task(id: scenePhase == .active && model.link == .online) {
                guard scenePhase == .active else { return }
                while !Task.isCancelled {
                    await read(asked: false)
                    try? await Task.sleep(nanoseconds: Self.rereadNanoseconds)
                }
            }
        }
    }

    /// The agent's name, and when its figures were read or that they are being read again.
    private var title: some View {
        VStack(spacing: 0) {
            Text(model.listing.displayName(topic)).font(.headline).lineLimit(1).minimumScaleFactor(0.7)
            if !typeSize.isAccessibilitySize {
                Group {
                    if asked && info != nil {
                        Text("Refreshing…")
                    } else if let readAt {
                        let time = readAt.formatted(.dateTime.hour().minute().second())
                        Text(stale ? "Not updated since \(time)" : "Updated \(time)").monospacedDigit()
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                .contentTransition(.numericText())
                .accessibilityIdentifier("usage-updated")
            }
        }
        .dynamicTypeSize(...DynamicTypeSize.xLarge)
        .accessibilityElement(children: .combine)
    }

    /// Reads the agent's figures, or waits for the read already out. A failed
    /// read keeps the figures shown and the title says since when; one the owner
    /// asked for also shows for at least a moment, and its failure is a toast.
    private func read(asked: Bool) async {
        let tapped = Date()
        if asked { self.asked = true }
        if let reading {
            await reading.value
        } else {
            let task = Task { await fetch() }
            reading = task
            await task.value
            reading = nil
        }
        guard asked else { return }
        let left = 0.4 - Date().timeIntervalSince(tapped)
        if left > 0 { try? await Task.sleep(nanoseconds: UInt64(left * 1_000_000_000)) }
        self.asked = false
    }

    private func fetch() async {
        let result = await model.agentInfo(topic: topic)
        switch result {
        case .success(let value):
            info = value
            failure = nil
            readAt = Date()
            stale = false
        case .failure(let error):
            if info == nil {
                failure = error.message
                return
            }
            stale = true
            if asked {
                Haptics.error()
                model.toast = .init(text: error.message, isError: true)
            }
        }
    }

    @ViewBuilder private func content(_ info: AgentInfo) -> some View {
        if info.supported == false {
            Text("Vendetta can't read usage for \(info.providerName) agents yet.")
                .foregroundStyle(Quiet.muted)
                .padding(.top, Quiet.Metrics.sectionAbove)
        } else {
            SectionLabel(title: "Model")
            VStack(alignment: .leading, spacing: 8) {
                Text(info.model?.name ?? info.model?.id ?? "Not recorded")
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(Quiet.ink)
                HStack(spacing: 6) {
                    TagLabel(info.modelProviderName, provider: info.provider ?? "")
                    if let effort = info.model?.effort { TagLabel("\(effort) effort") }
                }
                if let detail = info.model?.detail {
                    Text(detail).font(.caption).foregroundStyle(Quiet.muted)
                }
                if let logins = info.loginsLine {
                    Text("Logins · \(logins)").font(.caption).foregroundStyle(Quiet.muted)
                        .accessibilityIdentifier("agent-info-logins")
                }
                if let choices = model.launchOptions?.choices(for: info.provider ?? ""),
                    AgentChoice.offered(model.listing.topics[topic], choices) {
                    switcher(info, choices).padding(.top, 4)
                }
            }
            .padding(.top, 10)
            SectionLabel(title: "Context")
            context(info.context).padding(.top, 4)
            if let session = info.session {
                SectionLabel(title: "This Session")
                rows(self.session(session))
            }
            let limits = info.limits ?? []
            let more = self.more(info)
            if !limits.isEmpty || !more.isEmpty {
                SectionLabel(title: "Limits")
                ForEach(limits) { limit($0) }
                rows(more)
            }
            Group {
                if let asOf = info.asOfMs {
                    Text("From the agent's own records, as of \(Date(timeIntervalSince1970: TimeInterval(asOf) / 1000), format: .relative(presentation: .named)).")
                } else {
                    Text("From the agent's own records.")
                }
            }
            .font(.footnote)
            .foregroundStyle(Quiet.muted)
            .padding(.top, Quiet.Metrics.sectionAbove)
        }
    }

    /// Menus that move the running agent to another model or effort, each
    /// showing what it runs on now; a running turn finishes first.
    private func switcher(_ info: AgentInfo, _ choices: LaunchChoices) -> some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(alignment: .top, spacing: 8))
        return layout {
            LaunchChoice(title: "Switch model", value: "Change…", id: "usage-model") {
                ForEach(choices.models, id: \.id) { offered in
                    Button(offered.name) { change(LaunchPick(model: offered.id), choices) }
                }
                Button {
                    typedModel.text = ""
                    typingModel = true
                } label: {
                    Label("Other…", systemImage: "keyboard")
                }
            }
            if !choices.efforts.isEmpty {
                LaunchChoice(title: "Switch effort", value: info.model?.effort ?? "Default", id: "usage-effort") {
                    Picker("Effort", selection: Binding { info.model?.effort } set: { effort in
                        if let effort, effort != info.model?.effort { change(LaunchPick(effort: effort)) }
                    }) {
                        ForEach(choices.efforts, id: \.self) { Text($0).tag(Optional($0)) }
                    }
                }
            }
        }
        .disabled(changing)
        .opacity(changing ? 0.6 : 1)
    }

    /// Sends one change and reads the agent again once it was taken.
    private func change(_ pick: LaunchPick, _ choices: LaunchChoices? = nil) {
        guard !changing else { return }
        Haptics.select()
        changing = true
        Task {
            if await model.setAgentChoice(topic: topic, pick, choices: choices) { await read(asked: false) }
            changing = false
        }
    }

    /// Key and value rows, a hairline under each but the last.
    private func rows(_ rows: [(label: String, value: String)]) -> some View {
        RuledTable {
            ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                RuledRow(row.label, row.value, mono: true, divider: index < rows.count - 1)
            }
        }
    }

    @ViewBuilder private func context(_ context: AgentInfo.Context?) -> some View {
        if let used = context?.used {
            if let fraction = context?.fraction, let window = context?.window {
                RuledRow(
                    "In use", "\(AgentInfo.tokens(used)) of \(AgentInfo.tokens(window)) · \(Int((fraction * 100).rounded()))%",
                    mono: true, divider: false)
                LimitBar(fraction: fraction)
            } else {
                RuledRow("In use", "\(AgentInfo.tokens(used)) tokens", mono: true, divider: false)
            }
        } else {
            Text("Not recorded").foregroundStyle(Quiet.muted).padding(.vertical, 8)
        }
    }

    private func session(_ session: AgentInfo.Session) -> [(label: String, value: String)] {
        var rows: [(label: String, value: String)] = []
        if let input = session.input { rows.append(("Input", AgentInfo.tokens(input))) }
        if let output = session.output {
            let thinking = session.reasoning.flatMap { $0 > 0 ? " · \(AgentInfo.tokens($0)) thinking" : nil } ?? ""
            rows.append(("Output", AgentInfo.tokens(output) + thinking))
        }
        if let read = session.cacheRead { rows.append(("Cache read", AgentInfo.tokens(read))) }
        if let write = session.cacheWrite { rows.append(("Cache write", AgentInfo.tokens(write))) }
        if let responses = session.responses { rows.append(("Responses", "\(responses)")) }
        if let cost = session.costUSD { rows.append(("Cost", cost.formatted(.currency(code: "USD")))) }
        return rows
    }

    /// The plan and credits, under the limits.
    private func more(_ info: AgentInfo) -> [(label: String, value: String)] {
        var rows: [(label: String, value: String)] = []
        if let plan = info.plan { rows.append(("Plan", AgentInfo.planName(plan))) }
        if let credits = info.credits, credits.unlimited == true || credits.balance != nil {
            rows.append(("Credits", credits.unlimited == true ? "Unlimited" : credits.balance ?? ""))
        }
        return rows
    }

    private func limit(_ limit: AgentInfo.Limit) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text([limit.name, limit.scope].compactMap { $0 }.joined(separator: " · "))
                    .font(Quiet.Fonts.label)
                    .foregroundStyle(Quiet.muted)
                Spacer()
                if let percent = limit.usedPercent {
                    Text("\(Int(percent.rounded()))%").font(Quiet.Fonts.figure).monospacedDigit().foregroundStyle(Quiet.ink)
                }
            }
            LimitBar(
                fraction: (limit.usedPercent ?? 0) / 100,
                resets: limit.resetsAtMs.map {
                    let left = AgentInfo.countdown(to: $0)
                    return left == "now" ? "resets now" : "resets in \(left)"
                })
            if let asOf = limit.asOfMs {
                Text("as of \(Date(timeIntervalSince1970: TimeInterval(asOf) / 1000), format: .relative(presentation: .named))")
                    .font(Quiet.Fonts.meta)
                    .foregroundStyle(Quiet.faint)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .padding(.vertical, 8)
    }
}

/// Where the owner interrupted the agent's turn, under the turn's last message.
struct InterruptedMark: View {
    var body: some View {
        Label("Interrupted", systemImage: "stop.circle")
            .font(Quiet.Fonts.meta)
            .foregroundStyle(Quiet.muted)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 16)
            .padding(.top, 4)
            .accessibilityIdentifier("interrupted")
    }
}

/// In the composer's place while the chat's worker is out of reach: the app is direct
/// to another worker, and nothing reaches this one until the coordinator is back.
/// In place of the composer, for an exited chat whose conversation can't
/// continue: why, and Delete.
struct EndedComposerNote: View {
    var note: String
    var delete: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            Text(note)
                .font(.footnote)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("ended-composer-note")
            Button(role: .destructive, action: delete) {
                Label("Delete", systemImage: "trash")
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .accessibilityIdentifier("ended-delete")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(.bar)
    }
}

struct UnreachableComposerNote: View {
    var note: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "server.rack")
            Text(note).fixedSize(horizontal: false, vertical: true)
        }
        .font(.footnote)
        .foregroundStyle(.secondary)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(.bar)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("unreachable-composer-note")
    }
}

private struct ChatDialogs: ViewModifier {
    @Environment(AppModel.self) private var model
    let topic: String?
    let title: String
    let info: Topic?
    @Binding var picturing: Bool
    @Binding var inspecting: Bool
    @Binding var choosingTeam: Bool
    @Binding var choosingManagers: Bool
    @Binding var addingToTeam: Bool
    @Binding var confirmStop: Bool
    @Binding var confirmForceStop: Bool
    @Binding var confirmDelete: Bool

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: $picturing) {
                if let topic { ChatPictureSheet(topic: topic).environment(model) }
            }
            .sheet(isPresented: $inspecting) {
                if let topic { AgentInfoSheet(topic: topic).environment(model) }
            }
            .sheet(isPresented: $choosingTeam) {
                if let topic { TeamChoicesSheet(topic: topic).environment(model) }
            }
            .sheet(isPresented: $choosingManagers) {
                if let topic { ManagersSheet(topic: topic).environment(model) }
            }
            .fullScreenCover(isPresented: $addingToTeam) {
                if let topic, let info = model.feed(topic).topic {
                    NewChatScreen(project: model.listing.projectName(info), inTeam: topic).environment(model)
                }
            }
            .confirmationDialog(
                info?.declared != nil ? "Pause this agent?" : "Stop this agent?", isPresented: $confirmStop, titleVisibility: .visible
            ) {
                Button(info?.declared != nil ? "Pause agent" : "Stop agent", role: .destructive) {
                    if let topic { Task { await model.stop(topic: topic) } }
                }
            } message: {
                Text(
                    info?.declared != nil
                        ? StopWording(info).message : "The agent process exits; its conversation is kept and resumes with your next prompt.")
            }
            .confirmationDialog(StopWording.forceTitle, isPresented: $confirmForceStop, titleVisibility: .visible) {
                Button(StopWording.forceButton, role: .destructive) {
                    if let topic { Task { await model.forceStop(topic: topic) } }
                }
            } message: {
                Text(StopWording.forceMessage)
            }
            .confirmationDialog(
                confirmDelete ? AgentDeletion.question([.chat(topic ?? "", title: title)]) : "", isPresented: $confirmDelete,
                titleVisibility: .visible
            ) {
                Button("Delete", role: .destructive) {
                    if let topic { Task { await model.delete([.chat(topic, title: title)]) } }
                }
            } message: {
                Text(AgentDeletion.message([.chat(topic ?? "", title: title)]))
            }
    }
}
