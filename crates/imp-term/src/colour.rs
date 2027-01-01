//! Extended colour model: classic 16 colours, the xterm 256-colour palette,
//! and 24-bit RGB, with deterministic nearest-colour downsampling.
//!
//! Classic colours use the DOS attribute order (0 black, 1 blue, 2 green,
//! 3 cyan, 4 red, 5 magenta, 6 brown, 7 light grey, 8–15 the bright
//! versions). Palette indexes 0–15 use the ANSI order of SGR 30–37 and
//! 90–97. Nearest-colour searches use squared Euclidean distance in RGB and
//! break ties towards the lowest index.

use crate::encoder::Attribute;

/// A 24-bit RGB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    /// Red component.
    pub r: u8,
    /// Green component.
    pub g: u8,
    /// Blue component.
    pub b: u8,
}

impl Rgb {
    /// Creates a colour from its components.
    #[must_use]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    fn distance(self, other: Self) -> u32 {
        let dr = u32::from(self.r.abs_diff(other.r));
        let dg = u32::from(self.g.abs_diff(other.g));
        let db = u32::from(self.b.abs_diff(other.b));
        dr * dr + dg * dg + db * db
    }
}

/// A foreground or background colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Colour {
    /// A classic colour in DOS attribute order (0–15).
    Classic(u8),
    /// An xterm 256-colour palette index.
    Indexed(u8),
    /// A 24-bit colour.
    Rgb(Rgb),
}

impl Colour {
    /// Returns the RGB value used for nearest-colour mapping.
    #[must_use]
    pub fn to_rgb(self) -> Rgb {
        match self {
            Self::Classic(index) => VGA_PALETTE[usize::from(index & 0x0f)],
            Self::Indexed(index) => xterm_rgb(index),
            Self::Rgb(rgb) => rgb,
        }
    }

    /// Maps the colour to the nearest classic colour (0–15, DOS order).
    #[must_use]
    pub fn to_classic(self) -> u8 {
        match self {
            Self::Classic(index) => index & 0x0f,
            Self::Indexed(index) if index < 16 => ANSI_TO_DOS[usize::from(index)],
            other => nearest(other.to_rgb(), &VGA_PALETTE),
        }
    }

    /// Maps the colour to the nearest of the eight dim classic colours
    /// (0–7). A bright classic colour drops its intensity bit, as on DOS.
    #[must_use]
    pub fn to_classic8(self) -> u8 {
        match self {
            Self::Classic(index) => index & 0x07,
            Self::Indexed(index) if index < 16 => ANSI_TO_DOS[usize::from(index)] & 0x07,
            other => nearest(other.to_rgb(), &VGA_PALETTE[..8]),
        }
    }

    /// Maps the colour to the nearest xterm palette index. RGB colours are
    /// matched against the colour cube and grey ramp (16–255) only, because
    /// terminals let users redefine indexes 0–15.
    #[must_use]
    pub fn to_indexed(self) -> u8 {
        match self {
            Self::Classic(index) => DOS_TO_ANSI[usize::from(index & 0x0f)],
            Self::Indexed(index) => index,
            Self::Rgb(rgb) => nearest_xterm(rgb),
        }
    }
}

/// The number of colours a session can display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ColourDepth {
    /// The 16 classic colours (eight backgrounds, or 16 with iCE colour).
    #[default]
    Classic16,
    /// The xterm 256-colour palette (`SGR 38;5` / `48;5`).
    Indexed256,
    /// 24-bit colour (`SGR 38;2` / `48;2`).
    TrueColor,
}

/// A complete display style: foreground, background, and blink.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Style {
    /// Foreground colour.
    pub foreground: Colour,
    /// Background colour.
    pub background: Colour,
    /// Blinking text. Terminals in iCE colour mode show a bright background
    /// instead.
    pub blink: bool,
}

/// AVATAR selector reserved for an Imperator style.
pub const STYLE_SELECTOR: u8 = 0x7e;
/// Size of the two printable colour operands following the style selector.
pub const STYLE_OPERANDS: usize = 14;

impl Style {
    /// Creates a non-blinking style.
    #[must_use]
    pub const fn new(foreground: Colour, background: Colour) -> Self {
        Self {
            foreground,
            background,
            blink: false,
        }
    }

    /// Parse the two operands of an author-facing `v4color` directive.
    pub fn parse_extended(foreground: &str, background: &str) -> Option<Self> {
        Some(Self::new(
            Self::parse_colour(foreground)?,
            Self::parse_colour(background)?,
        ))
    }

