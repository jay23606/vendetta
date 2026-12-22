import VendettaKit
import SwiftUI

/// A provider's permission dialog as a card: the tool and what the call is
/// for, its command or edit folded to a few lines, why the provider asks, and
/// the dialog's own buttons. Once answered it is one quiet line saying how it
/// ended, which opens to the call; one that can no longer be answered from
/// here says how it still can be, or why not.
struct ApprovalCardView: View {
    @Environment(AppModel.self) private var model
    let card: ApprovalCard
    let message: Message
    /// Whether its buttons show (`MessageLook.showsButtons`); in another person's
    /// chat they stay the sharer's.
    var buttons = true
    @State private var opened = false
    @State private var pressed: String?
    /// The Allow that waits on the dialog of a call not shown whole, and since when it asks.
    @State private var allowing: Choice?
    @State private var asksSince = ContinuousClock.now

    var body: some View {
        Group {
            if card.open {
                asked
                    .padding(14)
                    .chatCard(edge: buttons ? Quiet.alarm.opacity(0.45) : Quiet.rule)
            } else {
                settled
            }
        }
        .frame(maxWidth: 520, alignment: .leading)
        .onChange(of: message.buttons) { _, _ in (pressed, allowing) = (nil, nil) }
        .onChange(of: card) { _, _ in allowing = nil }
        .onChange(of: buttons) { _, _ in allowing = nil }
        .alert(
            card.partial?.confirm ?? "", isPresented: Binding(get: { allowing != nil }, set: { if !$0 { allowing = nil } }),
            presenting: allowing
        ) { choice in
            Button(choice.text) {
                // Held as the card's answers are: a second tap on Allow answers nothing here.
                if Self.stood(since: asksSince) { press(choice) }
            }
            .accessibilityIdentifier("approval-partial-confirm")
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text(card.partial?.note ?? "")
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(card.open ? "approval-card" : "approval-settled")
        .onAppear { if card.open && message.edited == nil { Haptics.attention() } }
    }

    private var asked: some View {
        VStack(alignment: .leading, spacing: 10) {
            header
            call
            if let partial = card.partial { ApprovalNote(text: partial.note, tone: Quiet.askInk) }
            if buttons { ChatAnswers(request: message.id) { actions } }
            if let note = card.note { ApprovalNote(text: note) }
        }
    }

    /// What the provider asked to run: its title, the call, and why.
    @ViewBuilder private var call: some View {
        Text(card.title)
            .font(.callout.weight(.semibold))
            .foregroundStyle(Quiet.ink)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("approval-title")
        ApprovalCall(card: card)
        if let reason = card.reason {
            Text(reason)
                .font(.footnote)
                .foregroundStyle(Quiet.ink2)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("approval-reason")
        }
    }

    private var header: some View {
        AskHeader {
            KindIcon(symbol: ToolIcon.symbol(card.kind), color: Color(uiColor: Quiet.kindUI(card.kind)))
            Text(card.tool).font(.footnote).foregroundStyle(Quiet.ink2).lineLimit(1)
        }
    }

    private var actions: some View {
        let buttons = message.buttons.flatMap { $0 }
        let primary = buttons.first { ChoiceRole($0) != .cancel }
        return HStack(spacing: 8) {
            ForEach(buttons, id: \.self) { button in
                let role = ChoiceRole(button)
                Button(button.text, role: role == .destructive ? .destructive : role == .cancel ? .cancel : nil) { answer(button) }
                    .buttonStyle(ChatButtonStyle(primary: button == primary, dimmed: pressed != nil))
                .disabled(pressed != nil)
                .accessibilityIdentifier("approval-\(button.text)")
            }
        }
    }

    private var settled: some View {
        VStack(alignment: .leading, spacing: 4) {
            QuietLine(
                symbol: Self.symbol(card.outcome), tone: Self.tone(card.outcome), lead: card.outcome ?? "",
                what: opened ? card.tool : "\(card.tool) · \(card.title)", open: opened
            ) { opened.toggle() }
            .accessibilityLabel("\(card.outcome ?? ""): \(card.tool), \(card.title)")
            .accessibilityHint(opened ? "Folds the approval" : "Shows the call")
            if let note = card.note { ApprovalNote(text: note) }
            if opened {
                VStack(alignment: .leading, spacing: 10) { call }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(14)
                    .chatCard()
                    .transition(.opacity)
            }
        }
    }

    static func symbol(_ outcome: String?) -> String {
        switch outcome {
        case .some(let text) where text.hasPrefix("Allowed"): "checkmark.circle"
        case "Denied": "xmark.circle"
        default: "minus.circle"
        }
    }

    static func tone(_ outcome: String?) -> Color {
        switch outcome {
        case .some(let text) where text.hasPrefix("Allowed"): Quiet.liveInk
        case "Denied": Quiet.alarmInk
        default: Quiet.muted
        }
    }

    private func answer(_ button: Choice) {
        guard Self.asksFirst(button, card) else { return press(button) }
        asksSince = .now
        allowing = button
    }

    /// Whether `button` lets a call go that the card does not show whole. A refusal goes at once.
    static func asksFirst(_ button: Choice, _ card: ApprovalCard) -> Bool {
        card.partial != nil && ChoiceRole(button) != .cancel && ChoiceRole(button) != .destructive && !button.data.hasSuffix(":deny")
    }

    static func stood(since: ContinuousClock.Instant) -> Bool {
        ContinuousClock.now - since >= .milliseconds(Kit.constants.answerGuardMs)
    }

    private func press(_ button: Choice) {
        pressed = button.data
        model.press(button, on: message)
        // A press the server answers only with a toast must not lock the card.
        Task {
            try? await Task.sleep(nanoseconds: 8_000_000_000)
            if pressed == button.data { pressed = nil }
        }
    }
}

/// A call as every screen draws it, whole: its file, its command, an edit's lines, then its other arguments,
/// each folded by itself.
struct ApprovalCall: View {
    let card: ApprovalCard

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let path = card.path {
                Label {
                    Text(path)
                        .font(.system(.footnote, design: .monospaced))
                        .unhyphenated()
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("approval-path")
                } icon: {
                    Image(systemName: "doc").font(.caption)
                }
                .foregroundStyle(Quiet.ink2)
                .labelStyle(.titleAndIcon)
            }
            if let code = card.code { ApprovalCode(code: code, folded: card.codeFolded) }
            if !card.diff.isEmpty { ApprovalDiff(lines: card.diff, folded: Int(card.diffFolded)) }
            if let args = card.args { ApprovalCode(code: args, folded: card.argsFolded, id: "approval-args") }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A chat card's button: the one that goes on filled with ink, which reads in light and dark whatever
/// the project's colour, the others outlined.
struct ChatButtonStyle: ButtonStyle {
    var primary = false
    /// As wide as its share of the row.
    var fills = true
    /// Whether it draws as one that takes no press; nil goes by whether it does. An answer held for a moment does not.
    var dimmed: Bool?
    static let radius: CGFloat = 10
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: Self.radius, style: .continuous)
        configuration.label
            .secondFont(.semibold)
            .lineLimit(1)
            .minimumScaleFactor(0.8)
            // Buttons side by side keep one size in large letters.
            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
            .foregroundStyle(primary ? Quiet.paper : configuration.role == .destructive ? Quiet.alarmInk : Quiet.ink)
            .padding(.horizontal, 14)
            .frame(maxWidth: fills ? .infinity : nil, minHeight: 44)
            .background(primary ? Quiet.ink : Quiet.paper, in: shape)
            .overlay(shape.strokeBorder(primary ? .clear : Quiet.rule2))
            .opacity(dimmed ?? !enabled ? 0.45 : configuration.isPressed ? 0.7 : 1)
            .contentShape(shape)
    }
}

