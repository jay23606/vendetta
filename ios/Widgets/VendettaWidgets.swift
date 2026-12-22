import ActivityKit
import LiveActivity
import SwiftUI
import WidgetKit

/// Vendetta's Live Activities: the status of the owner's agents and an
/// agent's own, both `VendettaActivity`, started and updated by the server's
/// pushes. The views are LiveActivity's, which the app draws too.
@main
struct VendettaWidgets: WidgetBundle {
    var body: some Widget {
        VendettaLiveActivity()
    }
}

struct VendettaLiveActivity: Widget {
    /// An answer's button runs its intent in the app; an approval's behind Face ID.
    static let answers = LiveAnswerButton { ask, option, primary, island in
        AnyView(AnswerButton(ask: ask, option: option, primary: primary, island: island))
    }

    var body: some WidgetConfiguration {
        ActivityConfiguration(for: VendettaActivity.self) { context in
            let presentation = LivePresentation(kind: context.attributes.kind, content: context.state)
            Group {
                if context.attributes.kind == .command {
                    LiveCommandView(content: context.state) { action, muted in CommandButton(action: action, muted: muted) }
                } else {
                    LiveLockScreenView(kind: context.attributes.kind, content: context.state)
                        .environment(\.liveAnswerButton, Self.answers)
                }
            }
            // The system's own material, legible over any wallpaper.
            .activityBackgroundTint(nil)
            .activitySystemActionForegroundColor(LiveTone.color(presentation.tone))
            .widgetURL(context.attributes.kind == .command ? URL(string: "vendetta://command") : context.state.link)
        } dynamicIsland: { context in
            let kind = context.attributes.kind
            let content = context.state
            let presentation = LivePresentation(kind: kind, content: content)
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    if kind != .command {
                        // "Nothing running" is wider than the room beside the camera, and has room beneath it.
                        LiveExpandedLeading(kind: kind, content: content)
                            .dynamicIsland(verticalPlacement: presentation.isQuiet ? .belowIfTooWide : .default)
                    }
                }
                DynamicIslandExpandedRegion(.trailing) { if kind != .command { LiveExpandedTrailing(kind: kind, content: content) } }
                DynamicIslandExpandedRegion(.center) { if kind != .command { LiveExpandedCenter(kind: kind, content: content) } }
                DynamicIslandExpandedRegion(.bottom) {
                    if kind == .command {
                        LiveCommandView(content: content, island: true) { action, muted in
                            CommandButton(action: action, muted: muted, island: true)
                        }
                    } else {
                        LiveExpandedBottom(kind: kind, content: content)
                            .environment(\.liveAnswerButton, Self.answers)
                    }
                }
            } compactLeading: {
                LiveCompactLeading(kind: kind, content: content)
            } compactTrailing: {
                LiveCompactTrailing(kind: kind, content: content)
            } minimal: {
                LiveMinimal(kind: kind, content: content)
            }
            .keylineTint(LiveTone.color(presentation.tone, island: true))
            .widgetURL(content.link)
        }
    }
}

/// A command mode button: its intent runs in the app, even from the lock screen.
struct CommandButton: View {
    let action: LiveCommand.Action
    let muted: Bool
    var island = false

    var body: some View {
        #if !targetEnvironment(simulator)
            Button(intent: CommandLineIntent(action)) {
                LiveCommandLabel(action, muted: muted, island: island)
            }
            .buttonStyle(.plain)
        #else
            LiveCommandLabel(action, muted: muted, island: island)
        #endif
    }
}

/// An answer's button: an App Intent, so it works from the lock screen. The
/// simulator's App Intents lack what this needs, so it draws only the label.
struct AnswerButton: View {
    let ask: LiveContent.Ask
    let option: LiveContent.Option
    let primary: Bool
    let island: Bool

    var body: some View {
        #if !targetEnvironment(simulator)
            if ask.approval {
                Button(intent: ApprovalLineIntent(ask, option)) {
                    LiveAnswerLabel(option.label, primary: primary, locked: primary, island: island)
                }
                .buttonStyle(.plain)
            } else {
                Button(intent: AnswerLineIntent(ask, option)) {
                    LiveAnswerLabel(option.label, primary: primary, island: island)
                }
                .buttonStyle(.plain)
            }
        #else
            LiveAnswerLabel(option.label, primary: primary, locked: ask.approval && primary, island: island)
        #endif
    }
}
