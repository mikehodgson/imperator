//! Source-aware parsing and loading of Maximus control files.

mod lexer;
mod loader;
mod maxctl;

pub use lexer::{Diagnostic, Severity, SourceLocation, Token, lex};
pub use loader::{ConfigItem, Directive, Section, SectionKind, SystemConfig};
pub use maxctl::{
    DisplayFileKeyword, LogMode, MatrixKeyword, MaxCtlSettings, NodelistVersion, ParsedSetting,
    SessionKeyword, SshGuest, SystemFile, SystemKeyword, SystemPath, SystemSettings, Transport,
    V4Settings,
};
