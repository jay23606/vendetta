import VendettaKit
import SwiftUI
import UIKit

/// How many agents ask, wait for an approval, and run, and how many tasks are due, from
/// counts the app already has: the Inbox tab's badge counts the first two.
enum HomeStatus {
    struct Counts: Equatable {
        var asking = 0, approvals = 0, running = 0, due = 0
        var any: Bool { asking + approvals + running + due > 0 }
    }

    /// The Overview's Needs you lane, split, and its Working lane, as the
    /// server counts them for the Overview and the status Live Activity.
    struct Lanes: Equatable {
        var asking: Int, approvals: Int, working: Int
    }

    @MainActor static func counts(_ model: AppModel) -> Counts {
        counts(
            lanes: model.homeLanes, states: model.homeListing.topics.values.map(\.state),
            due: model.homeListing.personalHub ? due(model.tasks) : 0)
    }

    /// From the Overview's lanes when the server sends them, so the bar agrees
    /// with the Overview and the status Live Activity; until then from the
    /// chats' states, starting agents working as the Overview counts them.
    static func counts(lanes: Lanes?, states: [AgentState], due: Int) -> Counts {
        if let lanes {
            return Counts(asking: lanes.asking, approvals: lanes.approvals, running: lanes.working, due: due)
        }
        return Counts(
            asking: states.filter { $0 == .question }.count,
            approvals: states.filter { $0 == .approval }.count,
            running: states.filter(\.working).count,
            due: due)
    }

    /// Open tasks whose deadline is today or has passed.
    static func due(_ tasks: TaskList?, now: Date = .now) -> Int {
        guard let tasks, tasks.available else { return 0 }
        let calendar = Calendar.current
        guard let tomorrow = calendar.date(byAdding: .day, value: 1, to: calendar.startOfDay(for: now)) else { return 0 }
        return tasks.tasks.filter { task in
            task.status != .done && task.status != .canceled && (task.deadline?.end.map { $0 < tomorrow } ?? false)
        }.count
    }
}

/// Vendetta's activity history, like the TUI's: live agents first, then exited
/// conversations newest first, and the muted agents below them in the same
/// order. Live ones open their chat; exited ones resume.
struct HistoryList: View {
    @Environment(AppModel.self) private var model
    var query: String
    @State private var resuming: HistoryEntry?
    @State private var deleting: AgentDeletion?

    var body: some View {
        let entries = model.history.filter { $0.matches(query) }.map(model.shown)
        // The unmuted on top; the muted below, as the owner cares less how they go.
        let (live, exited, muted) = HistoryEntry.sections(entries)
        let projects = Array(Set((live + muted.filter { !$0.exited }).map(\.project))).sorted()
        List {
            if !model.historyLoaded && model.history.isEmpty {
                Section { ForEach(0..<5, id: \.self) { _ in SkeletonRow() } }.quietListRows()
            } else if let error = model.historyError, model.history.isEmpty {
                ContentUnavailableView("History Unavailable", systemImage: "clock.badge.exclamationmark", description: Text(error))
                    .quietListRows()
            } else if entries.isEmpty && !query.isEmpty {
                ContentUnavailableView.search(text: query).quietListRows()
            } else if entries.isEmpty {
                ContentUnavailableView(
                    "No History Yet", systemImage: "clock",
                    description: Text("Conversations appear here once Vendetta sees them."))
                    .quietListRows()
            }
            Group {
                if !live.isEmpty {
                    Section { ForEach(live) { row($0) } } header: { header("Live", count: live.count) }
                }
                if !exited.isEmpty {
                    Section { ForEach(exited) { row($0) } } header: { header("Ended", count: exited.count) }
                }
                if !muted.isEmpty {
                    Section { ForEach(muted) { row($0) } } header: { header("Muted", count: muted.count) }
                        .accessibilityIdentifier("history-muted")
                }
            }
            .quietListRows()
        }
        .listStyle(.plain)
        .quietListSurface()
        // As dense as the chat list: headers sit right on their rows.
        .listSectionSpacing(0)
        .environment(\.defaultMinListHeaderHeight, 0)
        .environment(\.defaultMinListRowHeight, 0)
        .refreshable {
            await model.refreshHistory()
        }
        .task(id: model.link == .online) {
            // Opened before the connection, as at launch, it waits for it; once loaded,
            // pull-to-refresh and historySoon keep it current without refetching on every flip.
            guard model.link == .online, !model.historyLoaded || model.historyError != nil else { return }
            await model.refreshHistory()
        }
        // The board gives each project its colour; read it when one shown has none.
        .task(id: "\(model.link == .online)|\(projects)") { await model.readColors(for: projects) }
        .confirmationDialog(
            "Resume \(resuming?.title ?? "")?", isPresented: Binding(get: { resuming != nil }, set: { if !$0 { resuming = nil } }),
            titleVisibility: .visible
        ) {
            if let entry = resuming {
                Button("Resume") { Task { await model.resume(entry) } }
            }
        } message: {
            Text(model.resumeWording(resuming?.project))
        }
        .confirmationDialog(
            deleting.map { AgentDeletion.question([$0]) } ?? "",
            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), titleVisibility: .visible
        ) {
            if let deletion = deleting {
                Button("Delete", role: .destructive) { Task { await model.delete([deletion]) } }
            }
        } message: {
            Text(AgentDeletion.message(deleting.map { [$0] } ?? []))
        }
    }

    /// A conversation to keep: one with a key, or a chat here; never the Master's.
    private func canKeep(_ entry: HistoryEntry) -> Bool {
        let chat = entry.topic.flatMap { model.listing.topics[$0] }
        if chat?.master == true { return false }
        return chat != nil || !entry.conversationKey.isEmpty
    }

    private func askToDelete(_ entry: HistoryEntry) {
        deleting = AgentDeletion(entry: entry)
    }

    /// A quiet section label, like the chat list's project headers.
    private func header(_ title: String, count: Int) -> some View {
        ListLabel(title, count: count).padding(.top, Quiet.Metrics.labelAbove).quietHeaderSurface()
    }

    private func row(_ entry: HistoryEntry) -> some View {
        // One this device is resuming opens its chat, if any, rather than resuming again.
        let exited = model.shownState(entry) == .exited
        return TagTapButton {
            if let topic = entry.topic, model.listing.topics[topic] != nil, !exited {
                model.show(.topic(topic))
            } else if exited {
                resuming = entry
            } else if let topic = entry.topic, model.listing.topics[topic] != nil {
                model.show(.topic(topic))
            }
        } label: {
            HistoryRow(entry: entry)
        }
        .buttonStyle(.plain)
        .listRowInsets(TopicRow.insets)
        .swipeActions(edge: .trailing) {
            if exited {
                Button { resuming = entry } label: { Label("Resume", systemImage: "play.fill") }.tint(Quiet.live)
                Button { askToDelete(entry) } label: { Label("Delete", systemImage: "trash") }.tint(Quiet.alarm)
            }
            if canKeep(entry) {
                let kept = model.shown(entry).kept
                Button { Task { await model.setKept(entry, !kept) } } label: {
                    kept ? Label("Don’t Keep", systemImage: "bookmark.slash") : Label("Keep", systemImage: "bookmark")
                }
                .tint(Quiet.muted)
            }
        }
        .contextMenu {
            if exited {
                Button { resuming = entry } label: { Label("Resume", systemImage: "play.fill") }
            }
            if let topic = entry.topic, model.listing.topics[topic] != nil {
                Button { model.show(.topic(topic)) } label: { Label("Open Chat", systemImage: "bubble.left") }
            }
            ManagerMenuItems(topic: entry.topic.flatMap { model.listing.topics[$0] })
            if canKeep(entry) {
                let kept = model.shown(entry).kept
                Button { Task { await model.setKept(entry, !kept) } } label: {
                    kept ? Label("Don’t Keep", systemImage: "bookmark.slash") : Label("Keep", systemImage: "bookmark")
                }
                .disabled(model.keeping.contains(model.keepKey(entry)) || model.deletingAgents.contains(entry.id))
                .accessibilityIdentifier("history-keep")
            }
            if exited {
                Button(role: .destructive) { askToDelete(entry) } label: { Label("Delete…", systemImage: "trash") }
            }
        }
    }
}

