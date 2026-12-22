import SwiftUI
import UIKit

/// The answers of a request in a chat, held still as `AnswerGuard` does: since they were first drawn, their request
/// changed, or the chat moved them on the screen by itself. The reader's scrolling holds none. Nil holds nothing.
struct ChatAnswers<Answers: View>: View {
    let request: String?
    let answers: Answers
    @Environment(\.chatScroll) private var scroll
    @Environment(\.chatRowID) private var row

    init(request: String?, @ViewBuilder answers: () -> Answers) {
        self.request = request
        self.answers = answers()
    }

    var body: some View {
        // Further than a card is tall, so no move within it undoes one of the chat's.
        let shifted = CGFloat(row.flatMap { scroll?.answers.shifts[$0] } ?? 0) * 100_000
        AnswerGuard(request: request) { answers }
            .environment(\.cardsTop, shifted)
            .environment(\.answerStands, scroll?.answers.stands)
    }
}

/// How often the rows with answers came to stand somewhere else without the reader scrolling them there.
@MainActor @Observable final class AnswerRows {
    /// By row, of those the chat still asks in.
    private(set) var shifts: [String: Int] = [:]
    @ObservationIgnored let stands = AnswerStands()
    /// Where each last stood; none for one out of sight.
    @ObservationIgnored private var places: [String: CGFloat] = [:]

    /// The list placed its rows. `place` says where one in sight stands, the reader's own scrolling taken out;
    /// `reading` that the reader scrolls now, which alone explains one coming into sight.
    func placed(_ rows: Set<String>, reading: Bool, _ place: (String) -> CGFloat?) {
        // One that stops asking is forgotten, and where the answers stood with it: asked again, they wait again.
        if shifts.keys.contains(where: { !rows.contains($0) }) {
            shifts = shifts.filter { rows.contains($0.key) }
            stands.ready = stands.ready.filter { rows.contains($0.key) }
        }
        var now: [String: CGFloat] = [:]
        for row in rows {
            guard let at = place(row) else { continue }
            now[row] = at
            if places[row].map({ abs($0 - at) >= 1 }) ?? !reading { shifts[row, default: 0] += 1 }
        }
        places = now
    }
}

extension ChatScroll {
    /// The reader's drag or its glide. A finger that only rests on the list moves nothing.
    var reading: Bool { view.map { $0.isDragging || $0.isDecelerating } ?? false }

    /// The rows whose answers can be seen: they stand at a row's end.
    var asksInSight: [String] {
        guard let view, view.window != nil else { return [] }
        let shown = view.bounds.inset(by: view.adjustedContentInset)
        return asks.filter { row in layout.frame(of: row).map { $0.maxY > shown.minY && $0.maxY <= shown.maxY + 1 } ?? false }
    }

    func placedAnswers() {
        guard let view else { return }
        let shown = view.bounds.inset(by: view.adjustedContentInset)
        answers.placed(asks, reading: reading) { row in
            guard let frame = layout.frame(of: row), frame.intersects(shown) else { return nil }
            return frame.minY - view.contentOffset.y + readerMoved
        }
    }

    /// How much grew below a request in sight since the chat last came to its end: it rests that far short of the
    /// end, so the request stays where it is. None once no request is in sight. Asked as the list places its rows (`ChatLayout.grown`).
    func grown(room: CGFloat) -> CGFloat {
        let growth = kept.flatMap { kept in layout.below(kept.id).map { max($0 - kept.below, 0) } } ?? 0
        // Scrolled up, nothing under the reader moves.
        guard following else { return growth }
        guard !asks.isEmpty, let id = layout.ids.last(where: { asks.contains($0) && (layout.below($0) ?? room) - growth < room }),
            let below = layout.below(id)
        else {
            kept = nil
            return 0
        }
        if id != kept?.id {
            // Only once what is below it has its height: settling is not growing.
            guard kept != nil || layout.measuredBelow(id) else { return 0 }
            kept = (id, below - growth)
        }
        return growth
    }

    /// At the very end again, whatever grew: what grows from now on counts anew.
    func reachedEnd() {
        kept = nil
        layout.grown = 0
        layout.invalidateLayout()
    }
}
