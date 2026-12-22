import LiveActivity
import SwiftUI

#if DEBUG

/// `-UITestScenario liveactivity` with `MUX_LIVE_GALLERY` one of `scenarios`:
/// the Live Activity views as the lock screen and the Dynamic Island place
/// them, over a busy wallpaper, for screenshots where WidgetKit cannot run.
struct LiveActivityGallery: View {
    let kind: LiveKind
    let content: LiveContent
    /// The lock screen card's and the expanded island's heights as drawn, for checking them against iOS's 160 pt.
    @State private var lockHeight: CGFloat = 0
    @State private var islandHeight: CGFloat = 0

    static var current: LiveActivityGallery? {
        let env = ProcessInfo.processInfo.environment["MUX_LIVE_GALLERY"]
        guard UITestScenario.argument("-UITestScenario") == "liveactivity" || env != nil else { return nil }
        return scenarios[env ?? "status"] ?? status
    }

    static func ms(_ seconds: Double) -> Int64 { Int64((Date().timeIntervalSince1970 + seconds) * 1000) }

    static func question(
        _ agent: String = "Add rate limiting", _ text: String? = "Which limiter backend?", host: String? = "vm",
        since: Double = -2640, options: [String] = ["Redis", "In-memory"]
    ) -> LiveContent.Ask {
        .init(
            kind: "question", topic: "t-rate", message: "m1", agent: agent, host: host, text: text,
            since: ms(since), options: options.enumerated().map { .init(label: $1, data: "q:\($0 + 1)") })
    }

    static func approval(
        _ text: String? = "Wants to run git push origin checkout", agent: String = "Checkout redesign", options: [String] = ["Allow", "Deny"]
    ) -> LiveContent.Ask {
        .init(
            kind: "approval", topic: "t-checkout", message: "m2", agent: agent, host: "desk", text: text,
            since: ms(-900), options: options.map { .init(label: $0, data: "a:m2:\($0.lowercased())") })
    }

    /// The status activity as the server sends it: the fleet's counts, the asks waiting, and the plans.
    static func status(
        needs: Int = 0, approvals: Int = 0, limited: Int = 0, working: Int, asks: [LiveContent.Ask] = [], failure: String? = nil,
        usage: [LiveContent.Usage]? = nil
    ) -> LiveActivityGallery {
        let summary = LiveContent.Summary(needs: needs, working: working, approvals: approvals, limited: limited)
        return .init(kind: .status, content: LiveContent(
            title: LiveFleet(summary).headline, summary: summary, asks: asks, failure: failure, usage: usage, topic: "t-rate"))
    }

    /// A plan's usage, its window resetting `hours` from now.
    static func usage(_ name: String, _ used: Int, _ window: String, hours: Double) -> LiveContent.Usage {
        .init(name: name, used: used, window: window, resets: ms(hours * 3600))
    }

    static let claude = [usage("Claude", 30, "week", hours: 52), usage("Claude", 38, "5h", hours: 2.3)]
    static let status = Self.status(working: 4, usage: claude)
    static let longTitles = [
        question("Provision the infrastructure tools and their hosts",
                 "Should I also migrate the Discord adapter to the new checkpoint format now, or leave it?", since: -7300, options: ["Yes, migrate", "Not now"]),
        question("Rewrite the onboarding emails for new workspaces",
                 "Which of the three subject lines do you want in the first one?", since: -420, options: []),
    ]

