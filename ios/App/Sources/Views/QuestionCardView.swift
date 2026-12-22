import VendettaKit
import SwiftUI

/// A native card for the router's question menus. Every tap sends exactly the
/// router's own button; nothing is answered automatically.
struct QuestionCardView: View {
    @Environment(AppModel.self) private var model
    let card: QuestionCard
    let message: Message
    /// Makes the chat's composer reply to this card, as a row's Reply does.
    var reply: (Message) -> Void = { _ in }
    /// Whether its buttons show (`MessageLook.showsButtons`); without them its
    /// options show but take no answer from here.
    var buttons = true
    /// Why it takes no answer here, as its look says it (`MessageLook.askedNote`).
    var note: String? = nil
    @State private var pending: String?
    /// Multi-select ticks the router has acknowledged only with a toast; it
    /// keeps its buttons live instead of redrawing the card.
    @State private var toggled: Set<String> = []

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                StateGlyph(state: .question, size: 14).accessibilityHidden(true)
                Text(card.review ? "Review your answers" : "Question")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(Quiet.askInk)
                Spacer()
                if let step = card.step, let steps = card.steps, steps > 1 {
                    Text("\(step) of \(steps)").font(Quiet.Fonts.time).monospacedDigit().foregroundStyle(Quiet.muted)
                }
            }
            if !card.prompt.isEmpty {
                Text(card.prompt)
                    .font(card.review ? .callout : .callout.weight(.semibold))
                    .foregroundStyle(Quiet.ink)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if card.multi {
                Text("Choose any, then Done.").font(.footnote).foregroundStyle(Quiet.ink2)
            }
            ChatAnswers(request: buttons ? page : nil) {
                VStack(alignment: .leading, spacing: 10) { answers }
            }
            if !buttons, let note {
                ApprovalNote(text: note)
            }
        }
        .padding(14)
        .chatCard(edge: buttons ? Quiet.ask.opacity(0.45) : Quiet.rule)
        .frame(maxWidth: 520, alignment: .leading)
        .onChange(of: message.text) { _, _ in
            pending = nil
            toggled = []
        }
        .onChange(of: message.buttons) { _, _ in
            pending = nil
            toggled = []
        }
        // A container: on iOS 27 an identifier on a group replaces its parts' own (option-N).
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("question-card")
        .onAppear { if message.edited == nil { Haptics.attention() } }
    }

    /// Each page asks anew; a tick on one does not.
    private var page: String { "\(message.id) \(card.step ?? 0) \(card.prompt)" }

    @ViewBuilder private var answers: some View {
        VStack(spacing: 8) {
            ForEach(card.options) { option in
                let ticked = option.selected != toggled.contains(option.button.data)
                OptionRow(option: option, selected: ticked, multi: card.multi, busy: !buttons || pending != nil) {
                    if card.multi {
                        Haptics.select()
                        toggled.formSymmetricDifference([option.button.data])
                        model.press(option.button, on: message)
                    } else {
                        tap(option.button)
                    }
                }
            }
        }
        ForEach(card.extras, id: \.self) { extra in
            Text(extra).font(.footnote).foregroundStyle(Quiet.ink2)
        }
        if buttons && !card.actions.isEmpty {
            FlowButtons(buttons: card.actions, busy: pending != nil) { tap($0) }
        }
    }

    private func tap(_ button: Choice) {
        // Other / custom and the note: the router only toasts, and the
        // owner's reply to this card from the composer is that answer.
        if button.role == .reply {
            model.press(button, on: message)
            reply(message)
            return
        }
        // A second tap before the card redraws sends nothing: a dialog's card
        // is answered by its first pick.
        guard pending == nil else { return }
        pending = button.data
        model.press(button, on: message)
        // A press the router answers only with a toast must not lock the card.
        Task {
            try? await Task.sleep(nanoseconds: 8_000_000_000)
            if pending == button.data { pending = nil }
        }
    }
}

