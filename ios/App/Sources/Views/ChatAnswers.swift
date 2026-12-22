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
            .onChange(of: row, initial: true) { was, now in
                if let was, was != now { scroll?.answers.drop(was) }
                if let now { scroll?.answers.watch(now) }
            }
    }
}

/// How often a chat's list moved the rows with answers by itself.
@MainActor @Observable final class AnswerRows {
    /// By row.
    private(set) var shifts: [String: Int] = [:]
    @ObservationIgnored let stands = AnswerStands()
    @ObservationIgnored private var watched: Set<String> = []
    /// Where each stands on the screen; none for one out of sight.
    @ObservationIgnored private var places: [String: CGFloat] = [:]

    func watch(_ row: String) { watched.insert(row) }

    func drop(_ row: String) {
        watched.remove(row)
        places[row] = nil
    }

    /// The list placed its rows: `place` says where on the screen one stands, `scrolled` that the reader moves them.
    func placed(scrolled: Bool, _ place: (String) -> CGFloat?) {
        for row in watched {
            let now = place(row)
            if let was = places[row], let now, abs(now - was) >= 1, !scrolled { shifts[row, default: 0] += 1 }
            places[row] = now
        }
    }
}

extension ChatScroll {
    func placedAnswers() {
        guard let view else { return }
        let shown = view.bounds
        answers.placed(scrolled: view.isTracking || view.isDragging || view.isDecelerating) { row in
            guard let index = layout.index[row], let frame = layout.layoutAttributesForItem(at: IndexPath(item: index, section: 0))?.frame,
                frame.intersects(shown)
            else { return nil }
            return frame.minY - shown.minY
        }
    }
}