/// What leads a card that waits for the owner: that it needs them, then what asks, under it where one line has no room.
struct AskHeader<Asks: View>: View {
    @ViewBuilder var asks: Asks

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 6) {
                needs
                Spacer(minLength: 8)
                asks
            }
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) { needs }
                HStack(spacing: 6) { asks }
            }
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var needs: some View {
        StateGlyph(state: .approval, size: 14).accessibilityHidden(true)
        Text("Needs your approval").font(.footnote.weight(.semibold)).foregroundStyle(Quiet.alarmInk)
    }
}

/// How a card that lost its buttons can still be answered, or why not.
struct ApprovalNote: View {
    let text: String
    /// Its colour where it warns.
    var tone: Color?

    var body: some View {
        Label {
            Text(text)
                .font(.footnote)
                .foregroundStyle(tone ?? Quiet.ink2)
                .fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: "info.circle")
                .font(.footnote)
                .foregroundStyle(tone ?? Quiet.muted)
        }
        .labelStyle(.titleAndIcon)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(tone == nil ? "answerable-note" : "partial-note")
    }
}

/// A command or a call's arguments, monospaced, folded to its first lines until opened.
struct ApprovalCode: View {
    let code: String
    let folded: String?
    var id = "approval-code"
    @State private var open = false
    @Environment(\.chatScroll) private var scroll

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(open || folded == nil ? code : folded!)
                .font(.system(.footnote, design: .monospaced))
                .foregroundStyle(Quiet.ink)
                .unhyphenated()
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier(id)
            if let folded {
                FoldToggle(open: open, hidden: Self.lines(code) - Self.lines(folded)) {
                    scroll?.holdPlace()
                    withAnimation(.quietMotion) { open.toggle() }
                }
            }
        }
        .padding(10)
        .background(Quiet.codeGround, in: RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous).strokeBorder(Quiet.rule))
    }

    static func lines(_ text: String) -> Int { text.split(separator: "\n", omittingEmptySubsequences: false).count }
}