    static let scenarios: [String: LiveActivityGallery] = [
        "status": status,
        "many": Self.status(working: 27, usage: claude),
        "plans": Self.status(working: 12, usage: [
            usage("Claude", 72, "week", hours: 52), usage("OpenAI", 18, "week", hours: 100), usage("Gemini", 1, "week", hours: 75),
        ]),
        "needs": Self.status(needs: 1, working: 3, asks: [question()], usage: claude),
        "needs-busy": Self.status(needs: 2, approvals: 1, working: 3, asks: [question(), approval()], usage: claude),
        "needs-long": Self.status(needs: 3, working: 12, asks: longTitles, usage: claude),
        "needs-long-high": Self.status(
            needs: 3, working: 12, asks: longTitles, usage: [usage("Claude", 86, "week", hours: 52), usage("OpenAI", 18, "week", hours: 75)]),
        "limited": Self.status(needs: 1, limited: 1, working: 3, usage: claude),
        "approval": Self.status(needs: 1, approvals: 1, working: 2, asks: [approval()], usage: claude),
        "approval-long": Self.status(
            needs: 1, approvals: 1, working: 2, asks: [approval("Wants to run git push origin checkout && ↵ git tag -a v2.4.0 -m 'Release 2.4.0' && ↵ git push origin…", options: [])],
            usage: claude),
        "approval-two-lines": Self.status(
            needs: 1, approvals: 1, working: 2,
            asks: [approval("Wants to run git push origin checkout && ↵ gh release create v2.4.0", agent: "Rewrite the onboarding emails for new workspaces")],
            usage: claude),
        "approvals": Self.status(needs: 2, approvals: 2, working: 2, asks: [approval(), approval("Wants to run make", agent: "Site intro")], usage: claude),
        "private": Self.status(
            needs: 2, approvals: 1, working: 3, asks: [question("Add rate limiting", nil, options: []), approval(nil, options: [])]),
        "private-one": Self.status(needs: 1, approvals: 1, working: 3, asks: [approval(nil, options: [])], usage: claude),
        "yesterday": Self.status(needs: 1, working: 3, asks: [question(since: -90_000)], usage: claude),
        "failure": Self.status(needs: 1, working: 3, asks: [question()], failure: "Not sent: Vendetta is offline", usage: claude),
        "failure-approval": Self.status(
            needs: 1, approvals: 1, working: 2, asks: [approval("Wants to run git push origin checkout && ↵ gh release create v2.4.0")],
            failure: "Not sent: Vendetta is offline", usage: claude),
        "failure-busy": Self.status(
            needs: 2, approvals: 1, working: 3, asks: [question(), approval()], failure: "Not sent: Vendetta is offline", usage: claude),
        "long": Self.status(needs: 1, working: 7, asks: [longTitles[0]], usage: claude),
        "usage": Self.status(working: 4, usage: claude),
        "usage-low": Self.status(working: 4, usage: [usage("Claude", 82, "week", hours: 52), usage("Claude", 45, "5h", hours: 2.3)]),
        "usage-critical": Self.status(working: 3, usage: [usage("Claude", 95, "week", hours: 30), usage("Claude", 60, "5h", hours: 1.2)]),
        "usage-critical-needs": Self.status(
            needs: 1, working: 3, asks: [longTitles[0]], usage: [usage("Claude", 95, "week", hours: 30), usage("Claude", 60, "5h", hours: 1.2)]),
        "usage-out": Self.status(working: 3, usage: [usage("Claude", 100, "week", hours: 30), usage("Claude", 60, "5h", hours: 1.2)]),
        "usage-two": Self.status(
            working: 7, usage: [usage("Claude max", 30, "week", hours: 52), usage("Claude enterprise", 85, "week", hours: 75)]),
        "quiet": Self.status(working: 0),
        "quiet-usage": Self.status(working: 0, usage: claude),
        "coach": .init(
            kind: .agent,
            content: LiveContent(
                title: "Squats · set 3 of 5", subtitle: "Next: 8 reps at 100 kg",
                status: .init(text: "Rest", tone: "accent"), progress: .init(value: 3, total: 5),
                timer: .init(ends: ms(90)), icon: "figure.strengthtraining.traditional", tone: "accent",
                source: "Coach", topic: "t-coach")),
        // A watcher's: credited to its process, with no chat to open.
        "print": .init(
            kind: .agent,
            content: LiveContent(
                title: "Bracket print", subtitle: "Layer 112 of 240",
                status: .init(text: "Printing", tone: "ok"), progress: .init(value: 47, total: 100),
                icon: "printer.fill", tone: "ok", source: "bambu-watch-p1p")),
        "command": .init(
            kind: .command,
            content: LiveCommand.content(state: "listening", last: "Two agents finished. Nothing waits on you.", began: ms(-724))),
        "command-muted": .init(
            kind: .command,
            content: LiveCommand.content(state: "muted", last: "Deploy waits on your approval.", began: ms(-1260))),
        "ended": .init(
            kind: .agent,
            content: LiveContent(
                title: "Squats · set 5 of 5", subtitle: "Rest over: last set",
                status: .init(text: "Rest", tone: "accent"), progress: .init(value: 5, total: 5),
                timer: .init(ends: ms(-30)), icon: "figure.strengthtraining.traditional", tone: "accent",
                topic: "t-coach")),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            label("Lock screen · \(Int(lockHeight.rounded())) pt")
            Group {
                if kind == .command {
                    LiveCommandView(content: content) { action, muted in LiveCommandLabel(action, muted: muted) }
                } else {
                    LiveLockScreenView(kind: kind, content: content)
                }
            }
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 24, style: .continuous))
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { lockHeight = $0 }
            label("Dynamic Island, expanded · \(Int(islandHeight.rounded())) pt")
            expanded
                .padding(.horizontal, 14).padding(.top, 11).padding(.bottom, 14)
                .background(Color.black, in: RoundedRectangle(cornerRadius: 40, style: .continuous))
                .environment(\.colorScheme, .dark)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { islandHeight = $0 }
            label("Compact and minimal")
            HStack(spacing: 10) {
                HStack(spacing: 0) {
                    LiveCompactLeading(kind: kind, content: content)
                    Spacer(minLength: 120)
                    LiveCompactTrailing(kind: kind, content: content)
                }
                .padding(.horizontal, 14).frame(height: 37)
                .background(Color.black, in: Capsule())
                Spacer(minLength: 0)
                LiveMinimal(kind: kind, content: content)
                    .frame(width: 37, height: 37)
                    .background(Color.black, in: Circle())
            }
            Spacer()
        }
        .padding(.horizontal, 12)
        .padding(.top, 70)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background { wallpaper }
    }

    /// The expanded island: leading and trailing beside the camera, a
    /// status's words beneath it, an agent's center between them.
    @ViewBuilder private var expanded: some View {
        if kind == .command {
            LiveCommandView(content: content, island: true) { action, muted in LiveCommandLabel(action, muted: muted, island: true) }
                .padding(.top, 26)
        } else if LivePresentation(kind: kind, content: content).isQuiet {
            // As the widget places it: too wide for beside the camera, so beneath.
            VStack(alignment: .leading, spacing: 4) {
                LiveExpandedLeading(kind: kind, content: content)
                LiveExpandedBottom(kind: kind, content: content)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 26)
        } else {
            VStack(spacing: 4) {
                HStack(alignment: .top, spacing: 10) {
                    if kind == .status {
                        LiveExpandedLeading(kind: kind, content: content).frame(maxWidth: .infinity, alignment: .leading)
                        Capsule().fill(Color.white.opacity(0.07)).frame(width: 110, height: 26)
                        HStack { LiveExpandedTrailing(kind: kind, content: content) }.frame(maxWidth: .infinity, alignment: .trailing)
                    } else {
                        LiveExpandedLeading(kind: kind, content: content)
                        LiveExpandedCenter(kind: kind, content: content)
                        LiveExpandedTrailing(kind: kind, content: content)
                    }
                }
                LiveExpandedBottom(kind: kind, content: content)
            }
        }
    }

    /// A busy wallpaper, so legibility over it shows.
    private var wallpaper: some View {
        ZStack {
            LinearGradient(
                colors: [Color(red: 0.95, green: 0.55, blue: 0.3), Color(red: 0.35, green: 0.25, blue: 0.75),
                         Color(red: 0.1, green: 0.55, blue: 0.6)],
                startPoint: .topLeading, endPoint: .bottomTrailing)
            Circle().fill(Color.yellow.opacity(0.8)).frame(width: 220).offset(x: 120, y: -260)
            Circle().fill(Color.white.opacity(0.7)).frame(width: 160).offset(x: -140, y: -60)
            Circle().fill(Color.black.opacity(0.55)).frame(width: 240).offset(x: 110, y: 40)
            Rectangle().fill(Color.white.opacity(0.6)).frame(width: 500, height: 40).rotationEffect(.degrees(-25))
                .offset(y: -140)
        }
        .clipped()
        .ignoresSafeArea()
    }

    private func label(_ text: String) -> some View {
        Text(text).font(.footnote.weight(.semibold)).foregroundStyle(.white)
            .shadow(color: .black.opacity(0.6), radius: 3)
    }
}

#endif
