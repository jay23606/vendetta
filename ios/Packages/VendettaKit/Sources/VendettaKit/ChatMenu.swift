import Foundation

/// What can be done to a chat wherever it is listed or shown, as the kit's
/// chat menus name it (`crates/kit/src/chat_menu.rs`): a toggle names what it does now.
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
    // The open chat's bar.
    case photos, refresh, search
    /// Shows or folds in-between responses.
    case inBetween
    /// Asks the root chat for its agents.
    case agents
    case newInTeam
    /// Where the plugins' items go.
    case plugins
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
    /// A toggle's state: Show In-Between Responses.
    public let checked: Bool?
}

/// Which of a chat's menus the kit lists.
public enum ChatMenuKind: Sendable {
    /// A row's, the overview's, or a board window's.
    case row
    /// The open chat's bar.
    case bar
    /// A row's swipe actions: leading, then trailing.
    case swipes

    var kit: KitMenuKind {
        switch self {
        case .row: .row
        case .bar: .bar
        case .swipes: .swipes
        }
    }
}

extension ChatAction {
    /// What the kit's menus call it, asked once for every action.
    public var title: String { Self.titles[self] ?? "" }
    private static let titles = Dictionary(uniqueKeysWithValues: allCases.map { ($0, chatActionTitle(action: $0.rawValue)) })


    /// Menus by what decides them: SwiftUI builds a row's swipes and menu with the
    /// row, so each is asked of the kit only when its chat or context changes.
    private struct MenuKey: Hashable {
        let kind: KitMenuKind
        let chat: KitMenuChat
        let context: KitMenuContext
        let names: [String: String]
    }
    nonisolated(unsafe) private static var menus: [MenuKey: [[ChatMenuItem]]] = [:]
    private static let menusLock = NSLock()

    /// A chat's menu in sections, as the kit decides it. `open` puts Open Chat
    /// and a voice note first, where nothing else opens the chat; `interrupt`
    /// lists Interrupt where the agent's terminal shows; `under` is the manager
    /// its row is drawn beneath, `names` its managers' titles; `pending` the
    /// actions on their way to the server.
    /// `kind` picks the bar's menu (`topic` nil for the root chat, `folds`
    /// whether in-between responses fold) or the swipe actions.
    public static func items(
        _ kind: ChatMenuKind = .row, for topic: Topic?, interrupt: Bool = false, open: Bool = false, voice: Bool = true,
        voiceMode: Bool = false, unread: Bool = false, unreachable: Bool = false, pinned: Bool = false, under: String? = nil,
        names: [String: String] = [:], pending: [ChatAction] = [], folds: Bool = false
    ) -> [[ChatMenuItem]] {
        KitCalls.count += 1
        let chat = topic.map { topic in KitMenuChat(
            master: topic.master, manager: topic.manager, managers: topic.managers, muted: topic.muted,
            kept: topic.kept, ephemeral: topic.ephemeral, declared: topic.declared != nil,
            startable: topic.declared?.startable == true, starting: topic.starting,
            retry: topic.start?.phase == .failed && topic.start?.retry == true,
            running: topic.state == .running, exited: topic.state == .exited,
            shared: topic.shared.map { $0.state == .linked }, stopping: topic.stoppingMs != nil,
            update: topic.staleBuild != nil)
        } ?? KitMenuChat(
            master: false, manager: false, managers: [], muted: false, kept: false, ephemeral: false, declared: false,
            startable: false, starting: false, retry: false, running: false, exited: false, shared: nil, stopping: false,
            update: false)
        let context = KitMenuContext(
            window: open, interrupt: interrupt, voice: voice, voiceMode: voiceMode, unread: unread,
            unreachable: unreachable, pinned: pinned, under: under, pending: pending.map(\.rawValue), root: topic == nil,
            folds: folds)
        let key = MenuKey(kind: kind.kit, chat: chat, context: context, names: names)
        menusLock.lock()
        defer { menusLock.unlock() }
        if let menu = menus[key] { return menu }
        let menu = chatMenu(kind: kind.kit, chat: chat, context: context, names: names).map { section in
            section.compactMap { item in
                ChatAction(rawValue: item.action).map {
                    ChatMenuItem(
                        action: $0, title: item.title, destructive: item.destructive, enabled: item.enabled, badge: item.badge,
                        checked: item.checked)
                }
            }
        }
        // Chats and their states come and go: start over well before it grows.
        if menus.count > 2_000 { menus.removeAll() }
        menus[key] = menu
        return menu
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

/// Calls of the wrappers a chat row could reach the kit through, answered
/// from a cache or not: its menus and swipes, Stop, and references. Tests
/// count them while a list draws.
public enum KitCalls {
    nonisolated(unsafe) public static var count = 0
}
