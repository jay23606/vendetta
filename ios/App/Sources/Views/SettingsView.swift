import VendettaKit
import SwiftUI
import UserNotifications

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @State private var confirmUnpair = false
    /// The Manager updates setting, nil until the server has said.
    @State private var teamUpdates: Bool?
    @State private var notifications: UNAuthorizationStatus = .notDetermined
    @State private var liveSystem = LiveActivities.system
    @AppStorage(Appearance.key) private var appearance = Appearance.system
    @AppStorage(RowSize.key) private var rowSize = RowSize.regular
    @AppStorage(ChatView.thinkingKey) private var showThinking = true
    @AppStorage(ChatView.toolCallsKey) private var showToolCalls = true
    @AppStorage(ChatView.liveDiffsKey) private var showLiveDiffs = true
    @AppStorage(TopicListView.projectLimitKey) private var projectLimit = 5
    @AppStorage(AlertPlayer.soundsKey) private var alertSounds = true
    /// Unset, command mode barges in and voice mode does not; set, both follow it.
    @AppStorage(VoiceMode.bargeInKey) private var bargeIn = true

    var body: some View {
        List {
            HStack(spacing: Quiet.Metrics.markGap) {
                RowMark(state: nil, symbol: "server.rack", size: 48)
                VStack(alignment: .leading, spacing: 3) {
                    Text(model.server?.host() ?? "Not paired")
                        .font(Quiet.Fonts.heading)
                        .foregroundStyle(Quiet.ink)
                        .lineLimit(1)
                    connection.font(Quiet.Fonts.rowSecondary)
                }
            }
            .padding(.vertical, 12)
            .quietSettingsRow(separator: false)
            if let device = model.state.device {
                RuledRow("This device", device, mono: true, divider: false).quietSettingsRow()
            }
            Button {
                Haptics.select()
                model.reconnectNow()
            } label: {
                SettingsLabel("Reconnect", symbol: "arrow.triangle.2.circlepath", color: .blue)
            }
            .quietSettingsRow()

            SectionLabel(title: "Look").quietSettingsRow(separator: false)
            Picker(selection: $appearance) {
                ForEach(Appearance.allCases) { Text($0.title).tag($0) }
            } label: {
                SettingsLabel("Appearance", symbol: "circle.lefthalf.filled", color: .indigo)
            }
            .accessibilityIdentifier("appearance")
            .quietSettingsRow()
            Picker(selection: $rowSize) {
                ForEach(RowSize.allCases) { Text($0.title).tag($0) }
            } label: {
                SettingsLabel("Row Size", symbol: "list.bullet", color: .gray)
            }
            .accessibilityIdentifier("row-size")
            .quietSettingsRow()
            AccentPicker().quietSettingsRow()
            Toggle(isOn: Binding(get: { AccentStore.shared.matchProjects }, set: { AccentStore.shared.matchProjects = $0 })) {
                SettingsLabel("Match Project Colors", symbol: "paintpalette", color: .pink)
            }
            .accessibilityIdentifier("match-project-colors")
            .quietSettingsRow()
            note("Color: buttons, links, your message bubbles, and highlights. With Match Project Colors, a chat takes its team's color, or its project's, and a project's screens take the project's.")

            chatSettings

            SectionLabel(title: "Notifications").quietSettingsRow(separator: false)
            Group {
                switch notifications {
                case .authorized, .provisional, .ephemeral:
                    LabeledContent {
                        Text("On").font(Quiet.Fonts.value).foregroundStyle(Quiet.ink)
                    } label: {
                        SettingsLabel("Notifications", symbol: "bell.badge", color: .red)
                    }
                case .denied:
                    Button {
                        if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
                    } label: {
                        SettingsLabel("Enable in Settings", symbol: "bell.slash", color: .red)
                    }
                default:
                    Button {
                        Task {
                            await AppDelegate.requestNotifications()
                            await refresh()
                        }
                    } label: {
                        SettingsLabel("Enable Notifications", symbol: "bell", color: .red)
                    }
                }
            }
            .quietSettingsRow()
            Toggle(isOn: $alertSounds) {
                SettingsLabel("Alert Sounds", symbol: "speaker.wave.3", color: .orange)
            }
            .accessibilityIdentifier("alert-sounds")
            .quietSettingsRow()
            note("An agent's alert, such as the start of your next set, plays aloud while the app is open, even with the ring switch on silent.")
            Toggle(isOn: Binding(get: { teamUpdates ?? false }, set: { setTeamUpdates($0) })) {
                SettingsLabel("Manager Updates", symbol: "person.2.badge.gearshape", color: .teal)
            }
            .disabled(teamUpdates == nil)
            .accessibilityIdentifier("manager-updates")
            .quietSettingsRow()
            note("A manager's replies to its team's updates alert you too. Each manager can override this in its menu. While off, those replies fold in its chat.")
            Toggle(isOn: $bargeIn) {
                SettingsLabel("Talk Over Replies", symbol: "waveform", color: .green)
            }
            .accessibilityIdentifier("voice-barge-in")
            .quietSettingsRow()
            note("In command mode, speaking while a reply is read stops it and takes your turn; the iPhone's echo cancellation keeps its own voice out. On here, voice mode does it too.")
            Toggle(isOn: Binding(get: { model.liveStatusOn }, set: { model.setLiveStatus($0) })) {
                SettingsLabel("Live Activities", symbol: "platter.filled.bottom.iphone", color: .blue)
            }
            .accessibilityIdentifier("live-activities")
            .quietSettingsRow()
            if liveSystem.enabled {
                RuledRow("Frequent Updates", liveSystem.frequent ? "On" : "Off", divider: false)
                    .quietSettingsRow()
            } else {
                Button {
                    if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
                } label: {
                    SettingsLabel("Allow in iOS Settings", symbol: "exclamationmark.triangle", color: .orange)
                }
                .accessibilityIdentifier("live-activities-settings")
                .quietSettingsRow()
            }
            note(liveNote)

            SectionLabel(title: "This app").quietSettingsRow(separator: false)
            RuledRow("Version", Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "—", mono: true, divider: false)
                .quietSettingsRow()
            RuledRow("Build", Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "—", mono: true, divider: false)
                .quietSettingsRow()
            Button("Unpair this device", role: .destructive) { confirmUnpair = true }
                .tint(Quiet.alarm)
                .padding(.vertical, 6)
                .quietSettingsRow()
            note("Removes the device token and local history. Revoke it on the server with `vendetta app revoke`.")
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .background(Quiet.paper)
        .navigationTitle("Settings")
        .task { await refresh() }
        // The setting is the server's: read when the link is up, again when it comes back.
        .task(id: model.isOnline) {
            if model.isOnline { teamUpdates = await model.teamUpdatesSetting() ?? teamUpdates }
        }
        // Back from iOS Settings, where Live Activities may have been allowed.
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
            Task { await refresh() }
        }
        .confirmationDialog("Unpair this device?", isPresented: $confirmUnpair, titleVisibility: .visible) {
            Button("Unpair", role: .destructive) { model.unpair() }
        }
    }

    /// How chats show on this device.
    @ViewBuilder
    private var chatSettings: some View {
        SectionLabel(title: "Chats").quietSettingsRow(separator: false)
        Picker(selection: $projectLimit) {
            ForEach(TopicListView.projectLimits, id: \.self) { limit in
                Text(limit == 0 ? "All" : "\(limit)").tag(limit)
            }
        } label: {
            SettingsLabel("Agents per Project", symbol: "rectangle.stack", color: .orange)
        }
        .accessibilityIdentifier("project-limit")
        .quietSettingsRow()
        Toggle(isOn: $showThinking) {
            SettingsLabel("Show Thinking", symbol: "brain", color: .purple)
        }
        .accessibilityIdentifier("show-thinking")
        .quietSettingsRow()
        Toggle(isOn: $showToolCalls) {
            SettingsLabel("Show Tool Calls", symbol: "list.bullet.indent", color: .indigo)
        }
        .accessibilityIdentifier("show-tool-calls")
        .quietSettingsRow()
        Toggle(isOn: $showLiveDiffs) {
            SettingsLabel("Show Live Diffs", symbol: "plus.forwardslash.minus", color: .green)
        }
        .accessibilityIdentifier("show-live-diffs")
        .quietSettingsRow()
        .onChange(of: showLiveDiffs) { _, on in model.setLiveDiffs(on) }
        note("Each project lists this many agents before See all. How much of a turn a chat shows is its view: Reply, Normal or All, from the chat's title menu. Thinking shows dimmed under its own label and tool calls one line each between replies; these settings are this device's alone. Live diffs show each file an agent edits as a card while it works, and the app asks for them only when on.")
    }

    private func note(_ text: LocalizedStringKey) -> some View {
        Text(text)
            .font(Quiet.Fonts.meta)
            .foregroundStyle(Quiet.muted)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.top, 6)
            .quietSettingsRow(separator: false)
    }

    /// Writes the Manager updates setting; the switch shows the server's answer, and returns on a failure.
    private func setTeamUpdates(_ on: Bool) {
        let before = teamUpdates
        teamUpdates = on
        Task { teamUpdates = await model.setTeamUpdatesSetting(on) ?? before }
    }

    func refresh() async {
        notifications = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus
        liveSystem = LiveActivities.system
        #if DEBUG
            // isim has no ActivityKit: `MUX_LIVE` (`registered`, `off`) stands in for iOS and the server.
            if VendettaApp.testing, let live = ProcessInfo.processInfo.environment["MUX_LIVE"] {
                liveSystem = (live != "off", live != "off")
                model.debugLiveRegistered()
            }
        #endif
    }

    /// Where Live Activities stand on this device, in one line.
    private var liveNote: LocalizedStringKey {
        if !liveSystem.enabled {
            return "iOS has Live Activities off for Vendetta. Allow them to see your agents on the Lock Screen and in the Dynamic Island."
        }
        if !model.liveStatusOn {
            return "Status off: only agents' own activities show, such as a training's rest timer."
        }
        if model.link != .online {
            return "Not registered yet: this iPhone registers when it connects to Vendetta."
        }
        if !model.liveSupported {
            return "Vendetta on your computer can't show Live Activities: it needs APNs set up."
        }
        switch model.liveRegistration {
        case .some((start: true, _)):
            return "Registered with Vendetta. Your agents' status stays on the Lock Screen and in the Dynamic Island, and starts again by itself."
        case .some((start: false, _)):
            return "Registered with Vendetta. Until iOS gives this iPhone a start token, the status starts each time you open the app."
        case .none:
            return "Not registered yet: this iPhone registers when it connects to Vendetta."
        }
    }

    @ViewBuilder
    var connection: some View {
        // The link's state in words, tinted only when it is live or needs you.
        switch model.link {
        case .online:
            if let direct = model.direct {
                Label("Direct to \(direct.name)", systemImage: "server.rack").foregroundStyle(Quiet.live)
            } else {
                Label("Connected", systemImage: "checkmark.circle").foregroundStyle(Quiet.live)
            }
        case .connecting: Label("Connecting…", systemImage: "ellipsis.circle").foregroundStyle(Quiet.muted)
        case .waiting: Label("Reconnecting…", systemImage: "wifi.exclamationmark").foregroundStyle(Quiet.ask)
        case .refused(_, let message): Label(message, systemImage: "lock.slash").foregroundStyle(Quiet.alarm)
        case .idle: Label("Idle", systemImage: "pause.circle").foregroundStyle(Quiet.muted)
        }
    }
}

