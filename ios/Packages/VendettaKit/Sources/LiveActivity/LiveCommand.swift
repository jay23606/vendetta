import Foundation

#if canImport(SwiftUI) && canImport(UIKit)
import SwiftUI
#endif

/// Command mode's Live Activity: the line's state, the Master's last line,
/// and Mute, Repeat, and End, so the line works from the lock screen. The app
/// starts, updates, and ends it itself; the buttons' intent runs in the app.
public enum LiveCommand {
    public enum Action: String, Sendable, CaseIterable {
        case mute
        case repeatLast = "repeat"
        case end
    }

    /// What a button does, in the app: set at launch.
    @MainActor public static var handler: ((Action) -> Void)?

    /// The line's state as a word: `listening`, `thinking`, `speaking`, `muted`, `needs you`.
    /// `muted` makes the tone `muted`, which turns Mute into Unmute.
    public static func content(state: String, last: String?, began: Int64) -> LiveContent {
        let tone: String
        switch state {
        case "muted": tone = "muted"
        case "needs you": tone = "ask"
        case "thinking": tone = "accent"
        default: tone = "ok"
        }
        return LiveContent(
            title: "Command · \(state)",
            subtitle: last.map { "Last: “\(clip($0, 50))”" },
            status: .init(text: String(state.prefix(20)), tone: tone),
            timer: .init(starts: began), icon: "headphones", tone: tone)
    }

    /// Whether the content is a muted line.
    public static func muted(_ content: LiveContent) -> Bool { content.tone == "muted" }

    static func clip(_ text: String, _ limit: Int) -> String {
        let line = text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        guard line.count > limit else { return line }
        return String(line.prefix(limit - 1)).trimmingCharacters(in: .whitespaces) + "…"
    }
}

#if canImport(SwiftUI) && canImport(UIKit)

/// One of the command activity's buttons, drawn the same in the widget (as
/// an intent's button) and in the app's gallery (as is).
public struct LiveCommandLabel: View {
    let action: LiveCommand.Action
    let muted: Bool
    let island: Bool

    public init(_ action: LiveCommand.Action, muted: Bool, island: Bool = false) {
        self.action = action
        self.muted = muted
        self.island = island
    }

    public var title: String {
        switch action {
        case .mute: muted ? "Unmute" : "Mute"
        case .repeatLast: "Repeat"
        case .end: "End"
        }
    }

    public var body: some View {
        let ink = LiveTone.text(island: island)
        Text(title)
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(action == .end ? LiveTone.on(island: island) : ink)
            .frame(maxWidth: .infinity, minHeight: 36)
            .background(
                action == .end ? LiveTone.color("alarm", island: island) : ink.opacity(LiveStyle.buttonFill),
                in: RoundedRectangle(cornerRadius: LiveStyle.radius, style: .continuous))
            .accessibilityIdentifier("live-command-\(action.rawValue)")
    }
}

/// The command activity on the lock screen: the line's state with the time
/// on the line, the last thing the Master said, and the three buttons, each
/// made by `button` (an intent's in the widget).
public struct LiveCommandView<Button: View>: View {
    let content: LiveContent
    let island: Bool
    let button: (LiveCommand.Action, Bool) -> Button

    public init(content: LiveContent, island: Bool = false, @ViewBuilder button: @escaping (LiveCommand.Action, Bool) -> Button) {
        self.content = content
        self.island = island
        self.button = button
    }

    public var body: some View {
        let muted = LiveCommand.muted(content)
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    Image(systemName: muted ? "mic.slash.fill" : "headphones")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(LiveTone.color(content.tone, island: island))
                    LiveLine(content.title).font(.headline).foregroundStyle(LiveTone.text(island: island))
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if let timer = content.timer {
                        LiveClock(timer, alignment: .trailing)
                            .font(.footnote)
                            .foregroundStyle(LiveTone.faint(island: island))
                    }
                }
                if let subtitle = content.subtitle {
                    LiveLine(subtitle).font(.subheadline).foregroundStyle(LiveTone.faint(island: island))
                }
            }
            HStack(spacing: 8) {
                ForEach(LiveCommand.Action.allCases, id: \.self) { action in
                    button(action, muted)
                }
            }
        }
        .padding(.horizontal, island ? 6 : LiveStyle.margin)
        .padding(.vertical, island ? 4 : LiveStyle.vertical)
        .dynamicTypeSize(...DynamicTypeSize.large)
    }
}

#endif
