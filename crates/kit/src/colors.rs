//! Colour that means something in the lists, the same on every device:
//! each project's colour, its name, the accent taken from it, and each
//! manager's own.

/// The 12 project colours' names, by index: hue `45 + 30 × color` degrees,
/// amber round to orange.
pub const PROJECT_COLOR_NAMES: [&str; 12] = [
    "Amber", "Lime", "Green", "Emerald", "Teal", "Sky", "Blue", "Indigo", "Violet", "Magenta",
    "Rose", "Orange",
];

/// A project colour's name; any index wraps round the 12.
pub fn project_color_name(color: u32) -> &'static str {
    PROJECT_COLOR_NAMES[color as usize % PROJECT_COLOR_NAMES.len()]
}

/// A colour as red, green, and blue bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const WHITE: Rgb = Rgb(255, 255, 255);
    pub const BLACK: Rgb = Rgb(0, 0, 0);

    /// `0xrrggbb`.
    pub fn packed(self) -> u32 {
        (u32::from(self.0) << 16) | (u32::from(self.1) << 8) | u32::from(self.2)
    }

    /// `#rrggbb`.
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }

    /// WCAG relative luminance.
    pub fn luminance(self) -> f64 {
        fn channel(c: u8) -> f64 {
            let v = f64::from(c) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }

    /// WCAG contrast ratio, 1 to 21.
    pub fn contrast(self, other: Rgb) -> f64 {
        let (x, y) = (self.luminance(), other.luminance());
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// This colour moved `t` of the way to `other`.
    pub fn mix(self, other: Rgb, t: f64) -> Rgb {
        let channel =
            |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
        Rgb(
            channel(self.0, other.0),
            channel(self.1, other.1),
            channel(self.2, other.2),
        )
    }

    /// HSL (hue in degrees, saturation and lightness 0 to 1) as RGB.
    pub fn hsl(hue: f64, saturation: f64, lightness: f64) -> Rgb {
        let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
        let h = hue.rem_euclid(360.0) / 60.0;
        let x = chroma * (1.0 - ((h % 2.0) - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (chroma, x, 0.0),
            1 => (x, chroma, 0.0),
            2 => (0.0, chroma, x),
            3 => (0.0, x, chroma),
            4 => (x, 0.0, chroma),
            _ => (chroma, 0.0, x),
        };
        let m = lightness - chroma / 2.0;
        let byte = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        Rgb(byte(r), byte(g), byte(b))
    }
}

/// How many colours a project can have.
pub const PROJECT_COLORS: u32 = 12;

/// A project colour's hue in degrees; any index wraps round the 12.
pub fn project_hue(color: u32) -> f64 {
    f64::from((45 + 30 * (color % PROJECT_COLORS)) % 360)
}

/// The grounds a project colour is drawn on: the board by day, a header at night.
pub const PROJECT_GROUNDS: [Rgb; 2] = [Rgb(0xf2, 0xf2, 0xf7), Rgb(0x1c, 0x1c, 0x1e)];
/// What a project colour needs to read on its ground.
pub const PROJECT_CONTRAST: f64 = 3.0;

/// A project's colour in the light or dark theme, for borders, headers, and
/// lines: HSL(h, 65%, 42%) by day and HSL(h, 70%, 62%) at night, darkened or
/// lightened in steps of 0.02 where a hue would not read on its ground.
pub fn project_rgb(color: u32, dark: bool) -> Rgb {
    let hue = project_hue(color);
    let saturation = if dark { 0.70 } else { 0.65 };
    let ground = PROJECT_GROUNDS[usize::from(dark)];
    let mut lightness = if dark { 0.62 } else { 0.42 };
    let mut shown = Rgb::hsl(hue, saturation, lightness);
    while shown.contrast(ground) < PROJECT_CONTRAST && lightness > 0.05 && lightness < 0.95 {
        lightness += if dark { 0.02 } else { -0.02 };
        shown = Rgb::hsl(hue, saturation, lightness);
    }
    shown
}

/// What tinted text and icons need against the page they sit on (WCAG non-text).
pub const ACCENT_CONTRAST: f64 = 3.0;

/// The grounds an accent sits on in each theme: the page and the inset
/// surface (composer, dock, cards).
pub const ACCENT_GROUNDS: [[Rgb; 2]; 2] = [
    [Rgb(0xfb, 0xfb, 0xfc), Rgb(0xf0, 0xf0, 0xf2)],
    [Rgb(0x17, 0x17, 0x19), Rgb(0x24, 0x24, 0x26)],
];

/// `color` darkened (light) or lightened (dark) in small steps until it
/// reads on every ground of that theme.
pub fn readable_accent(color: Rgb, dark: bool) -> Rgb {
    let grounds = ACCENT_GROUNDS[usize::from(dark)];
    let toward = if dark { Rgb::WHITE } else { Rgb::BLACK };
    let mut shown = color;
    let mut step = 0;
    while grounds.iter().any(|g| shown.contrast(*g) < ACCENT_CONTRAST) && step < 25 {
        step += 1;
        shown = color.mix(toward, f64::from(step) * 0.04);
    }
    shown
}

/// White or black, whichever reads better on `color`: the glyph on a filled
/// accent button.
pub fn accent_foreground(color: Rgb) -> Rgb {
    if color.contrast(Rgb::WHITE) >= color.contrast(Rgb::BLACK) {
        Rgb::WHITE
    } else {
        Rgb::BLACK
    }
}

/// Board colour `index` as the app's accent in the light or dark theme.
pub fn context_accent(index: u32, dark: bool) -> Rgb {
    readable_accent(project_rgb(index, dark), dark)
}

/// The board colours a manager may take: teal round to magenta. Amber, lime,
/// rose and orange would read as the states that need the owner, and green
/// and emerald as running, so managers never wear them.
pub const MANAGER_COLORS: [u32; 6] = [4, 5, 6, 7, 8, 9];

/// FNV-1a 32-bit of the text's UTF-8 bytes.
pub fn fnv1a32(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// The manager colour a hash picks, moved on to the next allowed one when it
/// is the project's own colour.
pub fn manager_index(hash: u32, project: Option<u32>) -> u32 {
    let slot = hash as usize % MANAGER_COLORS.len();
    let index = MANAGER_COLORS[slot];
    if project == Some(index) {
        MANAGER_COLORS[(slot + 1) % MANAGER_COLORS.len()]
    } else {
        index
    }
}

/// A manager's colour index, from its chat id (the server assigns it once,
/// every device gets the same, and a resume keeps it), apart from its
/// project's colour when that is known.
pub fn manager_color(chat: &str, project: Option<u32>) -> u32 {
    manager_index(fnv1a32(chat), project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn cases() -> Value {
        serde_json::from_str(include_str!("../../../fixtures/kit/colors.json")).unwrap()
    }

    #[test]
    fn project_colours_match_the_fixture_and_read_on_their_ground() {
        let cases = cases();
        for (dark, key) in [(false, "light"), (true, "dark")] {
            let want: Vec<&str> = cases["project"][key]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            for color in 0..PROJECT_COLORS {
                let shown = project_rgb(color, dark);
                assert_eq!(
                    shown.hex(),
                    want[color as usize],
                    "colour {color} dark {dark}"
                );
                assert!(shown.contrast(PROJECT_GROUNDS[usize::from(dark)]) >= PROJECT_CONTRAST);
                assert_eq!(project_rgb(color + PROJECT_COLORS, dark), shown);
            }
        }
    }

    #[test]
    fn accents_match_the_fixture_and_read_on_every_ground() {
        let cases = cases();
        for (dark, key) in [(false, "light"), (true, "dark")] {
            let want: Vec<&str> = cases["accent"][key]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            for index in 0..PROJECT_COLORS {
                let accent = context_accent(index, dark);
                assert_eq!(
                    accent.hex(),
                    want[index as usize],
                    "accent {index} dark {dark}"
                );
                for ground in ACCENT_GROUNDS[usize::from(dark)] {
                    assert!(accent.contrast(ground) >= ACCENT_CONTRAST);
                }
                assert!(accent.contrast(accent_foreground(accent)) >= 4.5);
            }
        }
    }

    #[test]
    fn readable_accent_moves_only_what_does_not_read() {
        let pale = Rgb(0xff, 0xee, 0x88);
        let light = readable_accent(pale, false);
        assert!(light.luminance() < pale.luminance());
        assert!(light.contrast(ACCENT_GROUNDS[0][1]) >= ACCENT_CONTRAST);
        let deep = Rgb(0x20, 0x10, 0x60);
        let dark = readable_accent(deep, true);
        assert!(dark.luminance() > deep.luminance());
        assert!(dark.contrast(ACCENT_GROUNDS[1][1]) >= ACCENT_CONTRAST);
        let blue = Rgb(0x1f, 0x5f, 0xbf);
        assert_eq!(readable_accent(blue, false), blue);
        assert_eq!(accent_foreground(Rgb(0x10, 0x30, 0x80)), Rgb::WHITE);
        assert_eq!(accent_foreground(Rgb(0xa0, 0xe0, 0x90)), Rgb::BLACK);
    }

    #[test]
    fn hsl_and_hues() {
        assert_eq!(Rgb::hsl(0.0, 1.0, 0.5).hex(), "#ff0000");
        assert_eq!(Rgb::hsl(120.0, 1.0, 0.5).hex(), "#00ff00");
        assert_eq!(Rgb::hsl(240.0, 1.0, 0.25).hex(), "#000080");
        assert_eq!(Rgb::hsl(405.0, 0.7, 0.62), Rgb::hsl(45.0, 0.7, 0.62));
        assert_eq!(Rgb::hsl(0.0, 0.0, 0.5).hex(), "#808080");
        let hues: Vec<f64> = (0..12).map(project_hue).collect();
        assert_eq!(
            hues,
            [
                45., 75., 105., 135., 165., 195., 225., 255., 285., 315., 345., 15.
            ]
        );
    }

    #[test]
    fn manager_colours_match_the_fixture() {
        for case in cases()["managers"].as_array().unwrap() {
            let key = case["key"].as_str().unwrap();
            let project = case["project"].as_u64().map(|p| p as u32);
            assert_eq!(
                u64::from(fnv1a32(key)),
                case["hash"].as_u64().unwrap(),
                "{key}"
            );
            assert_eq!(
                u64::from(manager_color(key, project)),
                case["index"].as_u64().unwrap(),
                "{key}"
            );
        }
        assert_eq!(manager_index(5, Some(9)), 4);
        for hash in 0..64 {
            for project in std::iter::once(None).chain((0..12).map(Some)) {
                let index = manager_index(hash, project);
                assert!(MANAGER_COLORS.contains(&index));
                assert_ne!(Some(index), project);
            }
        }
    }
}