/// A settings row's label: a monochrome symbol in a fixed column, then the title.
/// `color` is kept for callers; the quiet look draws every symbol in ink.
struct SettingsLabel: View {
    var title: String
    var symbol: String
    var color: Color
    @ScaledMetric(relativeTo: .body) private var column: CGFloat = 24

    init(_ title: String, symbol: String, color: Color) {
        self.title = title
        self.symbol = symbol
        self.color = color
    }

    var body: some View {
        Label {
            Text(title).font(Quiet.Fonts.rowTitle).foregroundStyle(Quiet.ink)
        } icon: {
            Image(systemName: symbol).font(.system(size: 16, weight: .regular))
            .foregroundStyle(Quiet.ink2)
            .frame(width: column)
        }
    }
}

extension View {
    /// A row of the quiet settings list: the gutter, the page's paper, a hairline under it.
    func quietSettingsRow(separator: Bool = true) -> some View {
        listRowInsets(EdgeInsets(top: 0, leading: Quiet.Metrics.gutter, bottom: 0, trailing: Quiet.Metrics.gutter))
            .listRowBackground(Quiet.paper)
            .listRowSeparator(separator ? .visible : .hidden)
            .listRowSeparatorTint(Quiet.rule)
    }
}

/// The app's color scheme: the system's, or always light or dark.
enum Appearance: String, CaseIterable, Identifiable {
    case system, light, dark

