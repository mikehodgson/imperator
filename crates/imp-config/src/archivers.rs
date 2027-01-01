//! `compress.cfg` archiver definitions.
//!
//! The file is not a SILT control file: each line is `[platform] keyword value`, `;` starts a
//! comment, and blocks run from `Archiver <name>` to `End`.

use std::path::Path;

use imp_core::charset::{Charset, ControlMode};

use crate::{Diagnostic, Severity, SourceLocation, V3Platform};

/// The operation an archiver command performs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiverCommand {
    /// Add files to an archive (`Add`).
    Add,
    /// Extract files from an archive (`Extract`).
    Extract,
    /// List an archive's contents (`View`).
    View,
}

/// Bytes that identify an archive format at a fixed position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveSignature {
    /// Offset of the signature. Zero or positive counts from the start of the file. Negative
    /// values count from the end, where `-1` means the signature is the last bytes of the file.
    pub offset: i64,
    /// Signature bytes.
    pub bytes: Vec<u8>,
}

impl ArchiveSignature {
    /// Tests whether a complete file image carries this signature.
    pub fn matches(&self, data: &[u8]) -> bool {
        let Ok(length) = i64::try_from(self.bytes.len()) else {
            return false;
        };
        let Ok(data_length) = i64::try_from(data.len()) else {
            return false;
        };
        let start = if self.offset < 0 {
            data_length - length + self.offset + 1
        } else {
            self.offset
        };
        usize::try_from(start)
            .ok()
            .and_then(|start| data.get(start..start.checked_add(self.bytes.len())?))
            .is_some_and(|window| window == self.bytes)
    }
}

/// One `Archiver` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archiver {
    /// Archiver name, such as `ZIP`.
    pub name: String,
    /// Default file extension, without a dot.
    pub extension: Option<String>,
    /// Signature used to recognise the format.
    pub signature: Option<ArchiveSignature>,
    /// Command template for adding files.
    pub add: Option<String>,
    /// Command template for extracting files.
    pub extract: Option<String>,
    /// Command template for listing an archive.
    pub view: Option<String>,
    /// Location of the `Archiver` line.
    pub location: SourceLocation,
}

impl Archiver {
    /// Returns the raw command template for an operation.
    pub fn command(&self, command: ArchiverCommand) -> Option<&str> {
        match command {
            ArchiverCommand::Add => self.add.as_deref(),
            ArchiverCommand::Extract => self.extract.as_deref(),
            ArchiverCommand::View => self.view.as_deref(),
        }
    }

    /// Builds a command line. `%a` becomes the archive path, `%f` the file list, and `%%` a
    /// single `%`. Other `%` sequences are left unchanged.
    pub fn format_command(
        &self,
        command: ArchiverCommand,
        archive: &str,
        files: &str,
    ) -> Option<String> {
        let template = self.command(command)?;
        let mut output = String::with_capacity(template.len() + archive.len() + files.len());
        let mut characters = template.chars().peekable();
        while let Some(character) = characters.next() {
            if character != '%' {
                output.push(character);
                continue;
            }
            match characters.peek() {
                Some('a') => output.push_str(archive),
                Some('f') => output.push_str(files),
                Some('%') => output.push('%'),
                _ => {
                    output.push('%');
                    continue;
                }
            }
            characters.next();
        }
        Some(output)
    }
}

/// All archivers defined in `compress.cfg`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArchiverDefinitions {
    /// Archivers in file order.
    pub archivers: Vec<Archiver>,
    /// Warnings about malformed or unknown lines.
    pub diagnostics: Vec<Diagnostic>,
}

impl ArchiverDefinitions {
    /// Reads `compress.cfg` from a native path obtained through [`imp_paths::SysPath`].
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the file cannot be read.
    pub fn load(path: &Path, platform: V3Platform) -> Result<Self, Diagnostic> {
        let bytes = std::fs::read(path).map_err(|error| {
            Diagnostic::error(
                SourceLocation {
                    file: path.to_path_buf(),
                    line: 0,
                    column: 1,
                },
                format!("cannot read archiver definitions: {error}"),
            )
        })?;
        Ok(Self::parse(&bytes, path, platform))
    }

    /// Parses `compress.cfg` text. Lines for other platforms are skipped, as Maximus does.
    pub fn parse(bytes: &[u8], file: &Path, platform: V3Platform) -> Self {
        let text = Charset::Cp437
            .decode(bytes, ControlMode::Text)
            .unwrap_or_default();
        let mut definitions = Self::default();
        let mut open = false;
        for (index, line) in text.lines().enumerate() {
            let location = SourceLocation {
                file: file.to_path_buf(),
                line: index + 1,
                column: 1,
            };
            let content = line.split(';').next().unwrap_or_default();
            let Some((keyword, value)) = strip_platform(content, platform) else {
                continue;
            };
            definitions.apply(keyword, value, location, &mut open);
        }
        definitions
    }

