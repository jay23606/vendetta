import VendettaKit
import SwiftUI

/// New agent: mostly one big composer, under it in one flow of quiet choices
/// where the agent starts, its project and computer, and what it runs on. Start
/// starts it with the text as its first message; To Master sends the text to
/// the Master's chat instead and opens it.
struct NewChatScreen: View {
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dismiss) private var dismiss
    /// The project it opened from, chosen at first.
    var project: String?
    /// What the first message starts with, from a page (`new_agent.draft`).
    var draft: String? = nil
    /// Called once the agent is on its way.
    var started: () -> Void = {}
    /// A manager's chat: the new agent starts in its team.
    var inTeam: String? = nil

    @State private var text = ""
    @State private var attachments: [OutgoingAttachment] = []
    @State private var chosen: String?
    /// The place picked for the project; nil is its default.
    @State private var chosenPlace: String?
    @State private var ephemeral = false
    @State private var kind: NewAgentSheet.Kind = .agent
    @State private var provider = ""
    @State private var pick = LaunchPick()
    /// What a manager's own agents run on; nil leaves the config's.
    @State private var teamPick = LaunchPick()
    /// The login picked (a `LaunchLogin` id); nil takes the row's preselected one.
    @State private var login: String?
    @State private var typingModel = false
    /// The model being typed is the team's, not the agent's own.
    @State private var typingTeam = false
    @State private var typedModel = TypedModel()
    @State private var starting = false
    @State private var failure: String?
    @State private var pickingProject = false
    @State private var pickingPlace = false
    @State private var readingProjects = false
    /// How far the first message's videos and large files have uploaded, while they do.
    @State private var uploading: Double?
    @State private var work: Task<Void, Never>?

    /// Projects past this many open in a searchable list instead of a menu.
    static let menuProjects = 10
    private var managing: Bool { kind == .manager }

    /// `opensAt` is the place first picked for `project`, such as another agent's.
    init(
        project: String? = nil, draft: String? = nil, started: @escaping () -> Void = {}, inTeam: String? = nil, opensAt: String? = nil
    ) {
        self.project = project
        self.draft = draft
        self.started = started
        self.inTeam = inTeam
        _chosenPlace = State(initialValue: opensAt)
    }

    private var launchProjects: [ProjectSession] {
        ProjectSession.launchable(model.projects)
    }

    /// The chosen project, else the one it opened from, else Chats.
    private var session: ProjectSession? {
        let all = launchProjects
        return all.first { $0.name == chosen } ?? Self.defaultProject(all, opened: project)
    }

    /// Opened from a project it cannot start in, none: the owner picks, rather
    /// than starting elsewhere.
    static func defaultProject(_ projects: [ProjectSession], opened: String?) -> ProjectSession? {
        if let opened { return projects.first { $0.name == opened } }
        return projects.first(where: \.isChats) ?? projects.first
    }

    /// Where the agent starts: the project's place picked, else its default;
    /// nil for one at another person's, and one that lists no places.
    private var place: WireProjectPlace? {
        guard let session, session.group == nil else { return nil }
        return session.place(chosenPlace)
    }

    /// That place's computer by name, when known.
    private var hostName: String? { session.flatMap { model.hostWords(place, in: $0).name } }

    /// A manager's request takes no photos or files.
    private var filesRefused: Bool { managing && !attachments.isEmpty }

    /// Why nothing starts there as chosen, typed or spoken; nil when it can.
    private var refusal: String? {
        guard let session else { return "Choose a project first" }
        if let place, case let shown = session.view(place), !shown.starts { return shown.note }
        guard !inSandbox(session), let reason = model.launchOptions?.harnessDenied(provider, place: placeName) else { return nil }
        return "\(model.harnessName(effectiveProvider)) can't start here: \(reason)"
    }

    /// The Master the chat list heads with: the most recently active, as an
    /// earlier, exited Master's chat may still be listed.
    private var master: Topic? { model.listing.tree(exited: true, starting: model.resumingTopics).master }

    private func inSandbox(_ session: ProjectSession) -> Bool {
        session.group != nil || model.isSandboxProject(session.name)
    }

    /// What a launch in `session` names: in a sandbox, one it runs.
    private func provider(for session: ProjectSession) -> String? {
        inSandbox(session) ? model.sandboxProvider(provider) : (provider.isEmpty ? nil : provider)
    }

    /// The place placement rules read.
    private var placeName: String? { place?.place }

    /// The chosen harness's Login row there; none in a sandbox project, whose logins its Sharing decides.
    private var loginRow: LoginRow? {
        guard let options = model.launchOptions, session.map(inSandbox) != true else { return nil }
        let row = options.loginRow(provider, place: placeName, host: hostName)
        return row.logins.isEmpty ? nil : row
    }

    /// The login a start takes.
    private var pickedLogin: LaunchLogin? { loginRow?.login(login) }

    private var effectiveProvider: String {
        if let session, inSandbox(session) { return model.sandboxProvider(provider) ?? "" }
        return provider.isEmpty ? (model.launchOptions?.defaultProvider ?? "") : provider
    }

    var body: some View {
        FullEditor(
            text: $text, attachments: $attachments,
            placeholder: managing ? "What should the team get done?" : "What should it do?",
            attaches: !managing,
            voice: { note in start(with: [note]) },
            voiceWaits: starting ? "It is starting" : refusal,
            beside: { canSend in AnyView(toMasterButton(canSend)) },
            actionsStay: true
        ) {
            topBar
            if let inTeam {
                Text("Joins \(model.listing.displayName(inTeam))’s team")
                    .font(Quiet.Fonts.meta)
                    .foregroundStyle(Quiet.muted)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 4)
                    .accessibilityIdentifier("new-chat-in-team")
            }
            if ephemeral {
                Text("Deletes after \(model.ephemeralAfter) idle")
                    .font(Quiet.Fonts.meta)
                    .foregroundStyle(Quiet.muted)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 6)
                    .accessibilityIdentifier("new-chat-ephemeral-note")
                    .transition(.opacity)
            }
        } middle: {
            Hairline()
            VStack(alignment: .leading, spacing: 0) {
                choices
                notes
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, Quiet.Metrics.side)
            .padding(.top, 6)
            .padding(.bottom, 4)
            if let uploading {
                HStack(spacing: 10) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Uploading \(Int((uploading * 100).rounded(.down)))%")
                            .font(.footnote.monospacedDigit())
                            .foregroundStyle(Quiet.muted)
                        ProgressView(value: uploading).progressViewStyle(.linear).tint(Color.app)
                    }
                    Button("Stop", action: stopUploading)
                        .font(Quiet.Fonts.chip)
                        .foregroundStyle(Quiet.ink2)
                        .frame(minHeight: 44)
                        .accessibilityIdentifier("new-chat-upload-cancel")
                }
                .padding(.horizontal, 16)
                .padding(.top, 8)
                .accessibilityIdentifier("new-chat-upload")
            }
            if let failure {
                Text(failure)
                    .font(Quiet.Fonts.meta)
                    .foregroundStyle(Quiet.alarmInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
                    .accessibilityIdentifier("new-chat-error")
            }
        } actions: { canSend in
            Button { start(with: []) } label: {
                // As wide while it starts.
                Text("Start").opacity(starting ? 0 : 1).overlay { if starting { ProgressView().tint(Color.onApp) } }
            }
            .buttonStyle(StartButtonStyle())
            .disabled(!canSend || refusal != nil || filesRefused || starting)
            .padding(.leading, 4)
            .accessibilityLabel(session.map { "Start the \(managing ? "manager" : "agent") in \($0.name)" } ?? "Start")
            .accessibilityIdentifier(managing ? "start-manager" : "start-agent")
        }
        .frame(maxWidth: 760)
        .frame(maxWidth: .infinity)
        .background(Quiet.paper)
        .animation(.quietMotion, value: ephemeral)
        .animation(.quietMotion, value: failure)
        .animation(.quietMotion, value: place?.place)
        // Another project starts on its own default.
        .onChange(of: session?.id) { old, _ in if old != nil { chosenPlace = nil } }
        .animation(.quietMotion, value: uploading == nil)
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
            guard let options = model.launchOptions, session.map(inSandbox) != true else { return }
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
        .sheet(isPresented: $pickingProject) {
            ProjectPickerSheet(projects: launchProjects, chosen: session?.name) { chosen = $0 }
            .presentationDetents([.medium, .large])
        }
        .sheet(isPresented: $pickingPlace) {
            if let session, let place {
                PlacePickerSheet(project: session, chosen: place.place) { picked in
                    chosenPlace = picked == session.defaultPlace ? nil : picked
                }
                .presentationDetents([.medium, .large])
            }
        }
        .onAppear {
            if text.isEmpty, let draft { text = draft }
        }
        // Files shared from another app join the first message.
        .onChange(of: model.shared != nil, initial: true) { _, shared in
            guard shared, let files = model.shared else { return }
            model.shared = nil
            if let caption = model.sharedCaption {
                text = text.isEmpty ? caption : text + "\n" + caption
            }
            if let project = model.sharedProject { chosen = project }
            model.sharedCaption = nil
            model.sharedProject = nil
            if managing {
                model.toast = .init(text: "A manager's first message takes no attachments.", isError: true)
                return
            }
            let room = max(0, 10 - attachments.count)
            attachments += files.prefix(room)
            if files.count > room { model.toast = AttachButton.tooMany }
        }
        .task {
            chosen = project
            if model.launchOptions == nil { await model.refreshLaunchOptions() }
            await model.refreshProjects()
        }
    }

    // MARK: Top bar

    /// What it starts, which its name's menu changes, between Cancel and Ephemeral.
    private var topBar: some View {
        ZStack {
            Menu {
                Picker("Type", selection: $kind) {
                    ForEach(NewAgentSheet.Kind.allCases) { Text($0.rawValue).tag($0) }
                }
            } label: {
                HStack(spacing: 5) {
                    Text(managing ? "New manager" : "New agent").font(Quiet.Fonts.rowTitleUnread).foregroundStyle(Quiet.ink)
                    MenuChevron()
                }
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .accessibilityLabel("Type")
            .accessibilityValue(kind.rawValue)
            .accessibilityIdentifier("new-chat-kind")
            HStack(spacing: 4) {
                Button("Cancel") { dismiss() }
                    .font(.body)
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .accessibilityIdentifier("new-chat-cancel")
                Spacer(minLength: 8)
                Button {
                    Haptics.select()
                    ephemeral.toggle()
                } label: {
                    Image(systemName: "flame")
                        .font(.system(size: 16, weight: .medium))
                        .foregroundStyle(ephemeral ? Color.app : Quiet.ink2)
                        .frame(width: 40, height: 36)
                        .background(ephemeral ? Quiet.paper3 : Color.clear, in: RoundedRectangle(cornerRadius: Quiet.Metrics.chipRadius))
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Ephemeral")
                .accessibilityValue(ephemeral ? "On" : "Off")
                .accessibilityAddTraits(ephemeral ? .isSelected : [])
                .accessibilityIdentifier("new-chat-ephemeral")
            }
        }
        .padding(.leading, 4)
        .padding(.trailing, 10)
        .padding(.top, 4)
    }

    // MARK: Choices

    /// Project, computer, harness, login where there is a choice, model and effort: a line takes each that fits.
    /// A manager's team has a line of its own.
    private var choices: some View {
        let options = model.launchOptions
        let sandbox = session.map(inSandbox) ?? false
        let current = options?.choices(for: sandbox ? effectiveProvider : provider, on: pickedLogin)
        return VStack(alignment: .leading, spacing: 0) {
            FlowLayout(spacing: 16, lineSpacing: 0) {
                projectChoice
                if let session {
                    HostChoice(project: session, place: place, sandbox: sandbox) { pickingPlace = true }
                        .accessibilityIdentifier("new-chat-place")
                }
                ChoiceChip(
                    label: "Harness",
                    value: sandbox || !provider.isEmpty ? model.harnessName(effectiveProvider)
                        : options.map { model.harnessName($0.defaultProvider) } ?? "Default",
                    provider: sandbox || !provider.isEmpty ? effectiveProvider : options?.defaultProvider, id: "new-chat-provider"
                ) {
                    Picker("Harness", selection: $provider) {
                        if sandbox {
                            // A sandbox runs only the harnesses with `sandboxes`: those are all it offers,
                            // the one it would run marked as chosen.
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
                        ChoiceChip(label: "Login", value: value, id: "new-chat-login") { items }
                    }
                }
                if let current { runs(current, $pick, team: false) }
            }
            if managing, let options, let current {
                FlowLayout(spacing: 16, lineSpacing: 0) {
                    Text("Its team runs on").secondLine().frame(minHeight: choiceHeight).accessibilityHidden(true)
                    // The project's workflows decide Default.
                    runs(current, $teamPick, team: true, fallback: options.team(current, in: session?.name))
                }
            }
        }
    }

    /// A model and an effort of `choices`, the agent's or its team's.
    @ViewBuilder
    private func runs(_ choices: LaunchChoices, _ pick: Binding<LaunchPick>, team: Bool, fallback: WireLaunchChoice? = nil) -> some View {
        let id = team ? "new-chat-team" : "new-chat"
        let unset = LaunchPick.defaultLabel(fallback?.model)
        ChoiceChip(
            label: team ? "Team model" : "Model",
            value: pick.wrappedValue.model.map(choices.name) ?? (fallback?.model == nil ? "Default model" : unset), id: "\(id)-model"
        ) {
            Picker("Model", selection: pick.model) {
                Text(unset).tag(String?.none)
                ForEach(choices.models, id: \.id) { Text($0.name).tag(Optional($0.id)) }
                if let typed = pick.wrappedValue.model, !choices.suggests(typed) { Text(choices.name(typed)).tag(Optional(typed)) }
            }
            Button {
                typedModel.text = pick.wrappedValue.model.flatMap { choices.suggests($0) ? nil : $0 } ?? ""
                typingTeam = team
                typingModel = true
            } label: {
                Label("Other…", systemImage: "keyboard")
            }
        }
        if !choices.efforts.isEmpty {
            let unset = LaunchPick.defaultLabel(fallback?.effort)
            ChoiceChip(
                label: team ? "Team effort" : "Effort",
                value: pick.wrappedValue.effort ?? (fallback?.effort == nil ? "Default effort" : unset), id: "\(id)-effort"
            ) {
                Picker("Effort", selection: pick.effort) {
                    Text(unset).tag(String?.none)
                    ForEach(choices.efforts, id: \.self) { Text($0).tag(Optional($0)) }
                }
            }
        }
    }

    @ViewBuilder
    private var projectChoice: some View {
        let label = ChoiceWords(chevron: true, ink: Quiet.ink) {
            if let session, let color = model.projectColor(session.name, group: session.group) {
                RoundedRectangle(cornerRadius: 2, style: .continuous).fill(Quiet.project(color)).frame(width: 9, height: 9).accessibilityHidden(true)
            }
            Text(session?.name ?? (!model.projectsLoaded ? "Projects…" : launchProjects.isEmpty ? "No projects yet" : "Choose a project"))
                .fontWeight(.medium).truncationMode(.middle)
        }
        let projects = launchProjects
        Group {
            if projects.count > Self.menuProjects {
                Button { pickingProject = true } label: { label }.buttonStyle(.plain)
            } else {
                Menu {
                    ForEach(projects) { project in
                        Button {
                            Haptics.select()
                            chosen = project.name
                        } label: {
                            if project.name == session?.name {
                                Label(project.name, systemImage: "checkmark")
                            } else {
                                Text(project.name)
                            }
                            Text(model.startsOn(project))
                        }
                    }
                } label: {
                    label
                }
            }
        }
        .accessibilityLabel("Project")
        .accessibilityValue(session?.name ?? "None")
        .accessibilityIdentifier("new-chat-project")
    }

    // MARK: Notes

    /// Under the choices: what starting there brings about first or why it cannot, what the place refuses,
    /// and, with the projects never read, why not.
    @ViewBuilder
    private var notes: some View {
        if !model.projectsLoaded, let error = model.projectsError {
            HStack(spacing: 6) {
                note("Projects unavailable: \(error)", refused: true).lineLimit(2).accessibilityIdentifier("new-chat-places-error")
                if readingProjects {
                    ProgressView().frame(minWidth: 44, minHeight: 44)
                } else {
                    Button("Try Again") {
                        Haptics.select()
                        readingProjects = true
                        Task {
                            await model.refreshProjects()
                            readingProjects = false
                        }
                    }
                    .font(Quiet.Fonts.chip)
                    .frame(minHeight: 44)
                    .accessibilityIdentifier("new-chat-places-retry")
                }
            }
            .transition(.opacity)
        } else if let session, let place {
            let shown = session.view(place)
            if !shown.note.isEmpty { note(shown.note, refused: !shown.starts).accessibilityIdentifier("new-chat-place-note") }
        }
        if let options = model.launchOptions, session.map(inSandbox) != true {
            let refusals = options.placementNotes(provider, place: placeName, host: hostName, name: model.harnessName)
            if !refusals.isEmpty {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(refusals, id: \.self) { note($0) }
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("new-chat-placement")
            }
        }
        if filesRefused {
            note("A manager’s request is text or a voice note: remove the attachments, or start an Agent.", refused: true)
                .accessibilityIdentifier("new-chat-files-refused")
        }
    }

    private func note(_ text: String, refused: Bool = false) -> some View {
        Text(text)
            .font(Quiet.Fonts.meta)
            .foregroundStyle(refused ? Quiet.alarmInk : Quiet.ink2)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 2)
    }

    // MARK: Sending

    private func start(with notes: [OutgoingAttachment]) {
        guard let session, !starting else { return }
        failure = refusal
        guard failure == nil else { return }
        starting = true
        let first = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let sent = attachments + notes
        let manager = managing
        let files = manager ? [] : sent.filter(\.uploads)
        work = Task {
            // Videos and large files go first, in pieces, while this screen shows how far.
            if !files.isEmpty {
                uploading = 0
                let failed = await model.upload(files) { uploading = $0 }
                uploading = nil
                if Task.isCancelled {
                    starting = false
                    return
                }
                if let failed {
                    starting = false
                    failure = failed
                    return
                }
            }
            // Vendetta answers at once with the new chat, which opens and shows the start.
            let ok = await model.startAgent(
                in: session, place: chosenPlace, provider: provider(for: session), pick: pick,
                login: pickedLogin?.wire, manager: manager,
                task: manager ? first : "", team: teamPick, prompt: manager ? "" : first, ephemeral: ephemeral,
                attachments: manager ? notes : sent, inTeam: inTeam)
            starting = false
            if ok {
                // Vendetta holds what it was given now.
                model.cancelUploads(files.compactMap(\.upload))
                files.forEach { Staging.remove($0.file) }
                started()
                dismiss()
            } else if let toast = model.toast, toast.isError {
                failure = toast.text
            }
        }
    }

    /// Stops the upload before the agent starts; nothing was started.
    private func stopUploading() {
        work?.cancel()
        work = nil
        for id in attachments.compactMap(\.upload) { model.settleUpload(id, nil) }
    }

    /// To Master always shows for an agent while there is a Master, dimmed
    /// until there is something to send.
    @ViewBuilder
    private func toMasterButton(_ canSend: Bool) -> some View {
        if let master, !managing, inTeam == nil {
            Button {
                toMaster(master)
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "crown").font(.system(size: 13, weight: .semibold))
                    Text("To Master").secondFont(.medium)
                }
                .lineLimit(1)
                .foregroundStyle(Quiet.ink2)
                .padding(.horizontal, 8)
                .frame(height: 44)
                .opacity(canSend ? 1 : 0.5)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(!canSend || starting)
            .accessibilityLabel("Send to Master")
            .accessibilityIdentifier("send-to-master")
        }
    }

    private func toMaster(_ master: Topic) {
        model.send(text: text, topic: master.id, attachments: attachments)
        dismiss()
        model.push(.topic(master.id))
    }
}

