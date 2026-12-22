#if canImport(SwiftUI) && canImport(UIKit)
import SwiftUI
import UIKit

// The Live Activity's colours and state icons: the web's tokens
// (`web/src/styles/tokens.css`) and its `StateGlyph`, drawn in SwiftUI. Colour
// means state or how full a plan is, never decoration.

/// A tone as a fill (`color`) and as words (`ink`), light and dark; the island is always dark.
public enum LiveTone {
    private static func fill(_ tone: String?) -> (UInt32, UInt32) {
        switch tone {
        case "ask": (0xd18a00, 0xf2b63c)
        case "alarm": (0xdc3f35, 0xff6a61)
        case "ok", "live": (0x16955c, 0x3ecf8e)
        case "limit": (0xcc5f12, 0xff9950)
        case "muted": (0x60676f, 0x8b919a)
        case "bar": (0x64778f, 0x8fa5c0)
        default: (0x2f74e6, 0x5b9eff)
        }
    }

    private static func words(_ tone: String?) -> (UInt32, UInt32) {
        switch tone {
        case "ask": (0x8f5e00, 0xf2b63c)
        case "alarm": (0xc13028, 0xff6a61)
        case "ok", "live": (0x0e7747, 0x3ecf8e)
        case "limit": (0xa94a08, 0xff9950)
        case "muted", "bar": fill(tone)
        default: (0x1f62d0, 0x5b9eff)
        }
    }

    private static func shown(_ pair: (UInt32, UInt32), island: Bool) -> Color {
        guard !island else { return Color(UIColor(rgb: pair.1)) }
        return Color(UIColor { UIColor(rgb: $0.userInterfaceStyle == .dark ? pair.1 : pair.0) })
    }

    public static func color(_ tone: String?, island: Bool = false) -> Color { shown(fill(tone), island: island) }
    public static func ink(_ tone: String?, island: Bool = false) -> Color { shown(words(tone), island: island) }
    /// A sign or words on a filled tone.
    static func on(island: Bool) -> Color { shown((0xffffff, 0x0b0c0e), island: island) }

    /// Words: full ink, and the grey of second lines.
    static func text(island: Bool) -> Color { island ? .white : .primary }
    static func faint(island: Bool) -> Color { text(island: island).opacity(0.68) }
    static func track(island: Bool) -> Color { text(island: island).opacity(island ? 0.22 : 0.16) }
}

extension UIColor {
    fileprivate convenience init(rgb: UInt32) {
        self.init(
            red: CGFloat((rgb >> 16) & 0xff) / 255, green: CGFloat((rgb >> 8) & 0xff) / 255,
            blue: CGFloat(rgb & 0xff) / 255, alpha: 1)
    }
}

extension LiveState {
    var tone: String {
        switch self {
        case .question: "ask"
        case .approval: "alarm"
        case .working: "live"
        case .limited: "limit"
        case .quiet: "muted"
        }
    }
}

/// A state: a filled disc with its sign (? asks, ! needs approval, a clock is
/// out of usage), a still three-quarter ring at work, an empty ring for nothing.
struct LiveStateIcon: View {
    let state: LiveState
    let size: CGFloat
    let island: Bool

    var body: some View {
        let tone = LiveTone.color(state.tone, island: island)
        let on = LiveTone.on(island: island)
        let unit = size / 16
        ZStack {
            switch state {
            case .working:
                Circle().inset(by: 1.4 * unit).stroke(tone.opacity(0.28), lineWidth: 2.4 * unit)
                Circle().inset(by: 1.4 * unit).trim(from: 0, to: 0.75)
                    .stroke(tone, style: StrokeStyle(lineWidth: 2.4 * unit, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            case .quiet:
                Circle().inset(by: 1.4 * unit).stroke(tone, lineWidth: 1.8 * unit)
            case .question, .approval, .limited:
                Circle().fill(tone)
                LiveSign(state: state).stroke(on, style: StrokeStyle(lineWidth: 1.7 * unit, lineCap: .round, lineJoin: .round))
                if state != .limited {
                    Circle().fill(on).frame(width: 2 * unit, height: 2 * unit).offset(y: 3.5 * unit)
                }
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// A sign's strokes on a 16-unit square, as the web's `StateGlyph` draws them.
private struct LiveSign: Shape {
    let state: LiveState

    func path(in rect: CGRect) -> Path {
        var path = Path()
        switch state {
        case .question:
            path.addArc(center: CGPoint(x: 8.05, y: 6.2), radius: 1.95, startAngle: .degrees(180), endAngle: .degrees(60), clockwise: false)
            path.addCurve(to: CGPoint(x: 8, y: 9.2), control1: CGPoint(x: 8.4, y: 8.25), control2: CGPoint(x: 8, y: 8.6))
        case .approval:
            path.move(to: CGPoint(x: 8, y: 4.2))
            path.addLine(to: CGPoint(x: 8, y: 8.6))
        case .limited:
            path.move(to: CGPoint(x: 8, y: 4.6))
            path.addLine(to: CGPoint(x: 8, y: 8))
            path.addLine(to: CGPoint(x: 10.2, y: 9.5))
        case .working, .quiet: break
        }
        return path.applying(CGAffineTransform(scaleX: rect.width / 16, y: rect.height / 16))
    }
}
#endif
