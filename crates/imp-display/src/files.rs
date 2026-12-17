//! Confined display lookup and rendering of non-MECCA formats.

use std::collections::HashSet;
use std::io::{self, Read as _};
use std::path::PathBuf;

use imp_legacy::mecca::{Decoder, Token};
use imp_paths::{PathError, SysPath};
use imp_term::avatar::{AvatarOp, AvatarTranslator};
use imp_term::{Extensions, VideoMode};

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

/// Display-art capabilities negotiated with the current client.
#[derive(Debug, Clone, Copy, Default)]
pub struct ArtOptions {
    /// Whether the client supports toggling iCE colours.
    pub ice_colour: bool,
    /// Optional terminal extensions.
    pub extensions: Extensions,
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

/// Extracts icon and scene basenames referenced by RIP command lines.
#[must_use]
pub fn rip_asset_references(document: &Document) -> Vec<String> {
    let bytes = crate::sauce::split(&document.bytes).0;
    let mut filter = imp_term::rip::RipFilter::new();
    let mut segments = Vec::new();
    match document.format {
        Format::Rip => filter.feed(&String::from_utf8_lossy(bytes), &mut segments),
        Format::Compiled => {
            for item in Decoder::new(bytes) {
                match item.map(|item| item.token) {
                    Ok(Token::Text(text)) => {
                        filter.feed(&String::from_utf8_lossy(text), &mut segments);
                    }
                    Ok(Token::End) | Err(_) => break,
                    Ok(_) => {
                        // A RIP command cannot contain a MECCA operand.
                        filter.finish(&mut segments);
                        filter = imp_term::rip::RipFilter::new();
                    }
                }
            }
        }
        _ => return Vec::new(),
    }
    filter.finish(&mut segments);

    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for segment in segments {
        let imp_term::rip::RipSegment::Command(line) = segment else {
            continue;
        };
        extract_rip_assets(&line, &mut seen, &mut names);
    }
    names
}

fn extract_rip_assets(line: &str, seen: &mut HashSet<String>, names: &mut Vec<String>) {
    let bytes = line.as_bytes();
    let mut cursor = if matches!(bytes.get(..2), Some(b"!|" | b"\x01|" | b"\x02|")) {
        2
    } else {
        return;
    };
    while cursor < bytes.len() {
        let start = cursor;
        while cursor < bytes.len() {
            match bytes[cursor] {
                b'\\' => {
                    if bytes.get(cursor + 1) == Some(&b'\r')
                        && bytes.get(cursor + 2) == Some(&b'\n')
                    {
                        cursor += 3;
                    } else {
                        cursor = (cursor + 2).min(bytes.len());
                    }
                }
                b'|' | b'\r' | b'\n' => break,
                _ => cursor += 1,
            }
        }
        if let Some(name) = rip_asset_name(&bytes[start..cursor]) {
            let key = name.to_ascii_lowercase();
            if seen.insert(key) {
                names.push(name);
            }
        }
        if bytes.get(cursor) != Some(&b'|') {
            break;
        }
        cursor += 1;
    }
}

fn rip_asset_name(command: &[u8]) -> Option<String> {
    let [b'1', code, rest @ ..] = command else {
        return None;
    };
    let fixed = match code {
        b'I' => 9,
        b'R' => 8,
        _ => return None,
    };
    let name = std::str::from_utf8(rest.get(fixed..)?).ok()?;
    let name = unescape_rip_name(name.trim())?;
    if name.is_empty()
        || name.len() > 255
        || name.contains("..")
        || !name.bytes().all(|byte| {
            byte.is_ascii_graphic()
                && !matches!(
                    byte,
                    b'\\' | b'/' | b':' | b'*' | b'?' | b'|' | b'"' | b'<' | b'>'
                )
        })
    {
        return None;
    }
    Some(name)
}

fn unescape_rip_name(name: &str) -> Option<String> {
    let mut output = String::with_capacity(name.len());
    let mut characters = name.chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            match characters.next()? {
                '\r' => {
                    if characters.as_str().starts_with('\n') {
                        characters.next();
                    }
                }
                '\n' => {}
                '!' => output.push('!'),
                _ => return None,
            }
        } else {
            output.push(character);
        }
    }
    Some(output)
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
    columns: u16,
    options: ArtOptions,
) -> Vec<u8> {
    let (content, sauce) = crate::sauce::split(&document.bytes);
    match document.format {
        Format::Rip if rip => content.to_vec(),
        Format::Rip => Vec::new(),
        Format::Avatar => terminal.translate(content),
        Format::Plain | Format::Ansi => {
            let mut out = Vec::new();
            let ansi =
                terminal.encoder().mode() == VideoMode::Ansi && document.format == Format::Ansi;
            let original_ice = terminal.encoder().ice_colour();
            let art_ice = ansi && options.ice_colour && sauce.is_some_and(|record| record.ice);
            let width = sauce
                .and_then(|record| record.width)
                .filter(|&width| ansi && width < columns);
            let mut column = Some(0);
            let font = ansi
                && options.extensions.font_selection
                && sauce.is_some_and(|record| record.font.eq_ignore_ascii_case(b"IBM VGA"));
            if art_ice && !original_ice {
                out.extend_from_slice(b"\x1b[?33h");
                let depth = terminal.encoder().colour_depth();
                terminal.encoder_mut().set_colour(depth, true);
                terminal.encoder_mut().reset_attribute();
            }
            if font {
                out.extend(options.extensions.select_font(0, 0));
            }
            let filtered;
            let mut remaining = if rip {
                content
            } else {
                filtered = imp_term::rip::strip(content);
                &filtered
            };
            let mut sgr = crate::ansi::Sgr::default();
            while let Some((&byte, rest)) = remaining.split_first() {
                if byte == 0x1a {
                    break;
                }
                if byte == 0x1b && document.format == Format::Ansi {
                    let len = escape_len(remaining);
                    let sequence = &remaining[..len];
                    if let Some(params) = sequence
                        .strip_prefix(b"\x1b[")
                        .and_then(|body| body.strip_suffix(b"m"))
                    {
                        sgr.apply(params, terminal.encoder_mut(), &mut out);
                    } else if ansi {
                        if let Some(body) = sequence.strip_prefix(b"\x1b[") {
                            column = cursor_column(body, column);
                        }
                        if !sequence.starts_with(b"\x1b]") {
                            out.extend_from_slice(sequence);
                        }
                    }
                    remaining = &remaining[len..];
                    continue;
                }
                if byte >= b' ' || matches!(byte, b'\r' | b'\n' | b'\t' | 7 | 8) {
                    if let (Some(width), Some(current)) = (width, column) {
                        if byte >= b' ' && current >= width {
                            terminal.translate_op(AvatarOp::Byte(b'\r'), &mut out);
                            terminal.translate_op(AvatarOp::Byte(b'\n'), &mut out);
                            column = Some(1);
                        } else {
                            column = Some(match byte {
                                b'\r' | b'\n' => 0,
                                b'\t' => current.saturating_add(8 - current % 8),
                                8 => current.saturating_sub(1),
                                7 => current,
                                _ => current.saturating_add(1),
                            });
                        }
                    } else if byte == b'\r' {
                        column = Some(0);
                    }
                    terminal.translate_op(AvatarOp::Byte(byte), &mut out);
                }
                remaining = rest;
            }
            if art_ice && !original_ice {
                out.extend_from_slice(b"\x1b[25m\x1b[?33l");
                let depth = terminal.encoder().colour_depth();
                terminal.encoder_mut().set_colour(depth, false);
                terminal.encoder_mut().reset_attribute();
            }
            out
        }
        Format::Compiled => unreachable!("the interpreter handles compiled streams"),
    }
}

