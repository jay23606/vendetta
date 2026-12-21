import SwiftUI
import VendettaKit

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

struct ChatDialogs: ViewModifier {
    @Environment(AppModel.self) private var model
    let topic: String?
    let title: String
    let info: Topic?
    @Binding var picturing: Bool
    @Binding var inspecting: Bool
    @Binding var viewingChanges: Bool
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
            .fullScreenCover(isPresented: $viewingChanges) {
                if let topic { ChangesScreen(topic: topic).environment(model) }
            }
            .sheet(isPresented: $picturing) {
                if let topic { ChatPictureSheet(topic: topic).environment(model) }
            }
            .sheet(isPresented: $inspecting, onDismiss: { facts.read(model, topic: topic) }) {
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