    /// Encode this style using the Imperator display and language token.
    pub fn extension_bytes(self) -> Vec<u8> {
        let part = |colour| match colour {
            Colour::Classic(index) => format!("c{:06x}", index & 15),
            Colour::Indexed(index) => format!("i{index:06x}"),
            Colour::Rgb(Rgb { r, g, b }) => format!("r{r:02x}{g:02x}{b:02x}"),
        };
        let mut bytes = vec![0x16, STYLE_SELECTOR];
        bytes.extend(part(self.foreground).bytes());
        bytes.extend(part(self.background).bytes());
        bytes
    }

    /// Decode the fixed-width colour operands of an Imperator style token.
    pub fn from_extension(bytes: &[u8; STYLE_OPERANDS]) -> Option<Self> {
        let parse = |bytes: &[u8]| {
            let (&kind, digits) = bytes.split_first()?;
            if !digits.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let value = u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()?;
            let [_, r, g, b] = value.to_be_bytes();
            match kind {
                b'c' if value <= 15 => Some(Colour::Classic(b)),
                b'i' if value <= 255 => Some(Colour::Indexed(b)),
                b'r' => Some(Colour::Rgb(Rgb::new(r, g, b))),
                _ => None,
            }
        };
        Some(Self::new(parse(&bytes[..7])?, parse(&bytes[7..])?))
    }

    fn parse_colour(value: &str) -> Option<Colour> {
        let (kind, digits) = value.split_once(':')?;
        if kind.eq_ignore_ascii_case("idx")
            && !digits.is_empty()
            && digits.bytes().all(|byte| byte.is_ascii_digit())
        {
            digits.parse().ok().map(Colour::Indexed)
        } else if kind.eq_ignore_ascii_case("rgb")
            && digits.len() == 6
            && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
            Some(Colour::Rgb(Rgb::new(r, g, b)))
        } else {
            None
        }
    }

    /// Reduces the style to a DOS attribute. With iCE colour, a bright
    /// background is carried in the blink bit and real blinking is dropped;
    /// otherwise the background is limited to the eight dim colours.
    #[must_use]
    pub fn to_attribute(self, ice: bool) -> Attribute {
        let foreground = self.foreground.to_classic();
        let (background, blink) = if ice {
            let background = self.background.to_classic();
            (background & 0x07, background >= 8)
        } else {
            (self.background.to_classic8(), self.blink)
        };
        let mut byte = foreground | (background << 4);
        if blink {
            byte |= 0x80;
        }
        Attribute::from_dos(byte)
    }
}

impl From<Attribute> for Style {
    fn from(attribute: Attribute) -> Self {
        let bright = if attribute.bright() { 8 } else { 0 };
        Self {
            foreground: Colour::Classic(attribute.foreground() | bright),
            background: Colour::Classic(attribute.background()),
            blink: attribute.blink(),
        }
    }
}

/// The standard VGA text-mode palette in DOS attribute order.
pub const VGA_PALETTE: [Rgb; 16] = [
    Rgb::new(0, 0, 0),
    Rgb::new(0, 0, 170),
    Rgb::new(0, 170, 0),
    Rgb::new(0, 170, 170),
    Rgb::new(170, 0, 0),
    Rgb::new(170, 0, 170),
    Rgb::new(170, 85, 0),
    Rgb::new(170, 170, 170),
    Rgb::new(85, 85, 85),
    Rgb::new(85, 85, 255),
    Rgb::new(85, 255, 85),
    Rgb::new(85, 255, 255),
    Rgb::new(255, 85, 85),
    Rgb::new(255, 85, 255),
    Rgb::new(255, 255, 85),
    Rgb::new(255, 255, 255),
];

/// Maps a DOS colour index to the matching ANSI palette index.
pub const DOS_TO_ANSI: [u8; 16] = [0, 4, 2, 6, 1, 5, 3, 7, 8, 12, 10, 14, 9, 13, 11, 15];

/// Maps an ANSI palette index (0–15) to the matching DOS colour index.
pub const ANSI_TO_DOS: [u8; 16] = [0, 4, 2, 6, 1, 5, 3, 7, 8, 12, 10, 14, 9, 13, 11, 15];

