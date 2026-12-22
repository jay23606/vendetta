import Foundation
import Observation
import VendettaKit

/// Tool calls the owner expanded in the open chat, and what the worker said of each
/// (`tool_detail`). Held in memory only: nothing is saved, and a chat's entries go when it closes.
@MainActor @Observable
final class ToolDetails {
    enum Entry: Equatable {
        case loading
        case loaded(WireToolDetail)
        /// The worker could no longer read the call; its line shows as it is.
        case unavailable
    }

    private(set) var entries: [String: Entry] = [:]
    private(set) var open: Set<String> = []
    /// Counts each change, for a view that must redraw whatever it was: a chat's rows measure again.
    private(set) var version = 0

    static func id(_ topic: String?, _ key: String) -> String { "\(topic ?? "")/\(key)" }

    func isOpen(_ id: String) -> Bool { open.contains(id) }
    func entry(_ id: String) -> Entry? { entries[id] }

    /// Closes the call; opens it otherwise. True when it opened and its detail should be asked for:
    /// all but a finished call already held.
    func toggle(_ id: String) -> Bool {
        version += 1
        if open.remove(id) != nil { return false }
        open.insert(id)
        if case .loaded(let detail)? = entries[id], detail.status != .running { return false }
        // A running call stays as it was while its new state is read.
        if entries[id] == nil { entries[id] = .loading }
        return true
    }

    func settle(_ id: String, _ entry: Entry) {
        settle([(id, entry)])
    }

    /// Several answers as one change: what observes the calls redraws once.
    func settle(_ answers: [(String, Entry)]) {
        guard !answers.isEmpty else { return }
        for (id, entry) in answers { entries[id] = entry }
        version += 1
    }

    /// Forgets a chat's calls, as it closes.
    func clear(topic: String?) {
        let prefix = "\(topic ?? "")/"
        version += 1
        entries = entries.filter { !$0.key.hasPrefix(prefix) }
        open = open.filter { !$0.hasPrefix(prefix) }
    }
}

extension AppModel {
    /// The owner tapped a tool line: its detail opens, read from the worker when it is not held.
    /// `arriving` is told as the answer is about to show, however long it took.
    func toggleToolDetail(topic: String?, key: String, arriving: (@MainActor () -> Void)? = nil) {
        let id = ToolDetails.id(topic, key)
        guard toolDetails.toggle(id) else { return }
        Task { [weak self] in
            guard let self else { return }
            var fields: [String: JSON] = ["type": "tool_detail", "key": .string(key)]
            if let topic { fields["topic"] = .string(topic) }
            let entry: ToolDetails.Entry
            if case .done(let frame) = await request(fields), let detail = Self.toolDetail(frame) {
                entry = .loaded(detail)
            } else {
                entry = .unavailable
            }
            arrived.append((id, entry, arriving))
            // Answers within a short window land together: All opens every call at once.
            if flushing == nil {
                flushing = Task { [weak self] in
                    try? await Task.sleep(nanoseconds: Self.answerWindow)
                    guard let self else { return }
                    // Closed meanwhile: the answer is dropped with it.
                    let answers = arrived.filter { toolDetails.isOpen($0.id) }
                    arrived = []
                    flushing = nil
                    for answer in answers { answer.arriving?() }
                    toolDetails.settle(answers.map { ($0.id, $0.entry) })
                }
            }
        }
    }

    /// How long answers to tool details gather before they show.
    static let answerWindow: UInt64 = 120_000_000

    /// The `detail` of a `tool_detail_result` frame.
    nonisolated static func toolDetail(_ frame: JSON) -> WireToolDetail? {
        guard frame["detail"] != .null, let data = try? JSONEncoder().encode(frame["detail"]) else { return nil }
        return try? JSONDecoder().decode(WireToolDetail.self, from: data)
    }
}