struct HistoryRow: View {
    @Environment(AppModel.self) private var model
    let entry: HistoryEntry

    var body: some View {
        let state = model.shownState(entry)
        let exited = state == .exited
        let entry = model.shown(entry)
        let topic = entry.topic.flatMap { model.listing.topics[$0] }
        AgentRow(
            topic: topic, title: entry.title, state: state, picture: entry.picture, place: PlacePart.of(sandbox: entry.sandbox, project: entry.project), provider: entry.provider
        ) {
            KeptMark(kept: entry.kept, ephemeral: entry.ephemeral)
            if model.keeping.contains(model.keepKey(entry)) {
                Spinner(color: Quiet.muted, lineWidth: 1.5).frame(width: 11, height: 11)
                    .accessibilityLabel(RowLook.words.keeping(kept: entry.kept))
            }
            if entry.muted { MutedMark() }
            // Its chat's activity, as the list counts it; without a chat, what history gives. One still starting has none yet.
            let active = topic.map { Date(timeIntervalSince1970: Double(model.listing.lastActive($0)) / 1000) } ?? entry.updated
            if active.timeIntervalSince1970 > 0 {
                TimelineView(.periodic(from: .now, by: 60)) { context in
                    Text(Spans.ago(active, now: context.date))
                        .font(Quiet.Fonts.time).foregroundStyle(Quiet.muted).fixedSize()
                }
            }
            if entry.deletesMs != nil {
                Text("·").font(Quiet.Fonts.time).foregroundStyle(Quiet.faint).accessibilityHidden(true)
                DeletesIn(deletesMs: entry.deletesMs, font: Quiet.Fonts.time)
            }
        } detail: {
            if model.deletingAgents.contains(entry.id) {
                Spinner(color: Quiet.alarm, lineWidth: 1.5).frame(width: 13, height: 13)
                    .accessibilityLabel(RowLook.words.deleting)
            } else if exited {
                Text("Resume").fontWeight(.medium).foregroundStyle(Quiet.ink2)
            }
        }
        .padding(.vertical, Quiet.Metrics.rowPad)
        .rowRule()
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityValue(state.label)
        .accessibilityHint(exited ? "Resumes this conversation" : "Opens its chat")
    }
}

/// Starts an agent in any project, including ones without agents right now,
/// or a manager: an agent with a team of others and the owner's request.
/// What it runs with comes first, then the projects, most recently used
/// first and searched from the bar that always shows.
struct NewAgentSheet: View {
    enum Kind: String, CaseIterable, Identifiable {
        case agent = "Agent", manager = "Manager"
        var id: Self { self }
    }

    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var typeSize
    var project: String?
    /// Called once the agent is on its way.
    var started: () -> Void
    @State private var kind: Kind
    /// A new manager's team, by chat.
    @State private var team: [String]
    /// What the owner asks a new manager to do.
    @State private var request = ""
    /// The project a new manager starts in, chosen before starting it.
    @State private var chosen: String?
    /// The place picked for the chosen project; nil is its default.
    @State private var chosenPlace: String?
    @State private var pickingPlace = false
    @State private var query = ""
    /// The projects the query finds, found as either changes.
    @State private var search = ProjectSearch()
    @State private var provider = ""
    /// The model and effort chosen; nil leaves the provider's own.
    @State private var pick = LaunchPick()
    /// The login picked (a `LaunchLogin` id); nil takes the row's preselected one.
    @State private var login: String?
    /// What a new manager's agents of its provider run with; nil leaves the config's.
    @State private var teamPick = LaunchPick()
    @State private var typingModel = false
    /// The model being typed is the team's, not the agent's own.
    @State private var typingTeam = false
    @State private var typedModel = TypedModel()
    /// The projects show past the first few once asked.
    @State private var allProjects = false
    /// Opened from a project, the sheet offers it alone until asked for others.
    @State private var otherProjects: Bool
    private let here: Bool
    @State private var starting: String?

