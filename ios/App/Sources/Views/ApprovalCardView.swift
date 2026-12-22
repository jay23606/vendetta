import VendettaKit
import SwiftUI

/// A provider's permission dialog as a card: the tool and what the call is
/// for, its command or edit folded to a few lines, why the provider asks, and
/// the dialog's own buttons. Once answered it folds to one quiet line saying
/// how it ended, which opens on a tap; one that can no longer be answered from
/// here says how it still can be, or why not. Approvals in a row share one panel.
struct ApprovalCardView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.chatScroll) private var scroll
    let card: ApprovalCard
    let message: Message
    var place: GroupPlace = .alone
    /// Whether its buttons show (`MessageLook.showsButtons`); in another person's
    /// chat they stay the sharer's.
    var buttons = true
    @State private var opened = false
    @State private var pressed: String?

    var body: some View {
        Group {
            if card.open || opened {
                full
            } else {
                settled
            }
        }
        .frame(maxWidth: 520, alignment: .leading)
        .background(Quiet.paper2, in: shape)
        .overlay { shape.stroke(card.open && buttons ? Quiet.alarm.opacity(0.45) : Quiet.rule, lineWidth: 1).allowsHitTesting(false) }
        .onChange(of: message.buttons) { _, _ in pressed = nil }
        .accessibilityIdentifier(card.open ? "approval-card" : "approval-settled")
        .onAppear { if card.open && message.edited == nil { Haptics.attention() } }
    }

    private var shape: UnevenRoundedRectangle {
        let radius = Quiet.Metrics.cardRadius
        let top = place == .alone || place == .first || place == .none ? radius : 3
        let bottom = place == .alone || place == .last || place == .none ? radius : 3
        return UnevenRoundedRectangle(
            topLeadingRadius: top, bottomLeadingRadius: bottom, bottomTrailingRadius: bottom, topTrailingRadius: top,
            style: .continuous)
    }

    private var full: some View {
        VStack(alignment: .leading, spacing: 10) {
            if card.open {
                header
            } else {
                Button(action: toggle) { settledLine(open: true) }
                    .buttonStyle(.plain)
            }
            Text(card.title)
                .font(.callout.weight(.semibold))
                .foregroundStyle(Quiet.ink)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("approval-title")
            if let path = card.path, card.title != path {
                Label {
                    Text(path).font(.system(.footnote, design: .monospaced)).lineLimit(1).truncationMode(.middle)
                } icon: {
                    Image(systemName: "doc").font(.caption)
                }
                .foregroundStyle(Quiet.ink2)
                .labelStyle(.titleAndIcon)
            }
            if let code = card.code {
                ApprovalCode(code: code, folded: card.codeFolded)
            }
            if !card.diff.isEmpty {
                ApprovalDiff(lines: card.diff, folded: Int(card.diffFolded))
            }
            if let reason = card.reason {
                Text(reason)
                    .font(.footnote)
                    .foregroundStyle(Quiet.ink2)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("approval-reason")
            }
            if card.open && buttons {
                actions
            }
            if let note = card.note {
                ApprovalNote(text: note)
            }
        }
        .padding(14)
    }

    private var header: some View {
        HStack(spacing: 6) {
            StateGlyph(state: .approval, size: 14).accessibilityHidden(true)
            Text("Needs your approval").font(.footnote.weight(.semibold)).foregroundStyle(Quiet.alarmInk)
            Spacer(minLength: 8)
            Image(systemName: ToolIcon.symbol(card.kind)).font(.system(size: 13))
                .foregroundStyle(Color(uiColor: Quiet.kindUI(card.kind)))
            Text(card.tool).font(.footnote).foregroundStyle(Quiet.ink2)
        }
        .accessibilityElement(children: .combine)
    }

    private var actions: some View {
        let buttons = message.buttons.flatMap { $0 }
        let primary = buttons.first { ChoiceRole($0) != .cancel }
        return HStack(spacing: 8) {
            ForEach(buttons, id: \.self) { button in
                let role = ChoiceRole(button)
                Button(button.text, role: role == .destructive ? .destructive : role == .cancel ? .cancel : nil) { press(button) }
                    .buttonStyle(ChatButtonStyle(primary: button == primary))
                .disabled(pressed != nil)
                .accessibilityIdentifier("approval-\(button.text)")
            }
        }
    }

    private var settled: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button(action: toggle) { settledLine(open: false) }
                .buttonStyle(.plain)
            if let note = card.note {
                ApprovalNote(text: note)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
    }

    private func settledLine(open: Bool) -> some View {
        HStack(spacing: 6) {
            Image(systemName: Self.symbol(card.outcome))
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(Self.tone(card.outcome))
                .frame(width: 16)
            Text(card.outcome ?? "")
                .font(.footnote.weight(.medium))
                .foregroundStyle(Quiet.ink)
                .fixedSize()
            ToolIcon(name: card.tool)
            Text(open ? card.tool : "\(card.tool) · \(card.title)")
                .font(.footnote)
                .foregroundStyle(Quiet.ink2)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 4)
            Image(systemName: open ? "chevron.up" : "chevron.down")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(Quiet.faint)
        }
        .frame(minHeight: 24)
        .contentShape(Rectangle())
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(card.outcome ?? ""): \(card.tool), \(card.title)")
        .accessibilityHint(open ? "Folds the approval" : "Shows the call")
    }

    static func symbol(_ outcome: String?) -> String {
        switch outcome {
        case .some(let text) where text.hasPrefix("Allowed"): "checkmark.circle.fill"
        case "Denied": "xmark.circle.fill"
        default: "minus.circle"
        }
    }

    static func tone(_ outcome: String?) -> Color {
        switch outcome {
        case .some(let text) where text.hasPrefix("Allowed"): Quiet.live
        case "Denied": Quiet.alarm
        default: Quiet.muted
        }
    }

    private func toggle() {
        scroll?.holdPlace()
        withAnimation(.quietMotion) { opened.toggle() }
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

/// A chat card's button: the one that goes on filled with ink, which reads in light and dark whatever
/// the project's colour, the others outlined.
struct ChatButtonStyle: ButtonStyle {
    var primary = false
    /// As wide as its share of the row.
    var fills = true
    static let radius: CGFloat = 10
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let shape = RoundedRectangle(cornerRadius: Self.radius, style: .continuous)
        configuration.label
            .font(.subheadline.weight(.semibold))
            .lineLimit(1)
            .minimumScaleFactor(0.8)
            // Buttons side by side keep one size in large letters.
            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
            .foregroundStyle(primary ? Quiet.paper : configuration.role == .destructive ? Quiet.alarmInk : Quiet.ink)
            .padding(.horizontal, 14)
            .frame(maxWidth: fills ? .infinity : nil, minHeight: 44)
            .background(primary ? Quiet.ink : Quiet.paper, in: shape)
            .overlay(shape.strokeBorder(primary ? .clear : Quiet.rule2))
            .opacity(!enabled ? 0.45 : configuration.isPressed ? 0.7 : 1)
            .contentShape(shape)
    }
}