struct OptionRow: View {
    let option: QuestionCard.Option
    var selected: Bool
    var multi: Bool
    var busy: Bool
    var action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 10) {
                if multi {
                    Image(systemName: selected ? "checkmark.square.fill" : "square")
                        .font(.body)
                        .foregroundStyle(selected ? Quiet.live : Quiet.muted)
                } else {
                    // Numbered; web answers with the digit keys.
                    Text("\(option.number)")
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(selected ? Quiet.ink : Quiet.muted)
                        .frame(minWidth: 10, alignment: .leading)
                        .padding(.top, 2)
                }
                VStack(alignment: .leading, spacing: 2) {
                    AdaptiveStack(spacing: 6) {
                        Text(option.label).font(.callout.weight(.medium)).foregroundStyle(Quiet.ink)
                            .multilineTextAlignment(.leading)
                        if option.recommended {
                            Text("Recommended").font(.footnote).foregroundStyle(Quiet.liveInk).fixedSize()
                        }
                    }
                    if let detail = option.detail {
                        Text(detail).font(.footnote).foregroundStyle(Quiet.ink2).multilineTextAlignment(.leading)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(selected ? Quiet.paper3 : Quiet.paper, in: RoundedRectangle(cornerRadius: ChatButtonStyle.radius, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: ChatButtonStyle.radius, style: .continuous).strokeBorder(selected ? Quiet.ink2 : Quiet.rule2))
            .contentShape(Rectangle())
        }
        .buttonStyle(AnswerButtonStyle())
        .disabled(busy)
        .opacity(busy ? 0.6 : 1)
        .accessibilityIdentifier("option-\(option.number)")
        .accessibilityLabel(option.label)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct FlowButtons: View {
    let buttons: [Choice]
    var busy: Bool
    var action: (Choice) -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 18) { items }
            VStack(alignment: .leading, spacing: 4) { items }
        }
    }

    var items: some View {
        ForEach(buttons, id: \.self) { button in
            let role = ChoiceRole(button)
            let primary = button.text == "Submit" || button.text == "Done"
            styled(
                Button(role: role == .cancel ? .cancel : nil) {
                    action(button)
                } label: {
                    Text(button.text).lineLimit(1)
                },
                primary: primary
            )
            .disabled(busy)
            .accessibilityIdentifier("action-\(button.text)")
        }
    }
}

extension FlowButtons {
    /// Submit and Done stay the strong button; the rest are text buttons.
    @ViewBuilder func styled(_ button: some View, primary: Bool) -> some View {
        if primary {
            button.buttonStyle(ChatButtonStyle(primary: true, fills: false, dimmed: busy))
        } else {
            button.buttonStyle(QueueAction())
        }
    }
}

extension QuestionThread.Ending {
    var label: String {
        switch self {
        case .answered: "Answered"
        case .cancelled: "Cancelled"
        case .resolved: "Closed"
        }
    }
}

/// A question that takes no more answers, all its pages as one quiet line:
/// how it ended and what it asked, and when it ended unanswered from here,
/// how it still can be answered or why not. It opens to the questions as
/// they were asked; nothing in it answers anything.
struct ResolvedQuestionView: View {
    let thread: QuestionThread
    @State private var open = false

    var body: some View {
        let titles = thread.titles
        let count = thread.questions.count
        VStack(alignment: .leading, spacing: 4) {
            QuietLine(
                symbol: "questionmark.circle",
                lead: count > 1 ? "\(count) questions · \(thread.ending.label)" : "Question · \(thread.ending.label)",
                what: open ? "" : titles.joined(separator: " · "), open: open
            ) { open.toggle() }
            .accessibilityLabel(
                "Question, \(thread.ending.label.lowercased())\(titles.isEmpty ? "" : ": " + titles.joined(separator: ", "))")
            .accessibilityHint(open ? "Hides the questions" : "Shows the questions as they were asked")
            .accessibilityIdentifier("resolved-question")
            if let note = thread.note { ApprovalNote(text: note) }
            if open { AskedQuestions(cards: thread.questions, replies: thread.answers) }
        }
        .frame(maxWidth: 520, alignment: .leading)
    }
}

/// Questions as they were asked, on one card.
struct AskedQuestions: View {
    let cards: [WireQuestion]
    /// What the owner typed in answer to each.
    var replies: [[Message]] = []

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(Array(cards.enumerated()), id: \.offset) { index, card in
                AskedQuestion(card: card, replies: replies.indices.contains(index) ? replies[index] : [], divided: index > 0)
            }
        }
        .padding(14)
        .chatCard()
        .transition(.opacity)
    }
}