    /// The projects the list shows before "Show all".
    static let firstProjects = 5

    /// `manager` opens on Manager with `members` as its team.
    /// `here` opens it from that project, which it offers alone.
    init(
        project: String? = nil, manager: Bool = false, members: [String] = [], here: Bool = false,
        started: @escaping () -> Void = {}
    ) {
        self.project = project
        self.started = started
        self.here = here && project != nil
        _otherProjects = State(initialValue: !(here && project != nil))
        _kind = State(initialValue: manager ? .manager : .agent)
        _team = State(initialValue: members)
    }

    var body: some View {
        let managing = kind == .manager
        NavigationStack {
            List {
                Group { advanced(managing: managing) }.quietFormRows()
            }
            .quietForm()
            .listSectionSpacing(.compact)
            .scrollDismissesKeyboard(.interactively)
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search projects")
            .onChange(of: query, initial: true) { search.query = query }
            .onChange(of: launchProjects, initial: true) { search.projects = launchProjects }
            .navigationTitle(managing ? "New manager" : "New agent")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                // A manager always waits for Start; an agent does when its project was named,
                // or once a project that asks where is chosen.
                if managing || project != nil || chosenSession?.offersPlaces == true {
                    ToolbarItem(placement: .confirmationAction) {
                        let session = launchProjects.first { $0.name == chosen }
                        Button {
                            guard let session else { return }
                            if managing { startManager(session) } else { start(session) }
                        } label: {
                            if starting != nil { ProgressView() } else { Text("Start") }
                        }
                        .fontWeight(.semibold)
                        .disabled(session == nil || starting != nil || placeRefuses || harnessRefuses)
                        .accessibilityLabel(session.map { "Start the \(managing ? "manager" : "agent") in \($0.name)" } ?? "Start")
                        .accessibilityIdentifier(managing ? "start-manager" : "start-agent")
                    }
                }
            }
            .onChange(of: provider) { old, new in
                let options = model.launchOptions
                // A harness the place refuses takes no pick, wherever a menu lets it through.
                if options?.harnessDenied(new, place: placeName) != nil, options?.harnessDenied(old, place: placeName) == nil {
                    provider = old
                    return
                }
                pick = pick.kept(from: options?.choices(for: old), to: options?.choices(for: new))
                teamPick = teamPick.kept(from: options?.choices(for: old), to: options?.choices(for: new))
                // Another harness starts on its own default login.
                login = nil
            }
            // Another place re-grays: a harness or login it refuses gives way to the default allowed one.
            .onChange(of: PlacementKey(place: placeName, options: model.launchOptions != nil), initial: true) {
                guard let options = model.launchOptions, !inSandbox else { return }
                provider = options.allowedProvider(provider, place: placeName)
                if options.loginRow(provider, place: placeName).refuses(login) { login = nil }
            }
            // Models follow the login: one the picked login does not run gives way to Default.
            .onChange(of: pickedLogin) {
                guard let options = model.launchOptions, let id = pick.model, options.choices(for: provider)?.suggests(id) == true
                else { return }
                if options.choices(for: provider, on: pickedLogin)?.suggests(id) != true { pick.model = nil }
            }
            .alert(typingTeam ? "Other Team Model" : "Other Model", isPresented: $typingModel) {
                TextField("Model", text: $typedModel.text)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                Button("Use") {
                    guard let typed = typedModel.model else { return }
                    if typingTeam { teamPick.model = typed } else { pick.model = typed }
                }
                .disabled(typedModel.model == nil)
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Any model \(model.harnessName(effectiveProvider)) takes: one word, as its --model flag names it.")
            }
            .task {
                // A manager starts where the first of its team runs, unless a project was named.
                chosen = project ?? team.first.flatMap { model.listing.topics[$0] }.map(model.listing.projectName)
                await model.refreshProjects()
            }
            // Another project starts on its own default.
            .onChange(of: chosen) { chosenPlace = nil }
            .sheet(isPresented: $pickingPlace) {
                if let session = chosenSession, let place = session.place(chosenPlace) {
                    PlacePickerSheet(project: session, chosen: place.place) { picked in
                        chosenPlace = picked == session.defaultPlace ? nil : picked
                    }
                    .presentationDetents([.medium, .large])
                }
            }
        }
    }

    /// The sheet's sections: type, project, host, what it runs on, and a manager's request and team.
    @ViewBuilder
    private func advanced(managing: Bool) -> some View {
        Section {
            Picker("Type", selection: $kind) {
                ForEach(Kind.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("new-agent-type")
            .listRowBackground(Color.clear)
            .listRowInsets(EdgeInsets(top: 0, leading: 0, bottom: 8, trailing: 0))
        }
        projectSection
        placeSection
        if !managing {
            Section {
                launchChoices
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets())
            }
        } else {
            Section {
                launchChoices
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: 0, leading: 0, bottom: 8, trailing: 0))
                teamChoices
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets())
            } footer: {
                Text(
                    "A manager runs other agents in its project for you, with standing instructions like the Master's and your request. "
                        + "The agents it starts run on the team model and effort unless it picks others.")
            }
            Section {
                TextField("What should the team get done? Optional.", text: $request, axis: .vertical)
                    .lineLimit(3...8)
                    .accessibilityIdentifier("manager-request")
            } header: {
                ListLabel("Request")
            }
            Section {
                if team.isEmpty {
                    Text("No agents yet: it can start its own.").foregroundStyle(Quiet.ink2)
                }
                ForEach(team, id: \.self) { member($0) }
                    .onDelete { team.remove(atOffsets: $0) }
            } header: {
                ListLabel("Team", count: team.count)
            }
        }
    }

    /// Chats, then the server's projects.
    private var launchProjects: [ProjectSession] { ProjectSession.launchable(model.projects) }

    /// The project chosen, before Start.
    private var chosenSession: ProjectSession? { launchProjects.first { $0.name == chosen } }

    /// Whether the chosen project's place refuses the start, which then waits for another.
    private var placeRefuses: Bool {
        guard let session = chosenSession, session.group == nil, let place = session.place(chosenPlace)
        else { return false }
        return !session.view(place).starts
    }

    /// Whether that place refuses the harness; the note under the choices says why.
    private var harnessRefuses: Bool {
        !inSandbox && model.launchOptions?.harnessDenied(provider, place: placeName) != nil
    }

    /// The computer the chosen project's agent starts on, which opens the
    /// project's places where it has several.
    @ViewBuilder
    private var placeSection: some View {
        if let session = chosenSession {
            Section {
                HostRow(project: session, place: session.group == nil ? session.place(chosenPlace) : nil, sandbox: inSandbox(session)) {
                    pickingPlace = true
                }
                .disabled(starting != nil)
            } header: {
                ListLabel("Host")
            }
        }
    }

    /// The place the chosen project's agent starts on, which placement rules
    /// read; nil with no project chosen, or one at another person's.
    private var placeName: String? {
        guard let session = chosenSession, session.group == nil else { return nil }
        return session.place(chosenPlace)?.place
    }

    /// That place's computer by name, when known.
    private var hostName: String? {
        guard let session = chosenSession else { return model.ownWorkerName }
        return model.hostWords(session.group == nil ? session.place(chosenPlace) : nil, in: session).name
    }

    /// The chosen harness's Login row on the chosen place; none in a sandbox
    /// project, whose logins its Sharing decides.
    private var loginRow: LoginRow? {
        guard !inSandbox, let options = model.launchOptions else { return nil }
        let row = options.loginRow(provider, place: placeName, host: hostName)
        return row.logins.isEmpty ? nil : row
    }

    /// The login a start takes.
    private var pickedLogin: LaunchLogin? { loginRow?.login(login) }

    /// The provider the choices are for: the chosen one, or the default.
    private var effectiveProvider: String {
        if inSandbox { return model.sandboxProvider(provider) ?? "" }
        return provider.isEmpty ? (model.launchOptions?.defaultProvider ?? "") : provider
    }

    /// The chosen project's agents run in a sandbox, which runs only the harnesses with `sandboxes`.
    private var inSandbox: Bool { chosenSession.map(inSandbox(_:)) ?? false }

    /// A project in a sandbox: a sandbox project of this person's, or one
    /// another person shares, which is always a sandbox project at theirs.
    private func inSandbox(_ session: ProjectSession) -> Bool {
        session.group != nil || model.isSandboxProject(session.name)
    }

    /// A project in a sandbox, while a harness sandboxes do not run is picked.
    private func sandboxRefuses(_ session: ProjectSession) -> Bool {
        inSandbox(session) && !provider.isEmpty && !model.harnesses.has(provider, "sandboxes")
    }

    /// The provider a launch in `session` names: in a sandbox, one it runs.
    private func provider(for session: ProjectSession) -> String? {
        inSandbox(session) ? model.sandboxProvider(provider) : (provider.isEmpty ? nil : provider)
    }

    /// Provider, model, and effort, side by side so the projects stay in view.
    @ViewBuilder
    private var launchChoices: some View {
        let options = model.launchOptions
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(alignment: .top, spacing: 8))
        layout {
            LaunchChoice(
                title: "Harness", value: effectiveProvider.isEmpty ? "Default" : model.harnessName(effectiveProvider),
                provider: effectiveProvider, id: "new-agent-provider"
            ) {
                Picker("Harness", selection: $provider) {
                    // Those are all a sandbox offers, the one it would run marked as chosen.
                    if inSandbox {
                        ForEach(model.harnesses.inSandboxes.map(\.id), id: \.self) {
                            ProviderIcon.item($0, in: model).tag($0 == effectiveProvider ? provider : $0)
                        }
                    } else {
                        HarnessItems(options: options, place: placeName)
                    }
                }
            }
            .id(model.logos.generation)
            .task(id: model.harnesses) { model.logos.want(model.harnesses.launchable, dark: scheme == .dark) }
            if let loginRow, loginRow.logins.count > 1 {
                LoginChoice(row: loginRow, picked: $login) { value, items in
                    LaunchChoice(title: "Login", value: value, id: "new-agent-login") { items }
                }
            }
        }
        if let options, !inSandbox {
            let notes = options.placementNotes(provider, place: placeName, host: hostName, name: model.harnessName)
            if !notes.isEmpty {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(notes, id: \.self) { Text($0) }
                }
                .font(Quiet.Fonts.meta)
                .foregroundStyle(Quiet.ink2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 4)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("new-agent-placement")
            }
        }
        if let choices = options?.choices(for: inSandbox ? effectiveProvider : provider, on: pickedLogin) {
            layout {
                ModelChoice(title: "Model", id: "new-agent-model", choices: choices, model: $pick.model) {
                    typeModel(pick.model, of: choices, team: false)
                }
                if !choices.efforts.isEmpty {
                    EffortChoice(title: "Effort", id: "new-agent-effort", choices: choices, effort: $pick.effort)
                }
            }
        }
    }

    /// A new manager's team model and effort for the provider chosen above,
    /// each unset showing the config's.
    @ViewBuilder
    private var teamChoices: some View {
        if let options = model.launchOptions, let choices = options.choices(for: inSandbox ? effectiveProvider : provider) {
            // The project's workflows decide Default.
            let team = options.team(choices, in: chosen ?? project)
            let layout = typeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(alignment: .top, spacing: 8))
            layout {
                ModelChoice(
                    title: "Team model", id: "new-agent-team-model", choices: choices, fallback: team.model,
                    model: $teamPick.model
                ) {
                    typeModel(teamPick.model, of: choices, team: true)
                }
                if !choices.efforts.isEmpty {
                    EffortChoice(
                        title: "Team effort", id: "new-agent-team-effort", choices: choices, fallback: team.effort,
                        effort: $teamPick.effort)
                }
            }
        }
    }

    /// Asks for a model the provider does not suggest, starting from one typed before.
    private func typeModel(_ current: String?, of choices: LaunchChoices, team: Bool) {
        typedModel.text = current.flatMap { choices.suggests($0) ? nil : $0 } ?? ""
        typingTeam = team
        typingModel = true
    }

    /// The projects, best matches first while searching, else most recently
    /// used first with a named project at the top. An agent starts at a tap,
    /// or Start starts it in the named project; a manager's project is chosen,
    /// and Start starts it.
    @ViewBuilder
    private var projectSection: some View {
        let managing = kind == .manager
        // A project is chosen for a manager, for an agent whose project was named,
        // and once one that asks where is chosen.
        let picking = managing || project != nil || chosenSession?.offersPlaces == true
        let state = model.listing
        let live = Dictionary(grouping: state.topics.values.filter { !$0.master && $0.state != .exited }, by: state.projectName)
            .mapValues(\.count)
        let found: [ProjectSession] = {
            let found = search.found
            // From a project: that one alone, unless the owner looks further.
            if !otherProjects, query.isEmpty, let project, let named = found.first(where: { $0.name == project }) {
                return [named]
            }
            guard query.isEmpty, let project, let named = found.firstIndex(where: { $0.name == project }) else { return found }
            var ordered = found
            ordered.insert(ordered.remove(at: named), at: 0)
            return ordered
        }()
        // What it runs on follows, so the list starts short.
        let short = query.isEmpty && !allProjects && found.count > Self.firstProjects + 1
        let shown: [ProjectSession] = {
            guard short else { return found }
            var first = Array(found.prefix(Self.firstProjects))
            if let picked = found.first(where: { $0.name == chosen }), !first.contains(picked) { first.append(picked) }
            return first
        }()
        Section {
            // Chats needs no list; the server's projects follow it once listed.
            if !model.projectsLoaded && query.trimmingCharacters(in: .whitespaces).isEmpty {
                if let error = model.projectsError {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(error).foregroundStyle(Quiet.ink2)
                        Button("Try Again") { Task { await model.refreshProjects() } }
                    }
                    .accessibilityIdentifier("new-agent-projects-error")
                } else {
                    ProgressView().frame(maxWidth: .infinity)
                }
            } else if found.isEmpty {
                Text("No project matches “\(query.trimmingCharacters(in: .whitespaces))”.")
                    .foregroundStyle(Quiet.ink2)
            }
            ForEach(shown) { session in
                Button {
                    if managing || session.offersPlaces {
                        Haptics.select()
                        chosen = session.name
                    } else {
                        start(session)
                    }
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: "folder").font(.system(size: 16)).foregroundStyle(Quiet.ink2).frame(width: Quiet.Metrics.icon)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(session.name).font(Quiet.Fonts.rowTitle).foregroundStyle(Quiet.ink).lineLimit(1)
                            Text(model.startsOn(session))
                                .font(Quiet.Fonts.meta).foregroundStyle(Quiet.ink2).lineLimit(1).truncationMode(.middle)
                        }
                        Spacer(minLength: 4)
                        if let count = live[session.name], count > 0 {
                            Text(count == 1 ? "1 agent" : "\(count) agents")
                                .font(Quiet.Fonts.time)
                                .foregroundStyle(Quiet.ink2)
                        }
                        if sandboxRefuses(session) {
                            // Its sandbox runs only the harnesses with `sandboxes`.
                            Text(model.sandboxOnly).font(Quiet.Fonts.meta).foregroundStyle(Quiet.muted)
                        } else if starting == session.id && !managing {
                            ProgressView()
                        } else if here && !managing && session.name == project && !session.offersPlaces {
                            Text("Start").font(Quiet.Fonts.rowTitleUnread).foregroundStyle(Quiet.ink)
                        } else if picking && chosen == session.name {
                            Image(systemName: "checkmark").font(.system(size: 15, weight: .semibold)).foregroundStyle(Quiet.ink)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .disabled(starting != nil || sandboxRefuses(session))
                .accessibilityAddTraits(picking && chosen == session.name ? .isSelected : [])
                .accessibilityHint(
                    managing || session.offersPlaces ? "Chooses this project" : "Starts an agent in this project")
                .accessibilityIdentifier("new-agent-project-\(session.id)")
            }
            if !otherProjects && query.isEmpty {
                Button {
                    Haptics.select()
                    withAnimation(.snappy) { otherProjects = true }
                } label: {
                    Label("Another Project…", systemImage: "folder")
                        .font(Quiet.Fonts.rowTitle)
                }
                .accessibilityIdentifier("new-agent-other-projects")
            }
            if short {
                Button {
                    Haptics.select()
                    withAnimation(.snappy) { allProjects = true }
                } label: {
                    Label("Show all \(found.count) projects", systemImage: "chevron.down")
                        .font(Quiet.Fonts.rowTitle)
                }
                .accessibilityIdentifier("new-agent-all-projects")
            }
        } header: {
            let named = launchProjects.first { $0.name == chosen }?.name
            if managing {
                ListLabel("Project · \(named ?? "choose one")")
            } else if !otherProjects && query.isEmpty {
                ListLabel("Project")
            } else if picking, let named {
                ListLabel(query.isEmpty ? "Project · \(named), or tap another" : "Project")
            } else {
                ListLabel(query.isEmpty ? "Project · tap to start" : "Project")
            }
        }
    }

    private func member(_ id: String) -> some View {
        let topic = model.listing.topics[id]
        let title = model.listing.displayName(id)
        return HStack(spacing: 12) {
            if let topic {
                AgentRow(topic: topic, title: title) { EmptyView() }
            } else {
                Text(title).font(Quiet.Fonts.rowTitle).foregroundStyle(Quiet.ink).lineLimit(1)
            }
            Spacer(minLength: 4)
            Button {
                Haptics.select()
                withAnimation(.quietMotion) { team.removeAll { $0 == id } }
            } label: {
                Image(systemName: "minus.circle.fill").font(.title3).foregroundStyle(Quiet.alarm)
            }
            .buttonStyle(.borderless)
            .accessibilityLabel("Remove \(title) from the team")
        }
        .accessibilityIdentifier("team-\(id)")
    }

    /// Vendetta answers at once with the new chat, which opens and shows the start.
    private func start(_ session: ProjectSession) {
        starting = session.id
        Task {
            let started = await model.startAgent(
                in: session, place: session.name == chosen ? chosenPlace : nil, provider: provider(for: session), pick: pick,
                login: pickedLogin?.wire)
            guard starting == session.id else { return }
            starting = nil
            if started {
                self.started()
                dismiss()
            }
        }
    }

    /// A manager's chat opens at once too, and shows its start until it took its brief.
    private func startManager(_ session: ProjectSession) {
        starting = session.name
        Task {
            let started = await model.startAgent(
                in: session, place: session.name == chosen ? chosenPlace : nil, provider: provider(for: session), pick: pick,
                login: pickedLogin?.wire,
                manager: true, members: team,
                task: request, team: teamPick)
            guard starting == session.name else { return }
            starting = nil
            if started {
                self.started()
                dismiss()
            }
        }
    }
}

