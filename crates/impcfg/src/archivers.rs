//! The offline reader's archiver definitions (`compress.cfg`), a line-based
//! sidecar edited alongside the control files.

use std::fs;
use std::ops::Range;
use std::path::PathBuf;

use anyhow::{Context as _, Result, bail, ensure};
use imp_config::{
    ArchiverDefinitions, MaxCtlSettings, ReaderSettings, SystemConfig, V3Platform, system_resolver,
};
use imp_core::charset::{Charset, ControlMode};
use imp_paths::PathError;

use crate::ctl;
use crate::source::newline;

/// The editable keywords of an archiver block, in display order.
pub(crate) const FIELDS: [(&str, &str, &str); 5] = [
    (
        "Extension",
        "Extension",
        "File extension of packets made with this archiver, such as zip",
    ),
    (
        "Ident",
        "Ident",
        "Signature that identifies an archive: offset,hex bytes (for example 0,504b0304)",
    ),
    (
        "Add",
        "Add command",
        "Command that adds files: %a is the archive, %f the file list",
    ),
    (
        "Extract",
        "Extract command",
        "Command that extracts files: %a is the archive, %f the files",
    ),
    (
        "View",
        "View command",
        "Command that lists an archive's contents: %a is the archive",
    ),
];

pub(crate) struct Archivers {
    pub(crate) file: PathBuf,
    original: Option<Vec<u8>>,
    bytes: Vec<u8>,
}

/// One significant line: its span (without the line ending), platform
/// prefix, keyword, and value.
struct Line {
    span: Range<usize>,
    number: usize,
    prefix: Option<String>,
    keyword: String,
    value: String,
}

fn platform(word: &str) -> bool {
    ["dos", "os2", "nt"]
        .iter()
        .any(|name| word.eq_ignore_ascii_case(name))
}

impl Archivers {
    pub(crate) fn open(config: &SystemConfig) -> Result<Self> {
        let settings = MaxCtlSettings::parse(config)
            .map_err(|error| anyhow::anyhow!("Check control settings at {}", error.location))?;
        let paths = system_resolver(config, Some(&settings))?;
        let name = ReaderSettings::parse(config)
            .map_err(|error| anyhow::anyhow!("Check Reader settings at {}", error.location))?
            .archivers
            .unwrap_or_else(|| "compress.cfg".into());
        let file = match paths.resolve_existing(&name) {
            Ok(path) | Err(PathError::NotFound(path)) => path,
            Err(error) => return Err(error.into()),
        };
        ensure!(
            !config.files.contains(&file),
            "The archiver file is a loaded control file"
        );
        let original = match fs::symlink_metadata(&file) {
            Ok(meta) => {
                ensure!(meta.is_file(), "The archiver file is not a regular file");
                Some(fs::read(&file).context("Cannot read the archiver file")?)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).context("Cannot inspect the archiver file"),
        };
        let bytes = original.clone().unwrap_or_default();
        Ok(Self {
            file,
            original,
            bytes,
        })
    }

    pub(crate) fn dirty(&self) -> bool {
        self.bytes != self.original.as_deref().unwrap_or_default()
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.parse().archivers.into_iter().map(|a| a.name).collect()
    }

    fn parse(&self) -> ArchiverDefinitions {
        ArchiverDefinitions::parse(&self.bytes, &self.file, V3Platform::Nt)
    }

