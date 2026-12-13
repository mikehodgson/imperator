//! Terminal layer for Maximus v4.
//!
//! The crate turns high-level display operations into bytes for TTY, ANSI,
//! and AVATAR callers with 16, 256, or 24-bit colour, translates AVATAR
//! display files, detects terminal capabilities, decodes keyboard input,
//! and implements line input and the More pager. RIPscrip output is kept
//! out of the pager's counts, and optional extensions (fonts, titles,
//! hyperlinks, bracketed paste, ANSI music) are sent only when supported.

pub mod avatar;
pub mod caps;
pub mod colour;
pub mod encoder;
pub mod ext;
#[cfg(any(test, feature = "test-harness"))]
pub mod harness;
pub mod input;
pub mod line;
pub mod pager;
pub mod rip;

pub use caps::{Capabilities, ConnectInfo, Detection, ProbeOptions, ProbeReply, detect};
pub use colour::{Colour, ColourDepth, Rgb, Style};
pub use encoder::{
    Attribute, CursorDirection, OutputCharset, Terminal, TerminalEncoder, TerminalError, VideoMode,
};
pub use ext::{Extensions, strip_music};
pub use input::{DelKey, Key, KeyDecoder, KeyReader};
pub use line::{Echo, LineEditor, LineOptions, LineOutcome, read_line};
pub use pager::{Flow, MoreAnswer, PagedOutput, Pager, ScreenSettings};
pub use rip::{RipEvent, RipFilter, RipSegment};