/// The harnesses a new agent can run, Default first, each one the chosen
/// place refuses grayed with why, for a harness picker's items.
struct HarnessItems: View {
    @Environment(AppModel.self) private var model
    var options: LaunchOptions?
    var place: String?

    var body: some View {
        let refused = options?.harnessDenied("", place: place)
        MenuItemText(title: options.map { "Default (\(model.harnessName($0.defaultProvider)))" } ?? "Default", detail: refused)
            .tag("")
            .disabled(refused != nil)
        ForEach(options?.providers.map(\.provider) ?? model.harnesses.launchable.map(\.id), id: \.self) { id in
            let reason = options?.harnessDenied(id, place: place)
            ProviderIcon.item(id, in: model, detail: reason).tag(id).disabled(reason != nil)
        }
    }
}

/// The login a new agent runs on, in the menu `menu` makes of the picked
/// one's name and the items: each login the harness can run on, those the
/// place refuses grayed with why.
struct LoginChoice<Menu: View>: View {
    var row: LoginRow
    @Binding var picked: String?
    var menu: (String, AnyView) -> Menu

    var body: some View {
        let current = row.login(picked)
        menu(current?.label ?? "None allowed here", AnyView(
            Picker("Login", selection: Binding(get: { current?.id ?? "" }, set: { picked = $0 })) {
                ForEach(row.logins) { login in
                    MenuItemText(title: login.label, detail: login.reason).tag(login.id).disabled(login.denied)
                }
            }))
    }
}