const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// Returns the RGB value of an xterm palette index. Indexes 0–15 use the
/// VGA colours, which is what BBS terminals such as SyncTERM display.
#[must_use]
pub fn xterm_rgb(index: u8) -> Rgb {
    match index {
        0..=15 => VGA_PALETTE[usize::from(ANSI_TO_DOS[usize::from(index)])],
        16..=231 => {
            let cube = index - 16;
            Rgb::new(
                CUBE_LEVELS[usize::from(cube / 36)],
                CUBE_LEVELS[usize::from(cube / 6 % 6)],
                CUBE_LEVELS[usize::from(cube % 6)],
            )
        }
        232..=255 => {
            let level = 8 + 10 * (index - 232);
            Rgb::new(level, level, level)
        }
    }
}

fn nearest(target: Rgb, palette: &[Rgb]) -> u8 {
    let mut best = 0;
    let mut best_distance = u32::MAX;
    for (index, colour) in (0u8..).zip(palette) {
        let distance = target.distance(*colour);
        if distance < best_distance {
            best = index;
            best_distance = distance;
        }
    }
    best
}

fn nearest_xterm(target: Rgb) -> u8 {
    let mut best = 16;
    let mut best_distance = u32::MAX;
    for index in 16..=255 {
        let distance = target.distance(xterm_rgb(index));
        if distance < best_distance {
            best = index;
            best_distance = distance;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xterm_palette_matches_reference_values() {
        assert_eq!(xterm_rgb(1), Rgb::new(170, 0, 0));
        assert_eq!(xterm_rgb(16), Rgb::new(0, 0, 0));
        assert_eq!(xterm_rgb(67), Rgb::new(95, 135, 175));
        assert_eq!(xterm_rgb(196), Rgb::new(255, 0, 0));
        assert_eq!(xterm_rgb(231), Rgb::new(255, 255, 255));
        assert_eq!(xterm_rgb(232), Rgb::new(8, 8, 8));
        assert_eq!(xterm_rgb(244), Rgb::new(128, 128, 128));
        assert_eq!(xterm_rgb(255), Rgb::new(238, 238, 238));
    }

    #[test]
    fn palette_colours_map_to_themselves() {
        for index in 16..=255 {
            assert_eq!(Colour::Rgb(xterm_rgb(index)).to_indexed(), index);
        }
        for index in 0..16 {
            assert_eq!(
                Colour::Rgb(VGA_PALETTE[usize::from(index)]).to_classic(),
                index
            );
            assert_eq!(Colour::Classic(index).to_classic(), index);
            let ansi = Colour::Classic(index).to_indexed();
            assert_eq!(Colour::Indexed(ansi).to_classic(), index);
        }
    }

    #[test]
    fn nearest_colour_reference_table() {
        let cases = [
            (Rgb::new(255, 0, 0), 196, 4, 4),
            (Rgb::new(250, 250, 250), 231, 15, 7),
            (Rgb::new(100, 100, 100), 241, 8, 7),
            (Rgb::new(130, 130, 130), 244, 7, 7),
            (Rgb::new(0, 0, 200), 20, 1, 1),
            (Rgb::new(255, 128, 0), 208, 6, 6),
            (Rgb::new(90, 140, 170), 67, 7, 7),
        ];
        for (rgb, indexed, classic, classic8) in cases {
            let colour = Colour::Rgb(rgb);
            assert_eq!(colour.to_indexed(), indexed, "{rgb:?} to 256");
            assert_eq!(colour.to_classic(), classic, "{rgb:?} to 16");
            assert_eq!(colour.to_classic8(), classic8, "{rgb:?} to 8");
        }
        assert_eq!(Colour::Indexed(196).to_classic(), 4);
        assert_eq!(Colour::Indexed(9).to_classic(), 12);
        assert_eq!(Colour::Classic(14).to_classic8(), 6);
    }

    #[test]
    fn ties_go_to_the_lowest_index() {
        // (0, 0, 85) is equally far from black (0) and blue (1).
        assert_eq!(Colour::Rgb(Rgb::new(0, 0, 85)).to_classic(), 0);
    }

    #[test]
    fn styles_reduce_to_dos_attributes() {
        let style = Style::new(Colour::Classic(14), Colour::Classic(9));
        assert_eq!(style.to_attribute(false).dos_byte(), 0x1e);
        assert_eq!(style.to_attribute(true).dos_byte(), 0x9e);
        let attribute = Attribute::from_dos(0xcf);
        assert_eq!(Style::from(attribute).to_attribute(false), attribute);
        let blinking = Style {
            blink: true,
            ..Style::new(Colour::Classic(15), Colour::Classic(4))
        };
        assert_eq!(blinking.to_attribute(true).dos_byte(), 0x4f);
    }
}