/// How tall a line of a new agent's choices is, a finger's reach with the lines beside it.
private let choiceHeight: CGFloat = 40

/// One of a new agent's choices: its words, quiet as the message box's settings line.
struct ChoiceWords<Words: View>: View {
    /// It opens a menu.
    var chevron: Bool
    var ink: Color = Quiet.ink2
    @ViewBuilder var words: Words

    var body: some View {
        HStack(spacing: 6) {
            words
            if chevron { MenuChevron() }
        }
        .lineLimit(1)
        .secondLine(ink)
        .frame(minHeight: choiceHeight)
        .contentShape(Rectangle())
    }
}

/// What marks words as a menu's.
struct MenuChevron: View {
    var body: some View {
        Image(systemName: "chevron.down").font(.system(size: 9, weight: .bold)).foregroundStyle(Quiet.muted).accessibilityHidden(true)
    }
}

/// One of a new agent's choices opening its picker.
struct ChoiceChip<Items: View>: View {
    var label: String
    var value: String
    /// A provider whose mark leads the value.
    var provider: String? = nil
    var id: String
    @ViewBuilder var items: Items

    var body: some View {
        Menu {
            items
        } label: {
            ChoiceWords(chevron: true) {
                if let provider { ProviderIcon(provider: provider, size: 14).accessibilityHidden(true) }
                Text(value)
            }
        }
        .accessibilityLabel(label)
        .accessibilityValue(value)
        .accessibilityIdentifier(id)
    }
}

