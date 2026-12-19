import LiveActivity
import SwiftUI

#if DEBUG

/// `-UITestScenario liveactivity` with `MUX_LIVE_GALLERY` one of `status`,
/// `many`, `needs`, `needs-busy`, `approval`, `private`, `failure`, `long`, `quiet`, `coach`, `print`, `ended`, `command`, `command-muted`, and with usage `usage`,
/// `usage-low`, `usage-critical`, `usage-critical-needs`, `usage-two`: the Live Activity views as the
/// lock screen and the Dynamic Island place them, over a busy wallpaper, for
/// screenshots where WidgetKit cannot run.
struct LiveActivityGallery: View {
    let kind: LiveKind
    let content: LiveContent
    /// The lock screen card's height as drawn, for checking it against iOS's limit.
    @State private var lockHeight: CGFloat = 0

    static var current: LiveActivityGallery? {
        let env = ProcessInfo.processInfo.environment["MUX_LIVE_GALLERY"]
        guard UITestScenario.argument("-UITestScenario") == "liveactivity" || env != nil else { return nil }
        return scenarios[env ?? "status"] ?? status
    }

    static func ms(_ seconds: Double) -> Int64 { Int64((Date().timeIntervalSince1970 + seconds) * 1000) }

    static func question(_ since: Double = -2640, options: [String] = ["Redis", "In-memory"]) -> LiveContent.Ask {
        .init(
            kind: "question", topic: "t-rate", message: "m1", agent: "Add rate limiting", text: "Which limiter backend?",
            since: ms(since), options: options.enumerated().map { .init(label: $1, data: "q:\($0 + 1)") })
    }

    static func approval(_ since: Double = -900) -> LiveContent.Ask {
        .init(
            kind: "approval", topic: "t-checkout", message: "m2", agent: "Checkout redesign", text: "git push origin checkout",
            since: ms(since), options: [.init(label: "Allow", data: "a:m2:allow")])
    }

    /// The status activity as the server sends it: the fleet's counts and the asks waiting.
    static func status(
        needs: Int = 0, approvals: Int = 0, working: Int, ready: Int = 0, machines: Int = 1,
        asks: [LiveContent.Ask] = [], projects: [LiveContent.ProjectCount]? = nil, more: Int? = nil, failure: String? = nil, usage: [LiveContent.Usage]? = nil
    ) -> LiveActivityGallery {
        let summary = LiveContent.Summary(needs: needs, working: working, approvals: approvals, ready: ready, machines: machines)
        return .init(kind: .status, content: LiveContent(
            title: LiveFleet(summary).headline, icon: needs > 0 ? "questionmark.bubble" : "gearshape.2",
            tone: needs > 0 ? "ask" : "accent", summary: summary, asks: asks, projects: projects, more: more, failure: failure, usage: usage, topic: "t-rate"))
    }

    /// A provider's usage, its window resetting `hours` from now.
    static func usage(_ name: String, _ left: Int, _ window: String, hours: Double) -> LiveContent.Usage {
        .init(name: name, left: left, window: window, resets: ms(hours * 3600))
    }

    static let status = Self.status(working: 4, ready: 2, machines: 2, projects: [.init(name: "atlas-api", count: 2), .init(name: "infra", count: 1), .init(name: "shop", count: 1)])

    static let scenarios: [String: LiveActivityGallery] = [
        "status": status,
        "many": Self.status(working: 27, ready: 4, machines: 3, projects: [.init(name: "atlas-api", count: 12), .init(name: "infra", count: 9), .init(name: "shop", count: 6), .init(name: "web", count: 4)], more: 3),
        "needs": Self.status(needs: 1, working: 3, ready: 2, machines: 2, asks: [question()]),
        "needs-busy": Self.status(needs: 2, approvals: 1, working: 3, ready: 2, machines: 2, asks: [question(), approval()]),
        "approval": Self.status(needs: 1, approvals: 1, working: 2, ready: 1, asks: [approval()]),
        "private": Self.status(
            needs: 2, approvals: 1, working: 3, ready: 2, machines: 2,
            asks: [{ var ask = question(options: []); ask.text = nil; return ask }(), { var ask = approval(); ask.text = nil; return ask }()]),
        "failure": Self.status(needs: 1, working: 3, ready: 2, machines: 2, asks: [question()], failure: "Not sent: Vendetta is offline"),
        "failure-busy": Self.status(
            needs: 2, approvals: 1, working: 3, ready: 2, machines: 2, asks: [question(), approval()],
            failure: "Not sent: Vendetta is offline"),
        "long": Self.status(
            needs: 1, working: 7, machines: 2,
            asks: [.init(kind: "question", topic: "t-1", message: "m1", agent: "infrastructure-provisioning-tools",
                         text: "Should I also migrate the Discord adapter to the new checkpoint format now?",
                         since: ms(-7300), options: [.init(label: "Yes, migrate", data: "q:1"), .init(label: "Not now", data: "q:2")])]),
        "usage": Self.status(working: 4, ready: 1, projects: [.init(name: "atlas-api", count: 2), .init(name: "infra", count: 1), .init(name: "shop", count: 1)], usage: [usage("Claude", 70, "wk", hours: 52), usage("Claude", 62, "5h", hours: 2.3)]),
        "usage-low": Self.status(working: 4, usage: [usage("Claude", 18, "wk", hours: 52), usage("Claude", 55, "5h", hours: 2.3)]),
        "usage-critical": Self.status(working: 3, usage: [usage("Claude", 7, "wk", hours: 30), usage("Claude", 40, "5h", hours: 1.2)]),
        "usage-critical-needs": Self.status(needs: 1, working: 3, asks: [question()],
                                            usage: [usage("Claude", 7, "wk", hours: 30), usage("Claude", 40, "5h", hours: 1.2)]),
        "usage-two": Self.status(working: 7, ready: 1, machines: 2,
                                 usage: [usage("Claude", 70, "wk", hours: 52), usage("Codex", 15, "wk", hours: 75)]),
        "quiet": .init(kind: .status, content: LiveContent(title: "All quiet", icon: "checkmark.circle", tone: "ok",
                                                          summary: .init(needs: 0, working: 0, machines: 1))),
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
                status: .init(text: "Printing", tone: "live"), progress: .init(value: 47, total: 100),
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
            .background(GeometryReader { proxy in
                Color.clear.onAppear { lockHeight = proxy.size.height }
                    .onChange(of: proxy.size.height) { _, height in lockHeight = height }
            })
            label("Dynamic Island, expanded")
            if kind == .command {
                LiveCommandView(content: content, island: true) { action, muted in LiveCommandLabel(action, muted: muted, island: true) }
                    .padding(.horizontal, 14).padding(.top, 16).padding(.bottom, 18)
                    .background(Color.black, in: RoundedRectangle(cornerRadius: 44, style: .continuous))
                    .environment(\.colorScheme, .dark)
            } else {
                expanded
            }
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

    /// The expanded island: leading and trailing beside the camera, center
    /// between them, bottom across.
    private var expanded: some View {
        VStack(spacing: 4) {
            HStack(alignment: .top, spacing: 10) {
                LiveExpandedLeading(kind: kind, content: content)
                LiveExpandedCenter(kind: kind, content: content).padding(.top, 2)
                LiveExpandedTrailing(kind: kind, content: content).padding(.top, 4)
            }
            LiveExpandedBottom(kind: kind, content: content)
        }
        .padding(.horizontal, 14).padding(.top, 16).padding(.bottom, 18)
        .background(Color.black, in: RoundedRectangle(cornerRadius: 44, style: .continuous))
        .environment(\.colorScheme, .dark)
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