/// Where the chosen place and launch options stand, so a change of either re-grays.
struct PlacementKey: Equatable {
    var place: String?
    var options: Bool
}

/// One of a new agent's choices as a compact menu: what it is, above what is chosen.
struct LaunchChoice<Items: View>: View {
    var title: String
    var value: String
    /// A provider whose mark leads the value.
    var provider: String? = nil
    var id: String
    @ViewBuilder var items: Items

    var body: some View {
        Menu {
            items
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(Quiet.Fonts.meta)
                    .foregroundStyle(Quiet.muted)
                HStack(spacing: 4) {
                    if let provider, !provider.isEmpty { ProviderIcon(provider: provider, size: 14).accessibilityHidden(true) }
                    Text(value).lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.up.chevron.down").font(.system(size: 10, weight: .semibold)).foregroundStyle(Quiet.muted)
                }
                .font(Quiet.Fonts.rowTitle)
                .foregroundStyle(Quiet.ink)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Quiet.paper2, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .contentShape(Rectangle())
        }
        .accessibilityLabel(title)
        .accessibilityValue(value)
        .accessibilityIdentifier(id)
    }
}

/// A model menu: Default, named after `fallback` when there is one, the
/// provider's suggested models, one typed before, and Other… to type one.
struct ModelChoice: View {
    var title: String
    var id: String
    var choices: LaunchChoices
    var fallback: String?
    @Binding var model: String?
    var other: () -> Void

