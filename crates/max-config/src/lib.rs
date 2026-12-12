//! Source-aware parsing and loading of Maximus control files.

mod lexer;
mod loader;

pub use lexer::{Diagnostic, Severity, SourceLocation, Token, lex};
pub use loader::{ConfigItem, Directive, Section, SectionKind, SystemConfig};
