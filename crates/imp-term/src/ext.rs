//! Optional terminal extensions: font selection, the window title,
//! hyperlinks, bracketed paste, and ANSI music.
//!
//! [`Extensions`] is built from the detected [`Capabilities`] (or the
//! user's choices). Every method produces nothing, or plain text, unless
//! the terminal has reported support, so no extension bytes reach a
//! terminal that cannot handle them.

use std::borrow::Cow;

use crate::caps::Capabilities;

/// Terminates an ANSI music string.
const MUSIC_END: char = '\u{e}';

/// Longest ANSI music string recognised when removing music.
const MAX_MUSIC: usize = 1024;

/// The extensions a session may use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one switch per independent extension
pub struct Extensions {
    /// CTerm font selection (`CSI Ps1;Ps2 SP D`).
    pub font_selection: bool,
    /// The window title (OSC 2).
    pub window_title: bool,
    /// Hyperlinks (OSC 8).
    pub hyperlinks: bool,
    /// Bracketed paste mode (`CSI ?2004h`).
    pub bracketed_paste: bool,
    /// ANSI music.
    pub ansi_music: bool,
}

impl Extensions {
    /// The extensions the terminal reported support for.
    #[must_use]
    pub const fn from_capabilities(capabilities: &Capabilities) -> Self {
        Self {
            font_selection: capabilities.font_selection,
            window_title: capabilities.window_title,
            hyperlinks: capabilities.hyperlinks,
            bracketed_paste: capabilities.bracketed_paste,
            ansi_music: capabilities.ansi_music,
        }
    }

    /// Selects `font` for font slot `page` (0 is the main font).
    #[must_use]
    pub fn select_font(&self, page: u8, font: u8) -> Vec<u8> {
        if self.font_selection {
            format!("\x1b[{page};{font} D").into_bytes()
        } else {
            Vec::new()
        }
    }

    /// Sets the window title. Control characters are removed.
    #[must_use]
    pub fn set_title(&self, title: &str) -> Vec<u8> {
        if !self.window_title {
            return Vec::new();
        }
        let title: String = title.chars().filter(|c| !c.is_control()).collect();
        format!("\x1b]2;{title}\x07").into_bytes()
    }

    /// Text linked to `url`. Without hyperlink support, or for a URL that
    /// is not plain printable ASCII, only the text is returned.
    #[must_use]
    pub fn hyperlink<'a>(&self, url: &str, text: &'a str) -> Cow<'a, str> {
        let safe = !url.is_empty() && url.bytes().all(|b| b.is_ascii_graphic());
        if self.hyperlinks && safe {
            Cow::Owned(format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\"))
        } else {
            Cow::Borrowed(text)
        }
    }

    /// Turns bracketed paste on or off, so the editors can tell pasted
    /// text from typing (see [`Key::PasteStart`](crate::Key::PasteStart)).
    #[must_use]
    pub fn bracketed_paste(&self, enable: bool) -> Vec<u8> {
        match (self.bracketed_paste, enable) {
            (false, _) => Vec::new(),
            (true, true) => b"\x1b[?2004h".to_vec(),
            (true, false) => b"\x1b[?2004l".to_vec(),
        }
    }

    /// Display text with its ANSI music kept for a terminal that plays
    /// it, or removed otherwise.
    #[must_use]
    pub fn music<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.ansi_music {
            Cow::Borrowed(text)
        } else {
            strip_music(text)
        }
    }
}

/// Removes ANSI music (`ESC[M`, `ESC[N`, or `ESC[|`, up to and including
/// the 0x0E terminator). A sequence with no terminator on the same line
/// is left alone, so an ordinary `ESC[M` (delete line) is unaffected.
#[must_use]
pub fn strip_music(text: &str) -> Cow<'_, str> {
    let mut result = String::new();
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = text[search..].find("\x1b[") {
        let start = search + found;
        let body = start + 2;
        search = body;
        if !matches!(text.as_bytes().get(body), Some(b'M' | b'N' | b'|')) {
            continue;
        }
        let Some(length) = text[body..]
            .chars()
            .take(MAX_MUSIC)
            .take_while(|&c| c != '\x1b' && c != '\r' && c != '\n')
            .position(|c| c == MUSIC_END)
        else {
            continue;
        };
        // `length` counts characters; convert it to a byte offset.
        let end = text[body..]
            .char_indices()
            .nth(length)
            .map_or(text.len(), |(offset, _)| body + offset + 1);
        result.push_str(&text[copied..start]);
        copied = end;
        search = end;
    }
    if copied == 0 {
        Cow::Borrowed(text)
    } else {
        result.push_str(&text[copied..]);
        Cow::Owned(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capable() -> Extensions {
        Extensions {
            font_selection: true,
            window_title: true,
            hyperlinks: true,
            bracketed_paste: true,
            ansi_music: true,
        }
    }

    fn incapable() -> Extensions {
        Extensions::default()
    }

    #[test]
    fn font_selection() {
        assert_eq!(capable().select_font(0, 36), b"\x1b[0;36 D");
        assert_eq!(incapable().select_font(0, 36), Vec::<u8>::new());
    }

    #[test]
    fn window_title() {
        assert_eq!(capable().set_title("My\x07 BBS"), b"\x1b]2;My BBS\x07");
        assert_eq!(incapable().set_title("My BBS"), Vec::<u8>::new());
    }

    #[test]
    fn hyperlinks() {
        assert_eq!(
            capable().hyperlink("https://example.com/", "site"),
            "\x1b]8;;https://example.com/\x1b\\site\x1b]8;;\x1b\\"
        );
        assert_eq!(capable().hyperlink("bad\x1burl", "site"), "site");
        assert_eq!(
            incapable().hyperlink("https://example.com/", "site"),
            "site"
        );
    }

    #[test]
    fn bracketed_paste() {
        assert_eq!(capable().bracketed_paste(true), b"\x1b[?2004h");
        assert_eq!(capable().bracketed_paste(false), b"\x1b[?2004l");
        assert_eq!(incapable().bracketed_paste(true), Vec::<u8>::new());
    }

    #[test]
    fn ansi_music() {
        let text = "Hi\x1b[MFT120L4CDE\x0e there\x1b[|O3C\x0e!\x1b[NA\x0e";
        assert_eq!(capable().music(text), text);
        assert_eq!(incapable().music(text), "Hi there!");
        // Delete line, and an unterminated sequence, are not music.
        let plain = "a\x1b[Mb\r\nc\x1b[Nd\x1b[2J";
        assert_eq!(incapable().music(plain), plain);
        assert!(matches!(incapable().music("plain"), Cow::Borrowed(_)));
        assert_eq!(strip_music("é\x1b[|Cé\x0eé"), "éé");
    }

    #[test]
    fn built_from_capabilities() {
        let capabilities = Capabilities {
            hyperlinks: true,
            ..Capabilities::default()
        };
        let extensions = Extensions::from_capabilities(&capabilities);
        assert_eq!(
            extensions,
            Extensions {
                hyperlinks: true,
                ..Extensions::default()
            }
        );
    }
}
