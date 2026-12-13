//! Confined display lookup and rendering of non-MECCA formats.

use std::io::{self, Read as _};
use std::path::PathBuf;

use max_paths::{PathError, SysPath};
use max_term::VideoMode;
use max_term::avatar::{AvatarOp, AvatarTranslator};

pub(crate) const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
const EXTENSIONS: &[&str] = &[".rbs", ".rip", ".gbs", ".bbs", ".ans", ".avt", ".txt", ""];

/// Formats supported by the file display engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Compiled MECCA.
    Compiled,
    /// CP437 text without embedded commands.
    Plain,
    /// ANSI with CP437 text.
    Ansi,
    /// AVATAR display data.
    Avatar,
    /// RIPscrip transmitted verbatim.
    Rip,
}

/// A loaded display and its format.
#[derive(Debug)]
pub struct Document {
    /// Format selected by the resolver.
    pub format: Format,
    /// Original file bytes.
    pub bytes: Vec<u8>,
}

impl From<Vec<u8>> for Document {
    fn from(bytes: Vec<u8>) -> Self {
        Self {
            format: Format::Compiled,
            bytes,
        }
    }
}

/// A display path or an explicit MEX hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Name of a MEX script, not a local executable.
    Mex(String),
    /// Confined, existing display path and its format.
    File(PathBuf, Format),
}

/// Preferred variants for a caller. The language is a filename tag.
#[derive(Debug, Clone, Copy)]
pub struct Variant<'a> {
    /// Caller video mode.
    pub mode: VideoMode,
    /// Whether RIP is active.
    pub rip: bool,
    /// Optional ASCII language tag, e.g. `fr` or `pt-br`.
    pub language: Option<&'a str>,
}

/// Resolve a localized or mode-specific display within the configured roots.
///
/// # Errors
///
/// Returns a path error if the reference is invalid, escapes confinement,
/// cannot be resolved, or has no display usable by this client.
pub fn resolve(paths: &SysPath, name: &str, variant: Variant<'_>) -> Result<Source, PathError> {
    if let Some(script) = name.strip_prefix(':') {
        if script.trim().is_empty() || script.chars().any(char::is_control) {
            return Err(PathError::Invalid(name.to_owned()));
        }
        return Ok(Source::Mex(script.to_owned()));
    }
    if name.is_empty() || name.ends_with(['\\', '/']) {
        return Err(PathError::Invalid(name.to_owned()));
    }
    let language = match variant.language {
        Some(tag)
            if !tag.is_empty()
                && tag
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
        {
            Some(tag)
        }
        Some(tag) => return Err(PathError::Invalid(tag.to_owned())),
        None => None,
    };
    let leaf = name.rsplit(['\\', '/']).next().unwrap_or(name);
    let explicit = leaf
        .rsplit_once('.')
        .map(|(_, ext)| &name[name.len() - ext.len() - 1..]);
    let exact = [explicit.unwrap_or("")];
    let (base, extensions) = if let Some(ext) = explicit {
        (&name[..name.len() - ext.len()], exact.as_slice())
    } else {
        (name, EXTENSIONS)
    };
    for extension in extensions {
        let extension_key = extension.to_ascii_lowercase();
        if (matches!(extension_key.as_str(), ".rbs" | ".rip") && !variant.rip)
            || (explicit.is_none()
                && ((extension_key == ".gbs" || extension_key == ".ans")
                    && variant.mode != VideoMode::Ansi
                    || extension_key == ".avt" && variant.mode != VideoMode::Avatar))
        {
            continue;
        }
        let filenames = language
            .map(|language| format!("{base}.{language}{extension}"))
            .into_iter()
            .chain(std::iter::once(format!("{base}{extension}")));
        for candidate in filenames {
            match paths.resolve_existing(&candidate) {
                Ok(path) => return Ok(Source::File(path, format_for(&extension_key))),
                Err(PathError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Err(PathError::NotFound(PathBuf::from(name)))
}

fn format_for(extension: &str) -> Format {
    match extension {
        ".bbs" | ".gbs" | ".rbs" => Format::Compiled,
        ".ans" => Format::Ansi,
        ".avt" => Format::Avatar,
        ".rip" => Format::Rip,
        _ => Format::Plain,
    }
}

/// Read a resolved display without blocking the async runtime and reject
/// special files or displays over 2 MiB.
///
/// # Errors
///
/// Returns an error when the path cannot be opened, is not a regular file,
/// or the read or size check fails.
pub async fn read(path: PathBuf, format: Format) -> io::Result<Document> {
    tokio::task::spawn_blocking(move || read_bytes(&path).map(|bytes| Document { format, bytes }))
        .await?
}

pub(crate) fn read_bytes(path: &std::path::Path) -> io::Result<Vec<u8>> {
    if !path.metadata()?.is_file() {
        return Err(io::Error::other(format!(
            "not a display file: {}",
            path.display()
        )));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take((MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(io::Error::other(format!(
            "display exceeds 2 MiB: {}",
            path.display()
        )));
    }
    Ok(bytes)
}

pub(crate) fn render_raw(
    terminal: &mut AvatarTranslator,
    document: &Document,
    rip: bool,
) -> Vec<u8> {
    match document.format {
        Format::Rip if rip => document.bytes.clone(),
        Format::Rip => Vec::new(),
        Format::Avatar => terminal.translate(&document.bytes),
        Format::Plain | Format::Ansi => {
            let mut out = Vec::new();
            let mut remaining = document.bytes.as_slice();
            while let Some((&byte, rest)) = remaining.split_first() {
                if byte == 0x1a {
                    break;
                }
                if byte == 0x1b && document.format == Format::Ansi {
                    let len = escape_len(remaining);
                    if terminal.encoder().mode() == VideoMode::Ansi {
                        out.extend_from_slice(&remaining[..len]);
                    }
                    remaining = &remaining[len..];
                    continue;
                }
                if byte >= b' ' || matches!(byte, b'\r' | b'\n' | b'\t' | 7 | 8) {
                    terminal.translate_op(AvatarOp::Byte(byte), &mut out);
                }
                remaining = rest;
            }
            out
        }
        Format::Compiled => unreachable!("the interpreter handles compiled streams"),
    }
}

fn escape_len(bytes: &[u8]) -> usize {
    match bytes.get(1) {
        Some(b'[') => bytes[2..]
            .iter()
            .position(|byte| matches!(byte, 0x40..=0x7e))
            .map_or(bytes.len(), |index| index + 3),
        Some(b']' | b'P' | b'^' | b'_') => {
            for (index, &byte) in bytes.iter().enumerate().skip(2) {
                if byte == 7 {
                    return index + 1;
                }
                if byte == 0x1b && bytes.get(index + 1) == Some(&b'\\') {
                    return index + 2;
                }
            }
            bytes.len()
        }
        Some(_) => 2,
        None => 1,
    }
}
