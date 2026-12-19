import Foundation
import Observation
import VendettaKit

/// What a chat's row says on its second line and in its right column, worked out when its newest message,
/// state or current tool changes: the question or command it waits on, else what it is doing, else its latest
/// words; and when its newest message came. Rows read it ready and never look into the chat. The kit's row
/// text replaces this once the lifecycle contract is in.
struct RowLines: Equatable {
    var subtitle = ""
    var sinceMs: Int64?

    init() {}

    init(latest message: Message?, state: AgentState, tool: CurrentTool?) {
        sinceMs = message?.ts
        subtitle = Self.line(message, state: state, tool: tool)
    }

    private static func line(_ message: Message?, state: AgentState, tool: CurrentTool?) -> String {
        if let message {
            if state == .approval, let card = Approvals.card(message) {
                // The whole command on one line: a continued one is not cut at its first.
                let command = (card.code ?? "").split(whereSeparator: \.isNewline)
                    .map { $0.trimmingCharacters(in: .whitespaces) }.joined(separator: " ")
                return oneLine(command.isEmpty ? card.title : command)
            }
            if state == .question, let card = QuestionCard(message: message) {
                // The card's own heading is its first line; the question is the last.
                let lines = card.prompt.split(whereSeparator: \.isNewline).map(String.init)
                let question = oneLine(lines.last ?? "")
                if !question.isEmpty { return question }
            }
        }
        if state == .running || state == .teamWorking, let call = tool?.call, !call.done {
            return oneLine([call.name, call.detail].compactMap { $0 }.joined(separator: " · "))
        }
        let words = oneLine(message?.text ?? "")
        return words.isEmpty ? state.label : words
    }

    /// The text's first lines run together: Markdown marks, fences and runs of blanks gone.
    static func oneLine(_ text: String) -> String {
        // Code fenced off is not a line of prose.
        var fenced = false
        var kept: [String] = []
        for raw in text.split(whereSeparator: \.isNewline) {
            let row = raw.trimmingCharacters(in: .whitespaces)
            if row.hasPrefix("```") {
                fenced.toggle()
            } else if !fenced && !row.isEmpty {
                kept.append(row)
            }
        }
        var line = kept.prefix(2).joined(separator: " · ")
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

/// One shared tick each minute for every row's time, running only while the home list shows.
@MainActor
@Observable
final class MinuteClock {
    private(set) var now = Date()
    @ObservationIgnored private var task: Task<Void, Never>?

    func run(_ on: Bool) {
        task?.cancel()
        task = nil
        guard on else { return }
        now = Date()
        task = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                let wait = 60 - Date().timeIntervalSince1970.truncatingRemainder(dividingBy: 60)
                try? await Task.sleep(for: .seconds(wait))
                guard !Task.isCancelled else { return }
                self?.now = Date()
            }
        }
    }
}