    /// The significant lines that apply on Windows NT and later.
    fn lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        let mut start = 0;
        for (index, raw) in self
            .bytes
            .split_inclusive(|&byte| byte == b'\n')
            .enumerate()
        {
            let end = start + raw.len();
            let body = raw
                .strip_suffix(b"\n")
                .map_or(raw, |body| body.strip_suffix(b"\r").unwrap_or(body));
            let content = body.split(|&byte| byte == b';').next().unwrap_or_default();
            if let Ok(text) = Charset::Cp437.decode(content, ControlMode::Text) {
                let mut rest = text.trim();
                let mut prefix = None;
                let mut keyword = rest.split_whitespace().next().unwrap_or_default();
                if platform(keyword) {
                    prefix = Some(keyword.to_owned());
                    rest = rest[keyword.len()..].trim_start();
                    keyword = rest.split_whitespace().next().unwrap_or_default();
                }
                let applies = prefix
                    .as_deref()
                    .is_none_or(|p| p.eq_ignore_ascii_case("nt"));
                if !keyword.is_empty() && applies {
                    lines.push(Line {
                        span: start..start + body.len(),
                        number: index + 1,
                        prefix,
                        keyword: keyword.to_owned(),
                        value: rest[keyword.len()..].trim().to_owned(),
                    });
                }
            }
            start = end;
        }
        lines
    }

    /// The header and body lines of the n-th archiver.
    fn block(&self, index: usize) -> Result<(Vec<Line>, usize)> {
        let parsed = self.parse();
        let header = parsed
            .archivers
            .get(index)
            .context("That archiver no longer exists")?
            .location
            .line;
        let mut found = Vec::new();
        let mut end = None;
        for line in self
            .lines()
            .into_iter()
            .filter(|line| line.number >= header)
        {
            if line.number > header && line.keyword.eq_ignore_ascii_case("archiver") {
                break;
            }
            if line.keyword.eq_ignore_ascii_case("end") {
                end = Some(line.number);
                found.push(line);
                break;
            }
            found.push(line);
        }
        Ok((found, end.unwrap_or(usize::MAX)))
    }

    pub(crate) fn value(&self, index: usize, keyword: &str) -> Option<String> {
        let (lines, _) = self.block(index).ok()?;
        lines
            .into_iter()
            .skip(1)
            .rfind(|line| line.keyword.eq_ignore_ascii_case(keyword))
            .map(|line| line.value)
    }

    /// Sets a field, or with `None` removes it.
    pub(crate) fn set(&mut self, index: usize, keyword: &str, value: Option<&str>) -> Result<()> {
        let value = value.map(str::trim).filter(|value| !value.is_empty());
        if let Some(value) = value {
            ensure!(
                !value.contains(['\r', '\n', ';']),
                "Enter the value on one line without semicolons"
            );
        }
        let (lines, _) = self.block(index)?;
        let (header, body) = lines
            .split_first()
            .context("That archiver no longer exists")?;
        let matching: Vec<_> = body
            .iter()
            .filter(|line| line.keyword.eq_ignore_ascii_case(keyword))
            .collect();
        let mut bytes = self.bytes.clone();
        let mut edits: Vec<(Range<usize>, Vec<u8>)> = Vec::new();
        for line in &matching[..matching.len().saturating_sub(usize::from(value.is_some()))] {
            edits.push((self.whole(&line.span), Vec::new()));
        }
        if let Some(value) = value {
            if let Some(line) = matching.last() {
                let prefix = line.prefix.as_ref().map_or_default(|p| format!("{p} "));
                let mut encoded = indent(&self.bytes, line.span.start);
                encoded.extend(Charset::Cp437.encode(
                    &format!("{prefix}{} {value}", line.keyword),
                    ControlMode::Text,
                )?);
                edits.push((line.span.clone(), encoded));
            } else {
                let after = body
                    .iter()
                    .rfind(|line| !line.keyword.eq_ignore_ascii_case("end"))
                    .unwrap_or(header);
                let at = self.whole(&after.span).end;
                let mut encoded = if at > 0 && self.bytes[at - 1] != b'\n' {
                    newline(&self.bytes).to_vec()
                } else {
                    Vec::new()
                };
                encoded.extend_from_slice(b"    ");
                encoded.extend(
                    Charset::Cp437.encode(&format!("{keyword} {value}"), ControlMode::Text)?,
                );
                encoded.extend_from_slice(newline(&self.bytes));
                edits.push((at..at, encoded));
            }
        }
        edits.sort_by_key(|(span, _)| std::cmp::Reverse(span.start));
        for (span, text) in edits {
            bytes.splice(span, text);
        }
        self.stage(bytes)
    }

    /// Adds an archiver after `from` (or at the end), copying it if asked.
    pub(crate) fn add(&mut self, name: &str, from: Option<usize>, copy: bool) -> Result<usize> {
        let name = self.check_name(name, None)?;
        let count = self.parse().archivers.len();
        let (at, body) = match from {
            Some(index) => {
                let (lines, end) = self.block(index)?;
                let last = lines.last().context("That archiver no longer exists")?;
                let start = self.whole(&lines[0].span).end;
                let at = self.whole(&last.span).end;
                let body = if copy {
                    let stop = if end == usize::MAX {
                        at
                    } else {
                        self.whole(&last.span).start
                    };
                    self.bytes[start..stop].to_vec()
                } else {
                    Vec::new()
                };
                (at, body)
            }
            None => (self.bytes.len(), Vec::new()),
        };
        let nl = newline(&self.bytes);
        let mut text = if at > 0 && self.bytes[at - 1] != b'\n' {
            nl.to_vec()
        } else {
            Vec::new()
        };
        text.extend(Charset::Cp437.encode(&format!("Archiver {name}"), ControlMode::Text)?);
        text.extend_from_slice(nl);
        if body.is_empty() {
            text.extend(Charset::Cp437.encode("    Extension ", ControlMode::Text)?);
            text.extend(Charset::Cp437.encode(&name.to_ascii_lowercase(), ControlMode::Text)?);
            text.extend_from_slice(nl);
        } else {
            text.extend(body);
            if !text.ends_with(b"\n") {
                text.extend_from_slice(nl);
            }
        }
        text.extend_from_slice(b"End Archiver");
        text.extend_from_slice(nl);
        let mut bytes = self.bytes.clone();
        bytes.splice(at..at, text);
        self.stage(bytes)?;
        Ok(from.map_or(count, |index| index + 1))
    }

    pub(crate) fn delete(&mut self, index: usize) -> Result<()> {
        let (lines, _) = self.block(index)?;
        let (first, last) = (
            lines.first().context("That archiver no longer exists")?,
            lines.last().context("That archiver no longer exists")?,
        );
        let span = self.whole(&first.span).start..self.whole(&last.span).end;
        let mut bytes = self.bytes.clone();
        bytes.splice(span, []);
        self.stage(bytes)
    }

    pub(crate) fn rename(&mut self, index: usize, name: &str) -> Result<()> {
        let name = self.check_name(name, Some(index))?;
        let (lines, _) = self.block(index)?;
        let header = lines.first().context("That archiver no longer exists")?;
        let prefix = header.prefix.as_ref().map_or_default(|p| format!("{p} "));
        let mut text = indent(&self.bytes, header.span.start);
        text.extend(Charset::Cp437.encode(
            &format!("{prefix}{} {name}", header.keyword),
            ControlMode::Text,
        )?);
        let mut bytes = self.bytes.clone();
        bytes.splice(header.span.clone(), text);
        self.stage(bytes)
    }

    fn check_name(&self, name: &str, except: Option<usize>) -> Result<String> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && !name.contains(['\r', '\n', ';']),
            "Enter an archiver name without semicolons"
        );
        ensure!(
            !self
                .names()
                .iter()
                .enumerate()
                .any(|(index, other)| Some(index) != except && other.eq_ignore_ascii_case(name)),
            "{name} already exists"
        );
        Ok(name.to_owned())
    }

    /// Keeps an edit only if it adds no warnings.
    fn stage(&mut self, bytes: Vec<u8>) -> Result<()> {
        let before = self.parse().diagnostics;
        let after = ArchiverDefinitions::parse(&bytes, &self.file, V3Platform::Nt).diagnostics;
        if let Some(new) = after
            .iter()
            .find(|diagnostic| !before.iter().any(|old| old.message == diagnostic.message))
            .filter(|_| after.len() > before.len())
        {
            bail!("Not changed: {}", new.message);
        }
        self.bytes = bytes;
        Ok(())
    }

    /// The span of a line including its ending.
    fn whole(&self, span: &Range<usize>) -> Range<usize> {
        let end = self.bytes[span.end..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(self.bytes.len(), |at| span.end + at + 1);
        span.start..end
    }

    /// Publishes the edited file; returns a note to show when it succeeds.
    pub(crate) fn save(&mut self, lock: impl Fn() -> Result<()>) -> Result<()> {
        if !self.dirty() {
            return Ok(());
        }
        match &self.original {
            Some(original) => {
                ctl::save_existing(&self.file, original, &self.bytes, &lock)?;
            }
            None => {
                ctl::save_new(&self.file, &self.bytes, &lock)?;
            }
        }
        self.original = Some(self.bytes.clone());
        Ok(())
    }
}

fn indent(bytes: &[u8], start: usize) -> Vec<u8> {
    bytes[start..]
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .copied()
        .collect()
}