    var body: some View {
        let unset = LaunchPick.defaultLabel(fallback)
        LaunchChoice(title: title, value: model.map(choices.name) ?? unset, id: id) {
            Picker(title, selection: $model) {
                Text(unset).tag(String?.none)
                ForEach(choices.models, id: \.id) { Text($0.name).tag(Optional($0.id)) }
                if let typed = model, !choices.suggests(typed) {
                    Text(choices.name(typed)).tag(Optional(typed))
                }
            }
            Button(action: other) {
                Label("Other…", systemImage: "keyboard")
            }
        }
    }
}

/// An effort menu: Default, named after `fallback` when there is one, and
/// the provider's efforts, lowest first.
struct EffortChoice: View {
    var title: String
    var id: String
    var choices: LaunchChoices
    var fallback: String?
    @Binding var effort: String?

    var body: some View {
        let unset = LaunchPick.defaultLabel(fallback)
        LaunchChoice(title: title, value: effort ?? unset, id: id) {
            Picker(title, selection: $effort) {
                Text(unset).tag(String?.none)
                ForEach(choices.efforts, id: \.self) { Text($0).tag(Optional($0)) }
            }
        }
    }
}

/// What the agents a manager starts run with, for every provider it can
/// start: each model and effort from the manager's own choices, unset showing
/// the config's. A change sends that provider's whole pair and shows the
/// worker's answer; a refusal says why and shows the old values again.
struct TeamChoicesSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var typeSize
    let topic: String
    @State private var editor = TeamChoiceEditor()
    @State private var failure: String?
    @State private var typingModel = false
    /// The provider whose model is being typed; kept past the alert's closing,
    /// which comes before its button's action.
    @State private var typingFor = ""
    @State private var typedModel = TypedModel()

    var body: some View {
        let name = model.listing.displayName(topic)
        NavigationStack {
            List {
                if editor.saved != nil, let options = model.launchOptions {
                    // Its project's workflows decide Default.
                    let project = model.state.topics[topic]?.group.flatMap { model.state.groups[$0]?.name }
                    ForEach(options.providers, id: \.provider) { choices in
                        provider(
                            choices, team: options.team(choices, in: project),
                            last: choices.provider == options.providers.last?.provider, manager: name)
                    }
                } else if let failure {
                    ContentUnavailableView(
                        "Couldn't Read the Team's Choices", systemImage: "exclamationmark.triangle", description: Text(failure))
                } else {
                    ProgressView().frame(maxWidth: .infinity).listRowBackground(Color.clear)
                }
            }
            .quietForm()
            .listSectionSpacing(.compact)
            // Below the bar, clear of its buttons; the app's own toasts are under this sheet.
            .overlay(alignment: .top) { ToastView() }
            .navigationTitle("Team Model & Effort")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .principal) {
                    VStack(spacing: 0) {
                        Text("Team Model & Effort").font(.headline).lineLimit(1).minimumScaleFactor(0.7)
                        if !typeSize.isAccessibilitySize {
                            Text(name).font(Quiet.Fonts.meta).foregroundStyle(Quiet.muted).lineLimit(1)
                        }
                    }
                    .dynamicTypeSize(...DynamicTypeSize.xLarge)
                    .accessibilityElement(children: .combine)
                }
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .alert("Other Team Model", isPresented: $typingModel) {
                TextField("Model", text: $typedModel.text)
                    .autocorrectionDisabled()
                    .textInputAutocapitalization(.never)
                Button("Use") {
                    if let typed = typedModel.model {
                        change(typingFor, LaunchPick(model: typed, effort: editor.shown(typingFor).effort))
                    }
                }
                .disabled(typedModel.model == nil)
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Any model \(model.harnessName(typingFor)) takes: one word, as its --model flag names it.")
            }
            .task { await load() }
        }
    }

    /// One provider's model and effort, side by side; the last says what they are for.
    private func provider(_ choices: LaunchChoices, team: WireLaunchChoice, last: Bool, manager: String) -> some View {
        let name = choices.provider
        let shown = editor.shown(name)
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(spacing: 8)) : AnyLayout(HStackLayout(alignment: .top, spacing: 8))
        return Section {
            layout {
                ModelChoice(
                    title: "Model", id: "team-model-\(name)", choices: choices, fallback: team.model,
                    model: Binding { editor.shown(name).model } set: { change(name, LaunchPick(model: $0, effort: editor.shown(name).effort)) }
                ) {
                    typedModel.text = shown.model.flatMap { choices.suggests($0) ? nil : $0 } ?? ""
                    typingFor = name
                    typingModel = true
                }
                if !choices.efforts.isEmpty {
                    EffortChoice(
                        title: "Effort", id: "team-effort-\(name)", choices: choices, fallback: team.effort,
                        effort: Binding { editor.shown(name).effort } set: { change(name, LaunchPick(model: editor.shown(name).model, effort: $0)) })
                }
            }
            .disabled(editor.isSending(name))
            .listRowBackground(Color.clear)
            .listRowInsets(EdgeInsets())
        } header: {
            HStack(spacing: 6) {
                ProviderIcon(provider: name).accessibilityHidden(true)
                Text(model.harnessName(name)).font(Quiet.Fonts.section).foregroundStyle(Quiet.muted)
                if editor.isSending(name) {
                    Spinner(color: Quiet.muted, lineWidth: 1.5).frame(width: 11, height: 11)
                        .accessibilityLabel("Saving")
                }
            }
        } footer: {
            if last {
                Text("What the agents \(manager) starts run with, unless it names others. Default is the config's.")
            }
        }
    }

    private func load() async {
        async let options: Void = model.refreshLaunchOptions()
        let result = await model.teamChoices(topic: topic)
        await options
        switch result {
        case .success(let choices):
            editor.loaded(choices)
            failure = model.launchOptions == nil ? "Vendetta did not list the providers." : nil
        case .failure(let error):
            failure = error.message
        }
    }

    /// Sends one provider's whole pair; the answer brings every choice. An
    /// unknown outcome reads the choices again.
    private func change(_ provider: String, _ pick: LaunchPick) {
        guard editor.change(provider, to: pick) else { return }
        Haptics.select()
        Task {
            let (choices, uncertain) = await model.setTeamChoice(topic: topic, provider: provider, pick)
            if let choices {
                editor.answered(provider, choices)
            } else {
                editor.refused(provider)
                if uncertain, case .success(let choices) = await model.teamChoices(topic: topic) {
                    editor.loaded(choices)
                }
            }
        }
    }
}