/// The filled button that starts an agent, as tall as the discs beside it.
struct StartButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .secondFont(.semibold)
            .lineLimit(1)
            .fixedSize()
            .foregroundStyle(Color.onApp)
            .padding(.horizontal, 14)
            .frame(minHeight: 34)
            .background(Color.app, in: Capsule())
            .opacity(!enabled ? 0.45 : configuration.isPressed ? 0.7 : 1)
            .frame(minHeight: 44)
            .contentShape(Rectangle())
    }
}

/// The computer an agent starts on, in words, and its sandbox there.
struct HostWords: Equatable {
    /// Its name; nil where nothing names the computer Vendetta runs on.
    var name: String?
    var icon: String
    var sandbox: String?

    var host: String { name ?? ProjectPlace.title(ProjectPlace.host) }
    /// For VoiceOver.
    var said: String { sandbox.map { "\(host), \($0.hasSuffix("sandbox") ? "" : "sandbox ")\($0)" } ?? host }
}

extension AppModel {
    /// The worker the app talks to, which its server calls `host`, by name; nil when nothing names it.
    var ownWorkerName: String? {
        guard let id = direct?.id ?? pairedWorker else { return nil }
        return knownWorkerNames[id]
    }

    /// Where an agent of `project` starts on `place`, its computer drawn as an agent's Host row draws it.
    func hostWords(_ place: WireProjectPlace?, in project: ProjectSession) -> HostWords {
        let view = place.map(project.view)
        let own = direct?.id ?? pairedWorker
        let worker = workers.first { view?.host == nil ? $0.id == own : $0.name == view?.host }
        // A sandbox's system says nothing of its computer's.
        let os = view?.sandbox == true ? nil : place?.os
        let icon = worker.map { VendettaKit.workerIcon(os: $0.os ?? "", icon: $0.icon) }
            ?? os.flatMap { $0.isEmpty ? nil : VendettaKit.workerIcon(os: $0, icon: nil) } ?? "desktop"
        return HostWords(name: view?.host ?? ownWorkerName, icon: icon, sandbox: view?.sandboxName)
    }