    static let key = "appearance"
    var id: Self { self }

    var title: String {
        switch self {
        case .system: return "System"
        case .light: return "Light"
        case .dark: return "Dark"
        }
    }

    var scheme: ColorScheme? {
        switch self {
        case .system: return nil
        case .light: return .light
        case .dark: return .dark
        }
    }
}

/// How tall the home list's rows are, per device: Compact tightens them, Large loosens them.
/// Regular is the list as it always looked. Only the list's rows, never a chat's messages.
enum RowSize: String, CaseIterable, Identifiable {
    case compact, regular, large

    static let key = "rowSize"
    var id: Self { self }

    var title: String {
        switch self {
        case .compact: return "Compact"
        case .regular: return "Regular"
        case .large: return "Large"
        }
    }

    /// A row's avatar: smaller beneath a manager, and smaller still, with no badges, while a row is dragged.
    func mark(nested: Bool, shrunk: Bool = false) -> CGFloat {
        if shrunk { return nested ? 18 : 22 }
        switch self {
        case .compact: return nested ? 20 : 22
        case .regular: return nested ? 24 : 28
        case .large: return nested ? 28 : 34
        }
    }

    /// The room above and below a row's line.
    func pad(shrunk: Bool = false) -> CGFloat {
        if shrunk { return 3 }
        switch self {
        case .compact: return 3
        case .regular: return 8
        case .large: return 11
        }
    }

    /// Between a row's avatar and its title.
    var gap: CGFloat {
        switch self {
        case .compact: return 9
        case .regular: return 12
        case .large: return 14
        }
    }

    /// Between a row's title and its second line.
    var lineGap: CGFloat {
        switch self {
        case .compact: return 0
        case .regular: return 2
        case .large: return 3
        }
    }

    /// A row's least height; Compact keeps the 44 pt tap target.
    var minHeight: CGFloat {
        switch self {
        case .compact: return 44
        case .regular: return 52
        case .large: return 60
        }
    }

    /// Above a project's header, past its section's own room.
    var headerAbove: CGFloat {
        switch self {
        case .compact: return Quiet.Metrics.sectionAbove - 14
        case .regular: return Quiet.Metrics.sectionAbove - 8
        case .large: return Quiet.Metrics.sectionAbove - 4
        }
    }
}

private struct RowSizeKey: EnvironmentKey {
    static let defaultValue = RowSize.regular
}

extension EnvironmentValues {
    var rowSize: RowSize {
        get { self[RowSizeKey.self] }
        set { self[RowSizeKey.self] = newValue }
    }
}
