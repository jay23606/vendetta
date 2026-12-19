import Foundation
import VendettaKit

/// What a chat's row says on its second line and in its right column, worked out when its newest message
/// changes: the question or command it waits on, else its latest words, and when that happened.
/// Rows read it ready and never look into the chat.
struct RowLines: Equatable {
    var subtitle = ""
    var sinceMs: Int64?
    init() {}

    init(latest message: Message?, state: AgentState) {
        guard let message else { return }
        sinceMs = message.ts
        if state == .question, let card = QuestionCard(message: message) {
            subtitle = Self.oneLine(card.prompt)
        } else {
            subtitle = Self.oneLine(message.text)
        }
    }

    /// The text's first lines run together: Markdown marks, fences and runs of blanks gone.
    static func oneLine(_ text: String) -> String {
        var line = text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !$0.hasPrefix("```") }.prefix(2).joined(separator: " ")
        line = line.replacingOccurrences(of: "**", with: "").replacingOccurrences(of: "`", with: "")
        while line.hasPrefix("#") || line.hasPrefix(">") { line.removeFirst() }
        return String(line.trimmingCharacters(in: .whitespaces).prefix(160))
    }

    /// How long ago, as the right column reads it: `now`, `44m`, `2h`, `3d`.
    static func ago(_ ms: Int64, now: Date) -> String {
        let seconds = Int(now.timeIntervalSince1970 - Double(ms) / 1000)
        switch seconds {
        case ..<60: return "now"
        case ..<3600: return "\(seconds / 60)m"
        case ..<86400: return "\(seconds / 3600)h"
        default: return "\(seconds / 86400)d"
        }
    }
}
