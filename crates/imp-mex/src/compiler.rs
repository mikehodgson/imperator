//! Compile Maximus MEX source to the packed Maximus VM format.

use std::{path::Path, sync::Arc};

mod emit;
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

/// Memory requested by a generated image, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// String heap size.
    pub heap_size: u32,
    /// Call and evaluation stack size.
    pub stack_size: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            heap_size: 8192,
            stack_size: 2048,
        }
    }
}

/// Compiles a source file and its includes to a packed `.VM` image.
///
/// Relative includes are confined to `root`, the source tree selected by the
/// caller. Both the source and its includes use the legacy byte encoding.
///
/// # Errors
///
/// Returns a located diagnostic on I/O, syntax, type or image limit errors.
pub fn compile(source: &Path, root: &Path, options: Options) -> Result<Vec<u8>, Diagnostic> {
    let unit = parse(source, root)?;
    emit::generate(semantic::check(&unit)?, options)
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