    fn apply(&mut self, keyword: &str, value: &str, location: SourceLocation, open: &mut bool) {
        if value.is_empty() {
            self.warn(location, format!("`{keyword}` requires a value"));
            return;
        }
        if keyword.eq_ignore_ascii_case("archiver") {
            self.archivers.push(Archiver {
                name: value.to_owned(),
                extension: None,
                signature: None,
                add: None,
                extract: None,
                view: None,
                location,
            });
            *open = true;
            return;
        }
        if keyword.eq_ignore_ascii_case("end") {
            *open = false;
            return;
        }
        let Some(archiver) = self.archivers.last_mut().filter(|_| *open) else {
            self.warn(location, format!("`{keyword}` outside an Archiver block"));
            return;
        };
        let field = match keyword.to_ascii_lowercase().as_str() {
            "extension" => &mut archiver.extension,
            "add" => &mut archiver.add,
            "extract" => &mut archiver.extract,
            "view" => &mut archiver.view,
            "ident" => {
                match parse_signature(value) {
                    Some(signature) => archiver.signature = Some(signature),
                    None => self.warn(location, format!("invalid archiver Ident `{value}`")),
                }
                return;
            }
            _ => {
                self.warn(location, format!("unknown archiver keyword `{keyword}`"));
                return;
            }
        };
        *field = Some(value.to_owned());
    }

    fn warn(&mut self, location: SourceLocation, message: String) {
        self.diagnostics.push(Diagnostic {
            location,
            severity: Severity::Warning,
            message,
        });
    }

    /// Finds an archiver by name, ignoring ASCII case.
    pub fn find(&self, name: &str) -> Option<&Archiver> {
        self.archivers
            .iter()
            .find(|archiver| archiver.name.eq_ignore_ascii_case(name))
    }

    /// Identifies the archiver for a complete file image by signature.
    ///
    /// Like Maximus, later definitions are tried first, so when two archivers share a signature the
    /// one defined last wins.
    pub fn detect(&self, data: &[u8]) -> Option<&Archiver> {
        self.archivers.iter().rev().find(|archiver| {
            archiver
                .signature
                .as_ref()
                .is_some_and(|signature| signature.matches(data))
        })
    }
}

/// Removes platform prefixes, returning `None` for blank lines or lines for another platform.
fn strip_platform(line: &str, platform: V3Platform) -> Option<(&str, &str)> {
    let own = match platform {
        V3Platform::Dos => "dos",
        V3Platform::Os2 => "os2",
        V3Platform::Nt => "nt",
    };
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start();
        let end = trimmed
            .find(|character: char| character.is_ascii_whitespace())
            .unwrap_or(trimmed.len());
        let (keyword, value) = trimmed.split_at(end);
        if keyword.is_empty() {
            return None;
        }
        let value = value.trim();
        if ["dos", "os2", "nt"]
            .iter()
            .any(|prefix| keyword.eq_ignore_ascii_case(prefix))
        {
            if !keyword.eq_ignore_ascii_case(own) {
                return None;
            }
            rest = value;
            continue;
        }
        return Some((keyword, value));
    }
}

/// Parses `offset,hexbytes`.
fn parse_signature(value: &str) -> Option<ArchiveSignature> {
    let (offset, hex) = value.split_once(',')?;
    let offset = offset.trim().parse().ok()?;
    let hex = hex.split_ascii_whitespace().next()?;
    let bytes = hex
        .as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect::<Option<Vec<_>>>()?;
    (!bytes.is_empty()).then_some(ArchiveSignature { offset, bytes })
}

#[cfg(test)]
mod tests {
    use super::{ArchiveSignature, parse_signature};

    #[test]
    fn matches_signatures_from_either_end() {
        let zip = parse_signature("0,504b0304");
        assert_eq!(
            zip,
            Some(ArchiveSignature {
                offset: 0,
                bytes: b"PK\x03\x04".to_vec()
            })
        );
        let pak = parse_signature("-2,fe").unwrap_or(ArchiveSignature {
            offset: 0,
            bytes: Vec::new(),
        });
        assert!(pak.matches(b"data\xfe\x00"));
        assert!(!pak.matches(b"data\x00\xfe"));
        assert!(!pak.matches(b""));
        assert_eq!(parse_signature("0,zz"), None);
        assert_eq!(parse_signature("12"), None);
    }
}