    /// Where an agent of `project` starts unless another place is chosen, and its folder there.
    func startsOn(_ project: ProjectSession) -> String {
        if let by = project.sharedBy { return "Shared by \(by), in their sandbox" }
        let place = project.place(nil)
        let words = hostWords(place, in: project)
        let sandbox = words.sandbox.map { "sandbox \($0)" } ?? (isSandboxProject(project.name) ? "sandbox" : nil)
        // Its folder is another host's while the one it starts on has none.
        let elsewhere = place.flatMap { $0.checkout == nil ? project.view($0).status : nil }
        let folder = project.isChats ? "A new folder for each chat" : elsewhere ?? project.shortPath
        return [words.host, sandbox, folder.isEmpty ? nil : folder].compactMap { $0 }.joined(separator: " · ")
    }

    /// The project of a chat's agent and its place there, for another agent beside it;
    /// nil for another person's project, and one with no place there.
    func beside(_ topic: Topic) -> (project: ProjectSession, place: PlaceView)? {
        guard topic.group != nil, topic.shared == nil else { return nil }
        let name = listing.projectName(topic)
        guard let project = projects.first(where: { $0.group == nil && $0.name == name }) else { return nil }
        let own = topic.worker == nil || topic.worker?.id == (direct?.id ?? pairedWorker)
        return project.place(ofChat: topic.worker, own: own, sandbox: topic.sandbox?.name).map { (project, project.view($0)) }
    }

