/// The app's accent taken from the project or team on screen: a board colour
/// made to read on the app's pages, and what to draw on it, as the shared kit
/// tunes it (`crates/kit/src/colors.rs`).
public enum ContextAccent {
    /// Each theme's 12 accents, light then dark, read from the kit once.
    private static let table: [[TermColor]] = [false, true].map { dark in
        ProjectColor.all.map { TermColor(packed: contextAccentRgb(index: $0, dark: dark)) }
    }

    /// Board colour `index` as the accent in light or dark mode.
    public static func rgb(_ index: UInt32, dark: Bool) -> TermColor {
        table[dark ? 1 : 0][Int(index % 12)]
    }

    /// White or black, whichever reads better on `color`: the glyph on a
    /// filled accent button.
    public static func foreground(on color: TermColor) -> TermColor {
        TermColor(packed: accentForegroundRgb(rgb: color.packed))
    }
}
