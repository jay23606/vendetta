import SwiftUI
import VendettaKit

/// What a chat's info sheet opens on: everything about the agent, or its usage in full.
enum AgentInfoPage: String, Identifiable, Hashable {
    case agent, usage
    var id: String { rawValue }
}

/// Everything about a chat's agent, opened by a tap on the chat's title: its state and since when,
/// where it runs, its model and effort, changed in place, its context and plan limits, its
/// subagents and team, how the chat is kept and shared; at the foot the rest of its usage, Restart
/// and Stop.
struct AgentInfoSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    let topic: String
    @State private var reader: AgentInfoReader
    @State private var path: [AgentInfoPage]
    /// A model or effort change is out.
    @State private var changing = false
    @State private var typingModel = false
    @State private var typedModel = TypedModel()
    @State private var subagent: String?
    @State private var changes = false
    @State private var starting = false
    @State private var confirmStop = false
    @State private var confirmForceStop = false
    @State private var stopNow = Date()
    @State private var restartAsking: String?
    @State private var detent: PresentationDetent

    init(topic: String, page: AgentInfoPage = .agent) {
        self.topic = topic
        _reader = State(initialValue: AgentInfoReader(topic: topic))
        _path = State(initialValue: page == .usage ? [.usage] : [])
        _detent = State(initialValue: page == .usage || ProcessInfo.processInfo.environment["MUX_OPEN_LARGE"] != nil ? .large : .medium)
    }

    private var feed: ChatFeed { model.feed(topic) }

    var body: some View {
        NavigationStack(path: $path) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if let info = feed.topic {
                        head(info)
                        runs(info)
                        figures(info)
                        subagents
                        team(info)
                        chat(info)
                        foot(info)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.bottom, 24)
            }
            .background { Quiet.paper.ignoresSafeArea() }
            // Below the bar, clear of its buttons; the app's own toasts are under this sheet.
            .overlay(alignment: .top) { ToastView() }
            .navigationTitle(model.listing.displayName(topic))
            .navigationBarTitleDisplayMode(.inline)
            .navigationDestination(for: AgentInfoPage.self) { _ in
                UsageDetails(reader: reader).toolbar { refresh }.refreshable { await reader.read(model, asked: true) }
            }
            .toolbar {
                refresh
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .refreshable { await reader.read(model, asked: true) }
        }
        .tint(Quiet.ink)
        .presentationDetents([.medium, .large], selection: $detent)
        .presentationDragIndicator(.visible)
        .sheet(item: Binding(get: { subagent.map(SubagentRef.init) }, set: { subagent = $0?.id })) { ref in
            SubagentSheet(feed: feed, id: ref.id)
        }
        .fullScreenCover(isPresented: $changes) { ChangesScreen(topic: topic).environment(model) }
        .fullScreenCover(isPresented: $starting) {
            if let info = feed.topic {
                NewChatScreen(
                    project: model.listing.projectName(info), started: { dismiss() },
                    opensAt: info.sandbox?.name ?? info.checkout?.place
                ).environment(model)
            }
        }
        .modifier(StopDialogs(topic: topic, info: feed.topic, confirmStop: $confirmStop, confirmForceStop: $confirmForceStop))
        .modifier(StopTicker(stoppingMs: feed.topic?.stoppingMs, now: $stopNow))
        .modifier(RestartConfirmation(topic: $restartAsking))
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
            Text("Any model \(reader.info?.providerName ?? "the agent") takes: one word, as its --model flag names it.")
        }
        .task { if model.launchOptions == nil { await model.refreshLaunchOptions() } }
        // At once, then every 10 seconds while the sheet shows and the app is
        // active; again on coming back to the app or back online.
        .task(id: scenePhase == .active && model.link == .online) {
            guard scenePhase == .active else { return }
            while !Task.isCancelled {
                await reader.read(model, asked: false)
                try? await Task.sleep(nanoseconds: AgentInfoReader.rereadNanoseconds)
            }
        }
    }

    @ToolbarContentBuilder private var refresh: some ToolbarContent {
        ToolbarItem(placement: path.isEmpty ? .topBarLeading : .topBarTrailing) {
            // A tap while a read is out waits for that read.
            Button {
                Haptics.select()
                Task { await reader.read(model, asked: true) }
            } label: {
                if reader.asked {
                    Spinner(color: Quiet.ink).frame(width: 15, height: 15)
                } else {
                    Image(systemName: "arrow.clockwise")
                }
            }
            .accessibilityLabel(reader.asked ? "Refreshing" : "Refresh")
            .accessibilityIdentifier("usage-refresh")
        }
    }

    /// Opens another screen of the app: the sheet goes first.
    private func open(_ route: Route) {
        Haptics.select()
        dismiss()
        model.push(route)
    }

    // MARK: State

    /// Its state in words with what it does or waits for, and since when.
    private func head(_ info: Topic) -> some View {
        let away = model.unreachableWorker(info)
        let state = model.headState(info)
        let start = away == nil ? feed.start?.view() : nil
        let words = away.map { "\($0.name) can't be reached" } ?? start?.title ?? info.declared?.stateLabel ?? Self.words(state)
        let detail = away == nil ? start?.detail ?? feed.words.ask ?? (state == .running ? feed.strip?.text : nil) : nil
        let since = state == .running ? info.turnStartedMs ?? feed.strip?.sinceMs : feed.lines.sinceMs
        return HStack(alignment: .top, spacing: 12) {
            if info.picture != nil { AgentMark(topic: info, state: state, symbol: nil, size: 44) }
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    StateGlyph(state: state, size: 18).accessibilityHidden(true)
                    Text(words).font(.system(.callout, weight: .semibold)).foregroundStyle(Quiet.ink)
                    Spacer(minLength: 8)
                    if away == nil, start == nil, let since {
                        TimelineView(.everyMinute) { context in
                            let at = Date(timeIntervalSince1970: TimeInterval(since) / 1000)
                            Text("\(Elapsed.text(max(0, context.date.timeIntervalSince(at)))) · since \(Self.clock(at))")
                                .font(Quiet.Fonts.time).foregroundStyle(Quiet.muted).lineLimit(1)
                        }
                    }
                }
                if let detail, detail != words {
                    Text(detail).font(Quiet.Fonts.label).foregroundStyle(Quiet.ink2).lineLimit(3)
                        .padding(.leading, 26)
                }
            }
        }
        .padding(.top, 12)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(away == nil ? "agent-info-state" : "chat-unreachable")
    }

    /// The state as a person says it.
    static func words(_ state: AgentState) -> String {
        switch state {
        case .running: "Working"
        case .question: "Waiting for your answer"
        case .approval: "Waiting for your approval"
        case .teamWorking: "Its team is working"
        case .limited: "Out of usage"
        case .exited: "Ended"
        default: state.label
        }
    }

    /// "14:02" today, else the day before it.
    private static func clock(_ date: Date) -> String {
        Calendar.current.isDateInToday(date)
            ? date.formatted(date: .omitted, time: .shortened) : date.formatted(.dateTime.day().month().hour().minute())
    }

    // MARK: Where it runs

    @ViewBuilder private func runs(_ info: Topic) -> some View {
        InfoSection(title: "Runs on") {
            if let host = feed.place.first(where: { $0.kind == .host }) { self.host(host, info) }
            if let sandbox = feed.place.first(where: { $0.kind == .sandbox }) {
                FactRow(label: "Sandbox") {
                    HStack(spacing: 5) {
                        Image(systemName: "shippingbox").font(.system(size: 13)).foregroundStyle(Quiet.ink2)
                        Text(sandbox.text).foregroundStyle(sandbox.down ? Quiet.alarmInk : Quiet.ink)
                    }
                }
            }
            if info.group != nil {
                let project = model.listing.projectName(info)
                Button { open(.project(project)) } label: { FactRow(label: "Project", value: project, tap: .opens) }
                    .buttonStyle(.plain).accessibilityIdentifier("agent-info-project")
            }
            if let branch = info.checkout?.branch ?? (info.git != nil ? "Changes" : nil) {
                Button {
                    Haptics.select()
                    changes = true
                } label: {
                    FactRow(label: "Branch", tap: .opens) { self.branch(branch, info.git) }
                }
                .buttonStyle(.plain).accessibilityHint("Opens its changes").accessibilityIdentifier("agent-info-branch")
            }
            if let folder = info.checkout.map({ $0.cwd ?? $0.path }) {
                FactRow(label: "Folder") { Text(folder).font(Quiet.Fonts.code).lineLimit(2).truncationMode(.head) }
            }
        }
    }

    /// The host as a menu: another agent there, and the agents it runs.
    private func host(_ host: PlacePart, _ info: Topic) -> some View {
        let others = model.listing.topics.values
            .filter { $0.id != topic && $0.state != .exited && model.hostName($0) == host.text }
            .sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
        return Menu {
            Button { starting = true } label: { Label("New agent here", systemImage: "plus") }
            if !others.isEmpty {
                Section("Agents on \(host.text)") {
                    ForEach(others) { agent in Button(agent.title) { open(.topic(agent.id)) } }
                }
            }
        } label: {
            FactRow(label: "Host", tap: .menu) { Text(host.text).foregroundStyle(host.down ? Quiet.alarmInk : Quiet.ink) }
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("agent-info-host")
    }

    private func branch(_ name: String, _ git: WireTopicGit?) -> some View {
        HStack(spacing: 6) {
            Text(name).lineLimit(1).truncationMode(.middle)
            if let git {
                if git.added > 0 || git.removed > 0 {
                    ChangeCounts(added: Int(git.added), removed: Int(git.removed)).font(Quiet.Fonts.time)
                }
                if let pull = git.pr { Text("#\(pull.number)").font(Quiet.Fonts.time).foregroundStyle(Quiet.ink2) }
            }
        }
    }

    // MARK: Model and usage

    @ViewBuilder private func figures(_ info: Topic) -> some View {
        InfoSection(title: "Model") {
            let provider = reader.info?.provider ?? info.provider ?? model.historyProvider(for: topic) ?? ""
            if !provider.isEmpty {
                FactRow(label: "Harness") {
                    HStack(spacing: 6) {
                        ProviderIcon(provider: provider, size: 14).accessibilityHidden(true)
                        Text(model.harnessName(provider))
                    }
                }
            }
            if let figures = reader.info {
                if figures.supported != false { choices(figures) }
            } else {
                InfoUnread(reader: reader)
            }
            if let mode = ComposerSettings.words(info.permissionMode) { FactRow(label: "Permissions", value: mode) }
        }
        if let limits = reader.info?.limits, !limits.isEmpty {
            InfoSection(title: "Plan limits") { ForEach(limits) { InfoLimit(limit: $0) } }
        }
    }

    /// Its model and effort as menus that change it in place, a running turn finishing first; its context.
    @ViewBuilder private func choices(_ figures: AgentInfo) -> some View {
        let name = figures.model?.name ?? figures.model?.id ?? "Not recorded"
        if let choices = model.launchOptions?.choices(for: figures.provider ?? ""),
            AgentChoice.offered(model.listing.topics[topic], choices) {
            Group {
                Menu {
                    ForEach(choices.models, id: \.id) { offered in
                        Button(offered.name) { change(LaunchPick(model: offered.id), choices) }
                    }
                    Button {
                        typedModel.text = ""
                        typingModel = true
                    } label: {
                        Label("Other…", systemImage: "keyboard")
                    }
                } label: {
                    FactRow(label: "Model", value: name, tap: .menu)
                }
                .accessibilityIdentifier("usage-model")
                if !choices.efforts.isEmpty {
                    Menu {
                        Picker("Effort", selection: Binding { figures.model?.effort } set: { effort in
                            if let effort, effort != figures.model?.effort { change(LaunchPick(effort: effort)) }
                        }) {
                            ForEach(choices.efforts, id: \.self) { Text($0).tag(Optional($0)) }
                        }
                    } label: {
                        FactRow(label: "Effort", value: figures.model?.effort ?? "Default", tap: .menu)
                    }
                    .accessibilityIdentifier("usage-effort")
                }
            }
            .buttonStyle(.plain)
            .disabled(changing)
            .opacity(changing ? 0.6 : 1)
        } else {
            FactRow(label: "Model", value: name)
            if let effort = figures.model?.effort { FactRow(label: "Effort", value: effort) }
        }
        InfoContext(context: figures.context)
    }

    /// Sends one change and reads the agent again once it was taken.
    private func change(_ pick: LaunchPick, _ choices: LaunchChoices? = nil) {
        guard !changing else { return }
        Haptics.select()
        changing = true
        Task {
            if await model.setAgentChoice(topic: topic, pick, choices: choices) { await reader.read(model, asked: false) }
            changing = false
        }
    }

    // MARK: Who works with it

    @ViewBuilder private var subagents: some View {
        let working = feed.subagents
        if !working.isEmpty {
            InfoSection(title: working.count == 1 ? "1 subagent" : "\(working.count) subagents") {
                ForEach(working) { item in
                    Button {
                        Haptics.select()
                        subagent = item.id
                    } label: {
                        SubagentRow(subagent: item).padding(.vertical, 8)
                    }
                    .buttonStyle(.plain)
                    Hairline()
                }
            }
        }
    }

    @ViewBuilder private func team(_ info: Topic) -> some View {
        // The Master manages every agent: it is named only where no other agent does.
        let all = info.managers.compactMap { model.listing.topics[$0] }
        let others = all.filter { !$0.master }
        let managers = others.isEmpty ? all : others
        if !managers.isEmpty {
            InfoSection(title: managers.count == 1 ? "Manager" : "Managers") { ForEach(managers) { person($0) } }
        }
        let members = info.manager ? row(of: info.id, in: model.listing.tree().sections.flatMap(\.rows))?.members ?? [] : []
        if !members.isEmpty {
            InfoSection(title: feed.words.team.map { "Team · \($0.text)" } ?? "Team") { ForEach(members) { person($0) } }
        }
    }

    private func row(of id: String, in rows: [TreeRow]) -> TreeRow? {
        for row in rows {
            if row.id == id { return row }
            if let found = self.row(of: id, in: row.team) { return found }
        }
        return nil
    }

    /// Another agent of its team: its state, its name, its state in words; a tap opens its chat.
    private func person(_ agent: Topic) -> some View {
        let state = model.headState(agent)
        return Button { open(.topic(agent.id)) } label: {
            VStack(spacing: 0) {
                HStack(spacing: 10) {
                    StateGlyph(state: state, size: 16).accessibilityHidden(true)
                    Text(agent.title).font(Quiet.Fonts.label).foregroundStyle(Quiet.ink).lineLimit(1)
                    Spacer(minLength: 8)
                    Text(Self.short(state)).font(Quiet.Fonts.meta).foregroundStyle(Quiet.ink2).lineLimit(1).fixedSize()
                    Image(systemName: "chevron.right").font(.system(size: 11, weight: .semibold)).foregroundStyle(Quiet.faint)
                        .accessibilityHidden(true)
                }
                .frame(minHeight: 44)
                Hairline()
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityHint("Opens its chat")
        .accessibilityIdentifier("agent-info-agent-\(agent.id)")
    }

    private static func short(_ state: AgentState) -> String {
        switch state {
        case .question: "Asks you"
        case .approval: "Needs approval"
        case .teamWorking: "Team working"
        default: words(state)
        }
    }

    // MARK: The chat

    /// How the chat is kept, shared and declared: only what is so.
    @ViewBuilder private func chat(_ info: Topic) -> some View {
        let sharing = model.listing.sharing[info.id]
        let facts: [(label: String, value: String, id: String)] = [
            info.muted ? ("Alerts", "Muted", "muted") : nil,
            info.kept ? ("Kept", "Never deleted by itself", "kept") : nil,
            info.shared.map { shared in
                ("Shared by", sharing?.note == nil ? shared.by : "\(shared.by), who can't be reached", "shared-by")
            },
            info.shares.isEmpty ? nil : ("Who can read it", info.shares.map(\.name).formatted(.list(type: .and)), "shared-with"),
            info.declared.map { ("Declared in", "\(($0.folder as NSString).lastPathComponent)/vendetta.toml", "declared") },
            info.reloadPending ? ("Reload", "At the end of its turn", "reload") : nil,
        ].compactMap { $0 }
        let deletes = info.state == .exited || info.ephemeral ? info.deletesMs : nil
        if !facts.isEmpty || deletes != nil || info.staleMs != nil {
            InfoSection(title: "This chat") {
                ForEach(facts, id: \.id) { fact in
                    FactRow(label: fact.label, value: fact.value).accessibilityIdentifier("chat-\(fact.id)")
                }
                if deletes != nil || info.staleMs != nil {
                    TimelineView(.everyMinute) { context in
                        VStack(spacing: 0) {
                            if let words = deletesIn(deletes, now: context.date) { FactRow(label: "Ephemeral", value: words) }
                            if let words = staleFor(info.staleMs, now: context.date) { FactRow(label: "Status", value: words) }
                        }
                    }
                }
            }
        }
    }

    // MARK: Actions

    @ViewBuilder private func foot(_ info: Topic) -> some View {
        VStack(spacing: 0) {
            if reader.info?.supported != false {
                Button { path = [.usage] } label: { FactRow(label: "Usage details", value: "", tap: .opens) }
                    .buttonStyle(.plain).accessibilityIdentifier("agent-info-usage")
            }
            HStack(spacing: 10) {
                if info.state != .exited, !info.starting, info.access.manages, model.unreachableWorker(info) == nil {
                    SheetButton(title: "Restart", symbol: "arrow.clockwise", busy: model.restarting.contains(topic)) {
                        requestRestart(topic, asking: $restartAsking, model: model)
                    }
                    .accessibilityIdentifier("agent-info-restart")
                    let control = stopControl(info, now: stopNow)
                    SheetButton(title: control.phase == "stop" ? "Stop" : control.label, symbol: "stop.fill", destructive: true) {
                        if control.phase == "stop" { confirmStop = true } else { confirmForceStop = true }
                    }
                    .disabled(control.phase != "stop" && control.action == nil)
                    .accessibilityIdentifier("agent-info-stop")
                }
            }
            .padding(.top, 16)
            if let readAt = reader.readAt {
                let time = readAt.formatted(.dateTime.hour().minute().second())
                Text(reader.stale ? "Not updated since \(time)" : "Updated \(time)")
                    .font(Quiet.Fonts.time).foregroundStyle(Quiet.muted)
                    .frame(maxWidth: .infinity).padding(.top, 14)
                    .accessibilityIdentifier("usage-updated")
            }
        }
        .padding(.top, 22)
    }
}

/// Added and removed lines, green and red.
struct ChangeCounts: View {
    let added: Int
    let removed: Int

    var body: some View {
        HStack(spacing: 5) {
            Text("+\(added)").foregroundStyle(Quiet.add)
            Text("−\(removed)").foregroundStyle(Quiet.remove)
        }
        .monospacedDigit()
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(added) added, \(removed) removed")
    }
}

/// A sheet's action: its sign and word on a quiet ground, red where it ends something.
struct SheetButton: View {
    let title: String
    var symbol: String? = nil
    var busy = false
    var destructive = false
    let action: () -> Void
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        Button {
            Haptics.select()
            action()
        } label: {
            HStack(spacing: 6) {
                if busy {
                    Spinner(color: Quiet.muted, lineWidth: 1.5).frame(width: 13, height: 13)
                } else if let symbol {
                    Image(systemName: symbol).font(.system(size: 13, weight: .semibold))
                }
                Text(title).lineLimit(1)
            }
            .font(.system(.subheadline, weight: .semibold))
            .foregroundStyle(destructive ? Quiet.alarmInk : Quiet.ink)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(Quiet.paper2, in: RoundedRectangle(cornerRadius: Quiet.Metrics.cardRadius, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Quiet.Metrics.cardRadius, style: .continuous).strokeBorder(Quiet.rule, lineWidth: 1))
            .opacity(enabled ? 1 : 0.5)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(busy)
    }
}

/// Stop's and Force stop's questions, asked wherever they are pressed.
struct StopDialogs: ViewModifier {
    @Environment(AppModel.self) private var model
    let topic: String?
    let info: Topic?
    @Binding var confirmStop: Bool
    @Binding var confirmForceStop: Bool

    func body(content: Content) -> some View {
        content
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
    }
}

struct ChatDialogs: ViewModifier {
    @Environment(AppModel.self) private var model
    let topic: String?
    let title: String
    let info: Topic?
    @Binding var picturing: Bool
    @Binding var inspecting: AgentInfoPage?
    @Binding var viewingChanges: Bool
    @Binding var changedFile: String?
    let facts: ChatFacts
    let running: Bool
    @Binding var choosingTeam: Bool
    @Binding var choosingManagers: Bool
    @Binding var addingToTeam: Bool
    @Binding var confirmStop: Bool
    @Binding var confirmForceStop: Bool
    @Binding var confirmDelete: Bool

    func body(content: Content) -> some View {
        content
            .modifier(FactsReader(facts: facts, topic: topic, running: running))
            .fullScreenCover(isPresented: $viewingChanges, onDismiss: { changedFile = nil }) {
                if let topic { ChangesScreen(topic: topic, file: changedFile).environment(model) }
            }
            .sheet(isPresented: $picturing) {
                if let topic { ChatPictureSheet(topic: topic).environment(model) }
            }
            .sheet(item: $inspecting, onDismiss: { facts.read(model, topic: topic) }) { page in
                if let topic { AgentInfoSheet(topic: topic, page: page).environment(model) }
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
            .modifier(StopDialogs(topic: topic, info: info, confirmStop: $confirmStop, confirmForceStop: $confirmForceStop))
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


/// Reads the agent's model and context as a chat opens and as its turns end.
private struct FactsReader: ViewModifier {
    @Environment(AppModel.self) private var model
    let facts: ChatFacts
    let topic: String?
    let running: Bool

    func body(content: Content) -> some View {
        content
            .task(id: topic) { facts.read(model, topic: topic) }
            .onChange(of: running) { _, running in if !running { facts.read(model, topic: topic) } }
    }
}


/// The chat's rename alert, stop clock and restart question.
struct ChatAlerts: ViewModifier {
    let topic: String
    let title: String
    let stoppingMs: Int64?
    @Binding var renaming: Bool
    @Binding var stopNow: Date
    @Binding var restartAsking: String?

    func body(content: Content) -> some View {
        content
            .modifier(RenameAlert(topic: topic, title: title, isPresented: $renaming))
            .modifier(StopTicker(stoppingMs: stoppingMs, now: $stopNow))
            .modifier(RestartConfirmation(topic: $restartAsking))
    }
}