    /// A place as a list of them names it.
    func placeName(_ view: PlaceView) -> String {
        view.place == ProjectPlace.host ? ownWorkerName ?? view.name : view.name
    }
}

/// A computer's icon and name, then its sandbox's; a shared project's agent starts in its sharer's sandbox.
struct HostLabel: View {
    @Environment(AppModel.self) private var model
    var project: ProjectSession
    var place: WireProjectPlace?
    /// Its agents run in a sandbox, whatever its record says.
    var sandbox: Bool

    static func said(_ project: ProjectSession, _ place: WireProjectPlace?, sandbox: Bool, in model: AppModel) -> String {
        if let by = project.sharedBy { return "\(by)’s sandbox" }
        var words = model.hostWords(place, in: project)
        if sandbox, words.sandbox == nil { words.sandbox = "sandbox" }
        return words.said
    }

    var body: some View {
        if let by = project.sharedBy {
            Image(systemName: "shippingbox").font(.system(size: 12)).accessibilityHidden(true)
            Text("\(by)’s sandbox")
        } else {
            let words = model.hostWords(place, in: project)
            WorkerGlyph(icon: words.icon, size: 13).accessibilityHidden(true)
            Text(words.host).layoutPriority(1)
            if let box = words.sandbox ?? (sandbox ? "sandbox" : nil) {
                Image(systemName: "shippingbox").font(.system(size: 12)).accessibilityHidden(true)
                Text(box)
            }
        }
    }
}