fn cursor_column(body: &[u8], column: Option<u16>) -> Option<u16> {
    let (&command, params) = body.split_last()?;
    let mut parameters = std::str::from_utf8(params).ok()?.split(';');
    let field = |parameter: Option<&str>| {
        parameter
            .and_then(|value| value.parse::<u16>().ok())
            .unwrap_or(1)
            .max(1)
    };
    let first = field(parameters.next());
    match command {
        b'H' | b'f' => Some(field(parameters.next()) - 1),
        b'G' | b'`' => Some(first - 1),
        b'C' => column.map(|value| value.saturating_add(first)),
        b'D' => column.map(|value| value.saturating_sub(first)),
        b'E' | b'F' => Some(0),
        b'u' => None,
        _ => column,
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

#[cfg(test)]
mod tests {
    use super::{Document, Format, rip_asset_references};

    #[test]
    fn rip_assets_extract_icons_and_scenes_once_and_ignore_other_commands() {
        let document = Document {
            format: Format::Rip,
            bytes: b"!|1I000000000ICON.ICO|1R00000000SCENE.RIP|1I000000000icon.ico\r\n\
                !|1I000000000DIR\\SECRET.ICO|1T00000000Text \\|1I000000000HIDDEN.ICO\r\n"
                .to_vec(),
        };
        assert_eq!(rip_asset_references(&document), ["ICON.ICO", "SCENE.RIP"]);
    }

    #[test]
    fn compiled_rip_assets_accept_control_leadins_and_continued_commands() {
        let document = Document {
            format: Format::Compiled,
            bytes: b"\x01|1R00000000SCENE\\\r\n.RIP\r\n\x1a!|1R00000000IGNORED.RIP\r\n".to_vec(),
        };
        assert_eq!(rip_asset_references(&document), ["SCENE.RIP"]);
    }
}
