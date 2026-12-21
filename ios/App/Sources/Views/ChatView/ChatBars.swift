import SwiftUI
import VendettaKit

/// The line above the composer while the agent is at its provider's usage
/// limit: "Usage limit · Resets in 2h 10m" in the limit's tone, counting down
/// each minute.
struct UsageLimitBar: View {
    var resetsMs: Int64?

    var body: some View {
        TimelineView(.everyMinute) { context in
            HStack(spacing: 8) {
                StateGlyph(state: .limited, size: 14)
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
/// What the working bar watches of a chat's messages: its count, so older
/// ones loading count, and its newest.
struct TurnMark: Equatable {
    var count: Int
    var newest: String?

    init(_ messages: [Message]) {
        count = messages.count
        newest = messages.last?.id
    }
}

/// Works the turn's start out again as the chat's messages or the worker's
/// start change: it alone reads the messages, so the bar never redraws for them.
private struct TurnWatch: View {
    let turn: () -> TurnMark
    let started: Int64?
    let changed: () -> Void

    private struct Key: Equatable {
        var mark: TurnMark
        var started: Int64?
    }

    var body: some View {
        Color.clear.frame(width: 0, height: 0)
            .onChange(of: Key(mark: turn(), started: started), initial: true) { changed() }
    }
}

struct WorkingBar<Accessory: View>: View {
    /// The agent works, or its conversation resumes: the dot, the label, and the time.
    var working = true
    /// The agent's Progress, while it has one.
    var progress: WireProgress?
    /// The width the bar spans, its padding included; 0 before it is known.
    var width: CGFloat = 0
    /// The chat whose queue the line counts, when anything is queued.
    var queued: String? = nil
    /// What changes as the chat's messages do, read apart from the bar.
    var turn: () -> TurnMark = { TurnMark([]) }
    /// When the turn began, given when this device first saw it and the
    /// worker's start: the kit's, worked out again only as `turn` or `started`
    /// changes, never each second.
    var turnStart: (Date, Int64?) -> Date = { seen, _ in seen }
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
    /// When the turn began, as `turnStart` last said.
    @State private var start: Date?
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
                            StateGlyph(state: .running, size: 14)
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
                                    Text(Elapsed.text(context.date.timeIntervalSince(start ?? seen)))
                                        .font(Quiet.Fonts.time).monospacedDigit().foregroundStyle(Quiet.muted)
                                        .fixedSize()
                                }
                                .background(TurnWatch(turn: turn, started: started) { start = turnStart(seen, started) })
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