/// The computer a new agent starts on, always in words: a menu's button where the project offers several places,
/// else the words alone.
struct HostChoice: View {
    @Environment(AppModel.self) private var model
    var project: ProjectSession
    var place: WireProjectPlace?
    var sandbox: Bool
    var open: () -> Void

    var body: some View {
        let refused = place.map { !project.view($0).starts } ?? false
        let said = HostLabel.said(project, place, sandbox: sandbox, in: model)
        if project.picksPlace {
            Button {
                Haptics.select()
                open()
            } label: {
                ChoiceWords(chevron: true, ink: refused ? Quiet.alarmInk : Quiet.ink2) {
                    HostLabel(project: project, place: place, sandbox: sandbox)
                }
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Host")
            .accessibilityValue(said)
        } else {
            ChoiceWords(chevron: false) { HostLabel(project: project, place: place, sandbox: sandbox) }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Host")
                .accessibilityValue(said)
        }
    }
}

/// A long project list, searchable, for a new agent's project.
struct ProjectPickerSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    var projects: [ProjectSession]
    var chosen: String?
    var choose: (String) -> Void
    @State private var query = ""
    /// The projects the query finds, found as either changes.
    @State private var search = ProjectSearch()

    var body: some View {
        NavigationStack {
            List {
                let found = search.found
                if found.isEmpty {
                    Text("No project matches “\(query.trimmingCharacters(in: .whitespaces))”.").foregroundStyle(Quiet.ink2)
                }
                ForEach(found) { project in
                    Button {
                        Haptics.select()
                        choose(project.name)
                        dismiss()
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "folder").foregroundStyle(Quiet.ink2).frame(width: Quiet.Metrics.icon)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(project.name).font(Quiet.Fonts.rowTitle).foregroundStyle(Quiet.ink).lineLimit(1)
                                Text(model.startsOn(project)).font(Quiet.Fonts.meta).foregroundStyle(Quiet.ink2)
                                    .lineLimit(1).truncationMode(.middle)
                            }
                            Spacer(minLength: 4)
                            if project.name == chosen {
                                Image(systemName: "checkmark").secondFont(.semibold).foregroundStyle(Quiet.ink)
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .accessibilityAddTraits(project.name == chosen ? .isSelected : [])
                    .accessibilityIdentifier("new-chat-project-\(project.id)")
                }
            }
            .quietForm()
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Projects")
            .onChange(of: query, initial: true) { search.query = query }
            .onChange(of: projects, initial: true) { search.projects = projects }
            .navigationTitle("Project")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
    }
}

/// A project's places, its default first, for a new agent to start on.
struct PlacePickerSheet: View {
    @Environment(\.dismiss) private var dismiss
    var project: ProjectSession
    var chosen: String
    var choose: (String) -> Void

