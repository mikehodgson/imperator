//! Parse and check Maximus MEX source.

use std::{path::Path, sync::Arc};

#[allow(dead_code, reason = "the typed IR is consumed by the emitter in the next story")]
mod ir;
mod parser;
mod semantic;
mod source;
pub mod syntax;

pub use parser::parse;

/// Checks a parsed source unit without generating an image.
///
/// # Errors
///
/// Returns a located diagnostic for an invalid declaration or expression.
pub fn validate(unit: &syntax::Unit) -> Result<(), Diagnostic> {
    semantic::check(unit).map(|_| ())
}

/// One-based source location, including the actual file after includes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// Source file.
    pub path: Arc<Path>,
    /// Source line.
    pub line: u32,
    /// Byte column.
    pub column: u32,
}

/// A located compiler error.
#[derive(Debug, thiserror::Error)]
#[error("{}:{}:{}: {message}", span.path.display(), span.line, span.column)]
pub struct Diagnostic {
    /// Location of the error.
    pub span: Span,
    /// Reason compilation stopped.
    pub message: String,
}

impl Diagnostic {
    /// Constructs a diagnostic at the offending source location.
    pub fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }
}