/// Chooses the agent to manage the chosen ones: any but the Master, one of
/// them, or one in their teams at any depth, which would make a cycle. The
/// one chosen becomes a manager if it is not one; a member becomes a sub-manager.
struct ManagerPicker: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let members: [String]
    /// Called once the team changed.
    var done: () -> Void
    @State private var query = ""
    @State private var assigning: String?

    var body: some View {
        let state = model.listing
        let joining = Set(members)
        let candidates = state.tree(filter: query).sections.flatMap(\.topics)
            .filter { candidate in !joining.contains(candidate.id) && !joining.contains { state.under(candidate.id, $0) } }
        let managers = candidates.filter(\.manager)
        let others = candidates.filter { !$0.manager }
        NavigationStack {
            List {
                Section(label: members.count == 1 ? "Joining" : "Joining · \(members.count)") {
                    Text(ListFormatter.localizedString(byJoining: members.map(state.displayName))).secondLine()
                }
                .quietFormRows()
                if !managers.isEmpty {
                    Section(label: "Managers") { ForEach(managers) { row($0) } }.quietFormRows()
                }
                if !others.isEmpty {
                    Section {
                        ForEach(others) { row($0) }
                    } header: {
                        ListLabel("Agents")
                    } footer: {
                        Text("The agent you choose manages them too; they keep their other managers. Vendetta tells it who joined.")
                    }
                    .quietFormRows()
                }
                if candidates.isEmpty {
                    ContentUnavailableView(
                        "No Agent Can Manage Them", systemImage: "person.2",
                        description: Text("The Master and agents in their teams can't manage them."))
                }
            }
            .quietForm()
            .searchable(text: $query, prompt: "Agents")
            .disabled(assigning != nil)
            .navigationTitle("Add to Manager")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
            }
        }
    }

    private func row(_ topic: Topic) -> some View {
        let state = model.listing
        let team = state.topics.values.filter { $0.managers.contains(topic.id) }.count
        return Button {
            assigning = topic.id
            Task {
                let changed = await model.assign(members, to: topic.id)
                assigning = nil
                if changed {
                    done()
                    dismiss()
                }
            }
        } label: {
            AgentRow(topic: topic, title: topic.title, state: topic.state) {
                if assigning == topic.id { ProgressView().controlSize(.small) }
            } detail: {
                if topic.manager { Text(team == 1 ? "1 member" : "\(team) members") }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityValue(topic.state.label)
        .accessibilityIdentifier("manager-\(topic.id)")
    }
}

/// Pinned projects, the same on every device: drag to reorder, swipe to unpin.
struct PinsSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let pins = model.pins
        NavigationStack {
            List {
                Section(label: "Projects") {
                    if pins.projects.isEmpty { Text("Hold a project's name in the list to pin it.").secondLine() }
                    ForEach(pins.projects, id: \.self) { IconRow($0, symbol: "folder", rule: false) { EmptyView() } }
                        .onMove { from, to in Task { await model.movePinnedProject(pins.projects, from: from, to: to) } }
                        .onDelete { offsets in
                            for project in offsets.map({ pins.projects[$0] }) { Task { await model.setPinned(project: project, false) } }
                        }
                }
                .quietFormRows()
            }
            .quietForm()
            .environment(\.editMode, .constant(.active))
            .navigationTitle("Pinned Projects")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }
}