    var body: some View {
        NavigationStack {
            let groups = ProjectPlace.groups(project.places)
            List {
                Section {
                    ForEach(groups.hosts, id: \.place) { row($0) }
                } header: {
                    if !groups.sandboxes.isEmpty { ListLabel("Hosts") }
                } footer: {
                    if !project.isChats && groups.sandboxes.isEmpty { Text("Change the default in the project's settings.") }
                }
                if !groups.sandboxes.isEmpty {
                    Section {
                        ForEach(groups.sandboxes, id: \.place) { row($0) }
                    } header: {
                        ListLabel("Sandboxes").accessibilityIdentifier("new-chat-places-sandboxes")
                    } footer: {
                        if !project.isChats { Text("Change the default in the project's settings.") }
                    }
                }
            }
            .quietForm()
            .navigationTitle("Start \(project.name) on")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
    }

    private func row(_ option: WireProjectPlace) -> some View {
        PlaceRow(
            view: project.view(option), isDefault: option.place == project.defaultPlace, chosen: option.place == chosen
        ) {
            choose(option.place)
            dismiss()
        }
        .accessibilityIdentifier("new-chat-place-\(option.place)")
    }
}

/// A place as the pickers list it: its icon and name, Default, where a
/// sandbox is, its system and tags, and its checkout, a clone, or, quietly,
/// why it cannot be picked.
struct PlaceRow: View {
    @Environment(AppModel.self) private var model
    /// The place as its project words it (`ProjectSession.view`).
    var view: PlaceView
    var isDefault: Bool
    var chosen: Bool
    var pick: () -> Void

