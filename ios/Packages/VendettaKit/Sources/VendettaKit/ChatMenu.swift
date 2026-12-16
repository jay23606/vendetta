import Foundation

/// What can be done to a chat wherever it is listed or shown, as the kit's
/// chat menu names it (`crates/kit/src/chat_menu.rs`): a toggle names what it does now.
public enum ChatAction: String, CaseIterable, Sendable {
    case open, interrupt, voiceNote
    /// Marks the chat read, and a manager's team at any depth with it.
    case read
    /// Pins the chat's agent to the top of its project's list for every
    /// device, or no longer.
    case pin, unpin
    case mute, unmute
    /// Keeps the conversation from auto-delete, or no longer.
    case keep, unkeep
    /// Makes the conversation go once idle for a while, or no longer.
    case ephemeral, notEphemeral
    /// The agent's usage and context.
    case usage
    case terminal
    /// Talks with the chat.
    case voiceMode
    case rename, picture
    /// Takes a member out of a team: beneath a manager, that manager's;
    /// elsewhere, every team it is in.
    case removeFromManager
    /// Chooses the agent's managers.
    case managers
    /// What the agents a manager creates run with.
    case teamChoices
    /// Ends a manager's team; its members stay, free.
    case stopManaging
    /// Starts a declared agent that is paused or failed (`start_declared`).
    case start
    /// Runs a new agent's failed start again in its chat (`agents retry`).
    case retry
    /// Stops a live agent and resumes its conversation on the harness build a launch starts now.
    case restart
    /// A declared agent's stop: it pauses, not restarted until started.
    case pause
    case stop, delete
}

/// One item of a chat's menu, as the kit words it.
public struct ChatMenuItem: Hashable, Sendable {
    public let action: ChatAction
    public let title: String
    /// Stopping and deleting end the agent; both ask first.
    public let destructive: Bool
    public let enabled: Bool
    /// Counted on the menu's button: a waiting update for Restart.
    public let badge: String?
}

extension ChatAction {
    /// A chat's menu in sections, as the kit decides it. `open` puts Open Chat
    /// and a voice note first, where nothing else opens the chat; `interrupt`
    /// lists Interrupt where the agent's terminal shows; `under` is the manager
    /// its row is drawn beneath, `names` its managers' titles; `pending` the
    /// actions on their way to the server.
    public static func items(
        for topic: Topic, interrupt: Bool, open: Bool = false, voice: Bool = true, voiceMode: Bool = false,
        unread: Bool = false, unreachable: Bool = false, pinned: Bool = false, under: String? = nil,
        names: [String: String] = [:], pending: [ChatAction] = []
    ) -> [[ChatMenuItem]] {
        let chat = KitMenuChat(
            master: topic.master, manager: topic.manager, managers: topic.managers, muted: topic.muted,
            kept: topic.kept, ephemeral: topic.ephemeral, declared: topic.declared != nil,
            startable: topic.declared?.startable == true, starting: topic.starting,
            retry: topic.start?.phase == .failed && topic.start?.retry == true,
            running: topic.state == .running, exited: topic.state == .exited,
            shared: topic.shared.map { $0.state == .linked }, stopping: topic.stoppingMs != nil,
            update: topic.staleBuild != nil)
        let context = KitMenuContext(
            window: open, interrupt: interrupt, voice: voice, voiceMode: voiceMode, unread: unread,
            unreachable: unreachable, pinned: pinned, under: under, pending: pending.map(\.rawValue))
        return chatMenu(chat: chat, context: context, names: names).map { section in
            section.compactMap { item in
                ChatAction(rawValue: item.action).map {
                    ChatMenuItem(action: $0, title: item.title, destructive: item.destructive, enabled: item.enabled, badge: item.badge)
                }
            }
        }
    }

    /// The actions of `items`, in its sections.
    public static func menu(
        for topic: Topic, interrupt: Bool, open: Bool = false, voice: Bool = true, voiceMode: Bool = false,
        unread: Bool = false, unreachable: Bool = false, pinned: Bool = false
    ) -> [[ChatAction]] {
        items(
            for: topic, interrupt: interrupt, open: open, voice: voice, voiceMode: voiceMode, unread: unread,
            unreachable: unreachable, pinned: pinned
        ).map { $0.map(\.action) }
    }
}
