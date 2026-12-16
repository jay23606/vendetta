import Foundation

// Chats of a project another person shares (docs/app-protocol.md, "Shares").

// MARK: Access

/// What this person may do in a chat: their own, or one of a project another
/// person shares, in full but for what stays the sharer's.
public struct ChatAccess: Equatable, Sendable {
    /// Who shares it; nil for this person's own chat.
    public var shared: WireSharedFrom?

    public init(_ shared: WireSharedFrom?) {
        self.shared = shared
    }

    public var own: Bool { shared == nil }
    /// The sharer's Vendetta answers; a shared chat it does not takes no input.
    public var reachable: Bool { shared.map { $0.state == .linked } ?? true }

    /// Prompts, images, page sends, answers, interrupts, slash commands, `/photo`,
    /// and resuming the conversation: anyone's while the sharer answers.
    public var drives: Bool { reachable }
    /// Stop, delete, rename, keep, a picture, teams, and approvals: the sharer's.
    public var manages: Bool { own }

    /// Why there is no composer, in place of it; nil when there is one.
    public var composerNote: String? {
        shared.flatMap { sharingComposerNote(by: $0.by, linked: $0.state == .linked) }
    }
}

extension WireSharedFrom {
    /// "Shared by Georgi".
    public var label: String { "Shared by \(by)" }
    /// "Georgi's Vendetta is not reachable", while it is not.
    public var stateNote: String? { sharingStateNote(by: by, linked: state == .linked) }
    public var accessibilityLabel: String { sharingAccessibility(by: by, linked: state == .linked) }
}

/// "Shared with Ana", "Shared with Ana and Ben", "Shared with Ana, Ben, and 2 others".
public func sharedWith(_ shares: [WireShareTo]) -> String? {
    nameSharedWith(names: shares.map(\.name))
}

extension Topic {
    public var access: ChatAccess { ChatAccess(shared) }
}
