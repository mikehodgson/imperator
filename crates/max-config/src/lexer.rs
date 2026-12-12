use std::fmt;
use std::path::{Path, PathBuf};

use max_core::charset::{Charset, ControlMode};

/// Physical position in a control file. Line and character column are one-based.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    /// File containing the token or diagnostic.
    pub file: PathBuf,
    /// Physical line number.
    pub line: usize,
    /// Character column (a tab counts as one character).
    pub column: usize,
}

impl fmt::Display for SourceLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file.display(), self.line, self.column)
    }
}

/// Diagnostic severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// An obsolete setting has been ignored.
    Info,
    /// An unknown setting has been retained but is not interpreted.
    Warning,
    /// The control file cannot be loaded.
    Error,
}

/// A source-located config message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{location}: {message}")]
pub struct Diagnostic {
    /// Where the problem was found.
    pub location: SourceLocation,
    /// How the loader treats the problem.
    pub severity: Severity,
    /// Human-readable explanation.
    pub message: String,
}

impl Diagnostic {
    pub(crate) fn error(location: SourceLocation, message: impl Into<String>) -> Self {
        Self {
            location,
            severity: Severity::Error,
            message: message.into(),
        }
    }
}

/// An unquoted word or the contents of a quoted value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// Original value, without surrounding quotes.
    pub text: String,
    /// Whether the value was quoted.
    pub quoted: bool,
    /// Position of the first character (the opening quote if quoted).
    pub location: SourceLocation,
}

impl Token {
    /// Compares an unquoted token to a keyword, ignoring ASCII case.
    pub fn is_keyword(&self, keyword: &str) -> bool {
        !self.quoted && self.text.eq_ignore_ascii_case(keyword)
    }
}

/// Lexes CP437 control-file bytes (or BOM-marked UTF-8) into nonempty lines of tokens.
///
/// # Errors
///
/// Returns a located error for invalid marked UTF-8, NUL, or an unterminated quote.
pub fn lex(file: &Path, bytes: &[u8]) -> Result<Vec<Vec<Token>>, Diagnostic> {
    let text = if let Some(utf8) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        std::str::from_utf8(utf8)
            .map(str::to_owned)
            .map_err(|error| {
                let prefix = &utf8[..error.valid_up_to()];
                let valid = String::from_utf8_lossy(prefix);
                Diagnostic::error(
                    SourceLocation {
                        file: file.to_owned(),
                        line: valid.bytes().filter(|&byte| byte == b'\n').count() + 1,
                        column: valid
                            .rsplit('\n')
                            .next()
                            .map_or(1, |s| s.chars().count() + 1),
                    },
                    "invalid UTF-8",
                )
            })?
    } else {
        Charset::Cp437
            .decode(bytes, ControlMode::Text)
            .map_err(|error| {
                Diagnostic::error(
                    SourceLocation {
                        file: file.to_owned(),
                        line: 1,
                        column: 1,
                    },
                    error.to_string(),
                )
            })?
    };
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let tokens = lex_line(file, index + 1, line)?;
        if !tokens.is_empty() {
            lines.push(tokens);
        }
    }
    Ok(lines)
}

fn lex_line(file: &Path, line: usize, text: &str) -> Result<Vec<Token>, Diagnostic> {
    let location = |column| SourceLocation {
        file: file.to_owned(),
        line,
        column,
    };
    if let Some(index) = text.chars().position(|ch| ch == '\0') {
        return Err(Diagnostic::error(location(index + 1), "unexpected NUL"));
    }
    if text.trim_start().starts_with(['%', ';', '*']) {
        return Ok(Vec::new());
    }
    let mut chars = text.chars().enumerate().peekable();
    let mut tokens = Vec::new();
    while let Some((index, ch)) = chars.next() {
        if ch.is_ascii_whitespace() {
            continue;
        }
        if ch == ';'
            || (ch == '%'
                && chars
                    .peek()
                    .is_none_or(|&(_, next)| next.is_ascii_whitespace()))
        {
            break;
        }
        let location = location(index + 1);
        let quoted = ch == '"';
        let mut value = String::new();
        if quoted {
            let mut closed = false;
            for (_, next) in chars.by_ref() {
                if next == '"' {
                    closed = true;
                    break;
                }
                value.push(next);
            }
            if !closed {
                return Err(Diagnostic::error(location, "unterminated quoted value"));
            }
        } else {
            value.push(ch);
            while let Some(&(_, next)) = chars.peek() {
                if next.is_ascii_whitespace() || next == '"' {
                    break;
                }
                chars.next();
                value.push(next);
            }
        }
        tokens.push(Token {
            text: value,
            quoted,
            location,
        });
    }
    Ok(tokens)
}