    var body: some View {
        let starts = view.starts
        Button {
            Haptics.select()
            pick()
        } label: {
            HStack(spacing: 12) {
                Image(systemName: ProjectPlace.symbol(view))
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(starts ? Quiet.ink2 : Quiet.faint)
                    .frame(width: Quiet.Metrics.icon)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        // A long name truncates; the badge keeps its word whole.
                        Text(model.placeName(view)).font(Quiet.Fonts.rowTitle).foregroundStyle(starts ? Quiet.ink : Quiet.muted)
                            .lineLimit(1).truncationMode(.middle)
                        if isDefault {
                            Text("Default")
                                .font(Quiet.Fonts.chip)
                                .foregroundStyle(Quiet.muted)
                                .lineLimit(1)
                                .fixedSize()
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(Quiet.paper2, in: Capsule())
                                .layoutPriority(1)
                        }
                    }
                    if !view.detail.isEmpty {
                        Text(view.detail).font(Quiet.Fonts.meta).foregroundStyle(Quiet.ink2)
                    }
                    // A place that cannot take it says why quietly: nothing there to fix.
                    Text(view.status).font(Quiet.Fonts.meta)
                        .foregroundStyle(Quiet.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                if chosen {
                    Image(systemName: "checkmark").secondFont(.semibold).foregroundStyle(Quiet.ink)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!starts && !chosen)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}

/// The computer a new agent starts on as a list row, and under it what starting
/// there brings about first or why it cannot; a tap opens the project's places
/// where it has several.
struct HostRow: View {
    @Environment(AppModel.self) private var model
    var project: ProjectSession
    var place: WireProjectPlace?
    var sandbox: Bool
    var open: () -> Void

    var body: some View {
        let shown = place.map(project.view)
        let refused = shown.map { !$0.starts } ?? false
        Button {
            Haptics.select()
            open()
        } label: {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 8) { HostLabel(project: project, place: place, sandbox: sandbox) }
                        .lineLimit(1)
                        .font(Quiet.Fonts.rowTitle).foregroundStyle(Quiet.ink)
                    if let note = shown?.note, !note.isEmpty {
                        Text(note)
                            .font(Quiet.Fonts.meta)
                            .foregroundStyle(refused ? Quiet.alarmInk : Quiet.ink2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 4)
                if project.picksPlace { RowChevron() }
            }
            .contentShape(Rectangle())
        }
        // Words alone, not a control that is off.
        .allowsHitTesting(project.picksPlace)
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(project.picksPlace ? .isButton : .isStaticText)
        .accessibilityLabel("Host: \(HostLabel.said(project, place, sandbox: sandbox, in: model))")
        .accessibilityValue(shown?.note ?? "")
        .accessibilityIdentifier("new-agent-place")
    }
}
