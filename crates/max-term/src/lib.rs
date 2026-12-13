//! Terminal layer for Maximus v4.
//!
//! The crate turns high-level display operations into bytes for TTY, ANSI,
//! and AVATAR callers, translates AVATAR display files, decodes keyboard
//! input, and implements line input and the More pager.

pub mod avatar;
pub mod colour;
pub mod encoder;
#[cfg(any(test, feature = "test-harness"))]
pub mod harness;
pub mod input;
pub mod line;
pub mod pager;

pub use colour::{Colour, ColourDepth, Rgb, Style};
pub use encoder::{
    Attribute, CursorDirection, OutputCharset, Terminal, TerminalEncoder, TerminalError, VideoMode,
};
pub use input::{DelKey, Key, KeyDecoder, KeyReader};
pub use line::{Echo, LineEditor, LineOptions, LineOutcome, read_line};
pub use pager::{Flow, MoreAnswer, PagedOutput, Pager, ScreenSettings};
