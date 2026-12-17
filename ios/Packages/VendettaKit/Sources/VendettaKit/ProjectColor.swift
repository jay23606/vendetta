import Foundation

/// A color as red, green, and blue bytes.
public struct TermColor: Hashable, Sendable, CustomStringConvertible {
    public var r: UInt8
    public var g: UInt8
    public var b: UInt8

    public init(r: UInt8, g: UInt8, b: UInt8) {
        self.r = r
        self.g = g
        self.b = b
    }

    public var description: String { String(format: "#%02x%02x%02x", r, g, b) }

    /// `0xrrggbb` as a color.
    public init(packed: UInt32) {
        self.init(r: UInt8((packed >> 16) & 255), g: UInt8((packed >> 8) & 255), b: UInt8(packed & 255))
    }

    /// The color as `0xrrggbb`.
    public var packed: UInt32 { UInt32(r) << 16 | UInt32(g) << 8 | UInt32(b) }
}

/// A project's own color: hue `45 + 30 × color` degrees, at a lightness that
/// reads on each theme, as the shared kit tunes it (`crates/kit/src/colors.rs`).
public enum ProjectColor {
    /// The 12 colors a project can have.
    public static let all: [UInt32] = Array(0..<12)

    /// Each color's name, by its hue: 45° amber round to 15° orange.
    public static func name(_ color: UInt32) -> String {
        projectColorName(color: color)
    }

    /// Each theme's 12 colors, light then dark, read from the kit once.
    private static let table: [[TermColor]] = [false, true].map { dark in
        all.map { TermColor(packed: projectColorRgb(color: $0, dark: dark)) }
    }

    /// Reads the table from the kit ahead of the first draw.
    public static func warm() { _ = table }

    /// The color on the light or dark theme, for borders, headers, and lines.
    public static func rgb(_ color: UInt32, dark: Bool) -> TermColor {
        table[dark ? 1 : 0][Int(color % 12)]
    }
}