/// Chooses a chat's managers: those it has, checked, oldest first, then any
/// other agent but the Master and those in its own team at any depth, which
/// would make a cycle. Save sets exactly the ones checked (`managers`); one
/// newly checked becomes a manager. The server's refusal shows as a toast.
struct ManagersSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let topic: String
    @State private var chosen: [String]?
    @State private var query = ""
    @State private var saving = false

    var body: some View {
        let state = model.listing
        let current = state.topics[topic]?.managers ?? []
        let picked = chosen ?? current
        let theirs = current.compactMap { state.topics[$0] }
        let others = state.tree(filter: query).sections.flatMap(\.topics)
            .filter { $0.id != topic && !$0.master && !current.contains($0.id) && !state.under($0.id, topic) }
        NavigationStack {
            List {
                if !theirs.isEmpty {
                    Section(label: "Its Managers") { ForEach(theirs) { row($0, picked: picked) } }.quietFormRows()
                }
                Section {
                    ForEach(others) { row($0, picked: picked) }
                } header: {
                    ListLabel("Agents")
                } footer: {
                    Text("It shows beneath each of its managers, and each hears what it does. Vendetta tells the managers added and removed.")
                }
                .quietFormRows()
            }
            .quietForm()
            .searchable(text: $query, prompt: "Agents")
            .disabled(saving)
            .navigationTitle("Managers")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    if saving {
                        ProgressView()
                    } else {
                        Button("Save") { save(picked) }
                            .disabled(picked == current)
                            .accessibilityIdentifier("managers-save")
                    }
                }
            }
        }
    }

    private func row(_ candidate: Topic, picked: [String]) -> some View {
        let on = picked.contains(candidate.id)
        return Button {
            Haptics.select()
            var next = picked
            if on { next.removeAll { $0 == candidate.id } } else { next.append(candidate.id) }
            chosen = next
        } label: {
            AgentRow(topic: candidate) {
                Image(systemName: on ? "checkmark.circle.fill" : "circle")
                    .font(.title3)
                    .foregroundStyle(on ? Quiet.ready : Quiet.faint)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier("managers-\(candidate.id)")
    }

    private func save(_ picked: [String]) {
        saving = true
        Task {
            let changed = await model.setManagers(topic: topic, picked)
            saving = false
            if changed { dismiss() }
        }
    }
}