/// An edit's lines, taken out and put in, folded like a command.
struct ApprovalDiff: View {
    let lines: [DiffLine]
    let folded: Int
    @State private var open = false
    @Environment(\.chatScroll) private var scroll

    var body: some View {
        let shown = open ? lines : Array(lines.prefix(folded))
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(shown.enumerated()), id: \.offset) { _, line in
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(line.sign == " " ? " " : line.sign)
                        .foregroundStyle(line.sign == "+" ? Quiet.add : line.sign == "-" ? Quiet.remove : Quiet.faint)
                    Text(line.text.isEmpty ? " " : line.text)
                        .foregroundStyle(line.sign == " " ? Quiet.muted : Quiet.ink)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .font(.system(.footnote, design: .monospaced))
                .padding(.horizontal, 10)
                .padding(.vertical, 1)
                // A shape of its own: a plain colour takes the block's round corners, line by line.
                .background { Rectangle().fill(line.sign == "+" ? Quiet.diffAdd : line.sign == "-" ? Quiet.diffRemove : .clear) }
            }
            if lines.count > folded {
                FoldToggle(open: open, hidden: lines.count - folded) {
                    scroll?.holdPlace()
                    withAnimation(.quietMotion) { open.toggle() }
                }
                .padding(.horizontal, 10)
                .padding(.top, 6)
            }
        }
        .padding(.vertical, 8)
        .unhyphenated()
        .textSelection(.enabled)
        .background(Quiet.codeGround, in: RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous).strokeBorder(Quiet.rule))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("approval-diff")
    }
}

private extension View {
    /// Breaks a long word without a hyphen, which would read as part of a command or a path: the words are in no language.
    func unhyphenated() -> some View { typesettingLanguage(Locale.Language(identifier: "zxx")) }
}

private struct FoldToggle: View {
    let open: Bool
    /// How many lines the fold hides.
    let hidden: Int
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Label(open ? "Show less" : "Show \(hidden) more lines", systemImage: open ? "chevron.up" : "chevron.down")
                .font(.caption.weight(.medium))
                .foregroundStyle(Quiet.ink2)
                .labelStyle(.titleAndIcon)
                .frame(minHeight: 28)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("approval-fold")
    }
}
