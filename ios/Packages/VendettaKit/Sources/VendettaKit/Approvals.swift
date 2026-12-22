import Foundation

/// A provider's permission dialog as the chat's card shows it, from the
/// shared kit: its headline, folded command or edit, and how it ended.
public enum Approvals {
    /// The card a message's permission dialog shows; nil for any other message.
    public static func card(_ message: Message) -> ApprovalCard? {
        message.approval.flatMap(card)
    }

    public static func card(_ approval: WireApproval) -> ApprovalCard? {
        guard let data = try? JSONEncoder().encode(approval) else { return nil }
        return approvalCard(approval: String(decoding: data, as: UTF8.self))
    }

    /// Whether an open card in `messages` says what the agent waits on: it answers it here (`answers`), or
    /// says that the terminal does.
    public static func told(in messages: [Message], answers: (Message) -> Bool) -> Bool {
        messages.contains { message in
            guard let approval = message.approval, approval.decision == nil else { return false }
            return approval.terminal == true || answers(message)
        }
    }
}