/// One question as it was asked, its options listed, nothing to press.
struct AskedQuestion: View {
    let card: WireQuestion
    /// What the owner typed in answer to it.
    var replies: [Message] = []
    var divided = true

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if divided { Hairline() }
            if let step = card.step, let steps = card.steps, steps > 1 {
                Text("\(step) of \(steps)").font(.caption.monospacedDigit()).foregroundStyle(Quiet.ink2)
            }
            // A prompt of several lines leads with the question's header.
            let lines = card.prompt.split(separator: "\n", maxSplits: 1).map(String.init)
            VStack(alignment: .leading, spacing: 2) {
                Text(lines.first ?? "").secondFont(.semibold)
                if lines.count > 1 { Text(lines[1]).secondFont() }
            }
            .fixedSize(horizontal: false, vertical: true)
            ForEach(card.options, id: \.number) { option in
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text("\(option.number).").font(.footnote.monospacedDigit()).foregroundStyle(Quiet.ink2)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(option.recommended ? "\(option.label) (recommended)" : option.label)
                            .font(.footnote)
                        if let detail = option.detail {
                            Text(detail).font(.caption).foregroundStyle(Quiet.ink2)
                        }
                    }
                    .fixedSize(horizontal: false, vertical: true)
                }
            }
            ForEach(card.extras, id: \.self) { extra in
                Text(extra).font(.caption).foregroundStyle(Quiet.ink2)
            }
            ForEach(replies) { reply in
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text("\u{203A}").font(.footnote.weight(.semibold)).foregroundStyle(Quiet.muted)
                    Text(reply.text).font(.footnote).foregroundStyle(Quiet.ink)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Quiet.paper2, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                .accessibilityIdentifier("asked-reply")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

/// The answer the agent took, as one quiet line: what was asked and what was
/// picked. It opens to each question with what was picked, typed, or noted
/// under it, and with the menus it answered right before it, to the questions
/// as they were asked. A cancelled one says what it asked.
struct AnsweredCard: View {
    let answered: WireAnswered
    var thread: QuestionThread? = nil
    /// The answer as one line, from the message's look when no thread holds it.
    var receipt: Receipt? = nil
    @State private var open = false
    /// The questions as they were asked, shown under the answers.
    @State private var showsAsked = false
    @Environment(\.chatScroll) private var scroll
    @Environment(\.chatRowID) private var rowID

    var body: some View {
        let items = AnsweredQuestion.list(answered)
        VStack(alignment: .leading, spacing: 4) {
            if answered.cancelled { cancelled(items) } else { taken(items) }
        }
        .frame(maxWidth: 520, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(answered.cancelled ? "question-cancelled" : "answered-card")
    }

    private var asked: [WireQuestion] { thread?.questions ?? [] }

    @ViewBuilder private func cancelled(_ items: [AnsweredQuestion]) -> some View {
        QuietLine(
            symbol: "minus.circle", lead: "Question cancelled", what: items.map { $0.header ?? $0.question }.joined(separator: " · "),
            open: open, toggle: asked.isEmpty ? nil : { open.toggle() }
        )
        .accessibilityIdentifier("answered-questions")
        if open { AskedQuestions(cards: asked) }
    }

    @ViewBuilder private func taken(_ items: [AnsweredQuestion]) -> some View {
        let line = thread?.receiptLine ?? receipt
        let first = items.first
        let picked = first.map { ($0.choices + [$0.custom].compactMap { $0 }).joined(separator: ", ") } ?? ""
        QuietLine(
            symbol: "checkmark", lead: line?.lead ?? "You answered", what: line?.items.first?.question ?? first?.question ?? "",
            pick: line?.items.first?.answer ?? (picked.isEmpty ? "Nothing picked" : picked), more: max(items.count - 1, 0), open: open
        ) { open.toggle() }
        .accessibilityLabel(line?.text ?? "You answered: " + items.map(\.spoken).joined(separator: "; "))
        .accessibilityHint(open ? "Folds the answer" : "Shows the answer in full")
        .accessibilityIdentifier("answer-receipt")
        if open {
            VStack(alignment: .leading, spacing: 10) {
                ForEach(items) { item in
                    if item.id > 0 { Hairline() }
                    AnsweredItem(item: item)
                }
                if !asked.isEmpty {
                    Hairline()
                    showAsked
                    if showsAsked {
                        ForEach(Array(asked.enumerated()), id: \.offset) { index, card in
                            AskedQuestion(card: card, divided: index > 0)
                        }
                        .transition(.opacity)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(14)
            .chatCard()
            .transition(.opacity)
        }
    }

    private var showAsked: some View {
        Button {
            Haptics.select()
            scroll?.holdPlace(in: rowID)
            withAnimation(.quietMotion) { showsAsked.toggle() }
        } label: {
            HStack(spacing: 6) {
                LineChevron(open: showsAsked)
                Text(showsAsked ? "Hide what was asked" : "Show what was asked").font(.footnote.weight(.medium))
            }
            .foregroundStyle(Quiet.ink2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .tapArea(above: 10, below: 10)
        }
        .buttonStyle(.plain)
        .accessibilityHint(showsAsked ? "Hides the questions" : "Shows the questions as they were asked, with their options")
        .accessibilityIdentifier("answered-questions")
    }
}

struct AnsweredItem: View {
    let item: AnsweredQuestion

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 2) {
                Text(item.header ?? item.question)
                    .secondFont(.semibold)
                if item.header != nil {
                    Text(item.question).font(.footnote).foregroundStyle(Quiet.ink2)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            ForEach(Array(item.choices.enumerated()), id: \.offset) { _, choice in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Image(systemName: "checkmark")
                        .font(.footnote.weight(.bold))
                        .foregroundStyle(Quiet.live)
                    Text(choice).font(.callout.weight(.medium))
                }
                .fixedSize(horizontal: false, vertical: true)
            }
            if let custom = item.custom {
                HStack(alignment: .top, spacing: 8) {
                    Rectangle().fill(Quiet.rule2).frame(width: 1)
                    Text(custom).font(.callout)
                }
                .fixedSize(horizontal: false, vertical: true)
            }
            if item.isEmpty {
                Text("Nothing picked").secondFont().italic().foregroundStyle(Quiet.ink2)
            }
            if let note = item.note {
                Label {
                    Text(note)
                } icon: {
                    Image(systemName: "note.text")
                }
                .font(.footnote)
                .foregroundStyle(Quiet.ink2)
                .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(item.spoken)
    }
}