/// How a card that lost its buttons can still be answered, or why not.
struct ApprovalNote: View {
    let text: String

    var body: some View {
        Label {
            Text(text)
                .font(.footnote)
                .foregroundStyle(Quiet.ink2)
                .fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: "info.circle")
                .font(.footnote)
                .foregroundStyle(Quiet.muted)
        }
        .labelStyle(.titleAndIcon)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("answerable-note")
    }
}

/// A command, monospaced, folded to its first lines until opened.
struct ApprovalCode: View {
    let code: String
    let folded: String?
    @State private var open = false
    @Environment(\.chatScroll) private var scroll

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(open || folded == nil ? code : folded!)
                .font(.system(.footnote, design: .monospaced))
                .foregroundStyle(Quiet.ink)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("approval-code")
            if folded != nil {
                FoldToggle(open: open, lines: code.split(separator: "\n", omittingEmptySubsequences: false).count) {
                    scroll?.holdPlace()
                    withAnimation(.quietMotion) { open.toggle() }
                }
            }
        }
        .padding(10)
        .background(Quiet.codeGround, in: RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous).strokeBorder(Quiet.rule))
    }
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
                .background(line.sign == "+" ? Quiet.diffAdd : line.sign == "-" ? Quiet.diffRemove : .clear)
            }
            if lines.count > folded {
                FoldToggle(open: open, lines: lines.count) {
                    scroll?.holdPlace()
                    withAnimation(.quietMotion) { open.toggle() }
                }
                .padding(.horizontal, 10)
                .padding(.top, 6)
            }
        }
        .padding(.vertical, 8)
        .textSelection(.enabled)
        .background(Quiet.codeGround, in: RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: Quiet.Metrics.insetRadius, style: .continuous).strokeBorder(Quiet.rule))
        .accessibilityIdentifier("approval-diff")
    }
}

private struct FoldToggle: View {
    let open: Bool
    let lines: Int
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Label(open ? "Show less" : "Show all \(lines) lines", systemImage: open ? "chevron.up" : "chevron.down")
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
