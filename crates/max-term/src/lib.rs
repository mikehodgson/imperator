//! Terminal layer for Maximus v4.
//!
//! The crate turns high-level display operations into bytes for TTY, ANSI,
//! and AVATAR callers, translates AVATAR display files, decodes keyboard
//! input, and implements line input and the More pager.

pub mod avatar;
pub mod encoder;

pub use encoder::{
    Attribute, CursorDirection, OutputCharset, Terminal, TerminalEncoder, TerminalError, VideoMode,
};
