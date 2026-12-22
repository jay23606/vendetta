import SwiftUI
import VendettaKit

/// Its one view at its own width up to `width`, where it is cut.
struct AtMost: Layout {
    var width: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let view = subviews.first else { return .zero }
        let own = view.sizeThatFits(.unspecified)
        return own.width <= width ? own : view.sizeThatFits(ProposedViewSize(width: width, height: proposal.height))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }

    func explicitAlignment(of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGFloat? {
        subviews.first.map { bounds.minY + $0.dimensions(in: ProposedViewSize(bounds.size))[guide] }
    }
}

/// Where an agent runs and on what, in words: its harness's logo, its host, its sandbox behind a box,
/// its project and its branch. One line of text, so what comes last is cut first and the host stays.
struct PlaceLine: View {
    var parts: [PlacePart]
    /// The harness, its logo first; nil draws none.
    var provider: String? = nil
    /// The pieces to leave out, where a heading or another line already says them.
    var without: Set<PlacePart.Kind> = []
    var font: Font = Quiet.Fonts.meta
    var logo: CGFloat = 13

    var body: some View {
        let shown = parts.filter { !without.contains($0.kind) }
        HStack(spacing: 5) {
            if let provider, !provider.isEmpty { ProviderIcon(provider: provider, size: logo) }
            Self.text(shown)
                .font(font)
                .lineLimit(1)
                .truncationMode(.tail)
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("place-line")
    }

    /// "arch · ⬚ home · vendetta · fix-login"; a host or sandbox that is down in the alarm ink.
    static func text(_ parts: [PlacePart]) -> Text {
        var line = Text(verbatim: "")
        for (at, part) in parts.enumerated() {
            if at > 0 { line = line + Text(verbatim: " · ").foregroundStyle(Quiet.faint) }
            let ink = part.down ? Quiet.alarmInk : Quiet.ink2
            if part.kind == .sandbox { line = line + Text(Image(systemName: "shippingbox")).foregroundStyle(ink) + Text(verbatim: " ") }
            line = line + Text(verbatim: part.text).foregroundStyle(ink)
        }
        return line
    }
}
