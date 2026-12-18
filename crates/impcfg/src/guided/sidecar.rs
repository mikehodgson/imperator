use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use imp_config::{
    ArchiverDefinitions, ConfigCheck, Diagnostic, EventFile, MAX_TUNE_NAME, MaxCtlSettings,
    ReaderSettings, Severity, SystemConfig, V3Platform, system_resolver,
};
use imp_core::charset::{Charset, ControlMode};
use imp_paths::PathError;

use super::catalog::{Row, Shape, Target, line};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Events,
    Archivers,
}

pub(super) struct Sidecar {
    pub(super) kind: Kind,
    pub(super) file: PathBuf,
    pub(super) original: Option<Vec<u8>>,
}

impl Sidecar {
    pub(super) fn path(config: &SystemConfig, kind: Kind) -> Result<PathBuf> {
        let settings = MaxCtlSettings::parse(config)
            .map_err(|error| anyhow::anyhow!("Check control settings at {}", error.location))?;
        let paths = system_resolver(config, Some(&settings))?;
        let name = match kind {
            Kind::Events => EventFile::file_name(settings.system.task),
            Kind::Archivers => ReaderSettings::parse(config)
                .map_err(|error| anyhow::anyhow!("Check Reader settings at {}", error.location))?
                .archivers
                .unwrap_or_else(|| "compress.cfg".into()),
        };
        match paths.resolve_existing(&name) {
            Ok(path) | Err(PathError::NotFound(path)) => Ok(path),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn open(config: &SystemConfig, kind: Kind) -> Result<Self> {
        let file = Self::path(config, kind)?;
        ensure!(
            !config.files.contains(&file),
            "Sidecar refers to a loaded control file"
        );
        let original = match fs::symlink_metadata(&file) {
            Ok(meta) => {
                ensure!(
                    meta.is_file(),
                    "Configuration sidecar is not a regular file"
                );
                Some(fs::read(&file).context("Cannot read configuration sidecar")?)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).context("Cannot inspect configuration sidecar"),
        };
        Ok(Self {
            kind,
            file,
            original,
        })
    }

    pub(super) fn bytes(&self) -> &[u8] {
        self.original.as_deref().unwrap_or_default()
    }

    pub(super) fn rows(&self, bytes: &[u8]) -> Vec<Row> {
        let archived = self.kind == Kind::Archivers;
        let (label, text) = if archived {
            (
                "Archiver",
                "Archiver NewArchive\n    Extension zip\nEnd Archiver",
            )
        } else {
            ("Scheduled event", "Event All 03:00")
        };
        let mut rows = vec![Row {
            label: format!("+ {label}"),
            edit: self.insertion(
                bytes.len(),
                bytes.split_inclusive(|&byte| byte == b'\n').count() + 1,
                text,
                archived,
            ),
            add: None,
            remove: None,
        }];
        let mut section: Option<usize> = None;
        let mut start = 0;
        for (index, raw) in bytes.split_inclusive(|&byte| byte == b'\n').enumerate() {
            let end = start + raw.len();
            let content = raw.split(|byte| *byte == b';').next().unwrap_or_default();
            let number = index + 1;
            let lo = content.iter().position(|byte| !byte.is_ascii_whitespace());
            let hi = content
                .iter()
                .rposition(|byte| !byte.is_ascii_whitespace())
                .map(|offset| offset + 1);
            if let (Some(lo), Some(hi)) = (lo, hi)
                && let Ok(text) = self.charset().decode(&content[lo..hi], ControlMode::Text)
            {
                let word = sidecar_keyword(&text);
                let is_header = archived && word.eq_ignore_ascii_case("archiver");
                if archived
                    && (is_header || word.eq_ignore_ascii_case("end"))
                    && let Some(row) = section.take()
                {
                    rows[row].add = Some(self.insertion(start, number, "Extension zip", false));
                }
                if (archived && (is_header || section.is_some()) && archive_keyword(word))
                    || (!archived && word.eq_ignore_ascii_case("event"))
                {
                    let masked = archive_command(word);
                    let label = if is_header {
                        text.clone()
                    } else if archived {
                        format!("Archiver / {word}")
                    } else {
                        format!("Event {}", rows.len())
                    };
                    if is_header {
                        section = Some(rows.len());
                    }
                    let keyword = word.to_owned();
                    rows.push(Row {
                        label,
                        edit: Target {
                            file: self.file.clone(),
                            line: number,
                            span: start + lo..start + hi,
                            text: if masked { word.into() } else { text },
                            shape: Shape::Sidecar(self.kind, false),
                            keyword: Some(keyword),
                            insertion: false,
                            masked,
                        },
                        add: None,
                        remove: (!is_header).then_some(start + lo..start + hi),
                    });
                }
            }
            start = end;
        }
        if let Some(row) = section {
            rows[row].add = Some(self.insertion(
                bytes.len(),
                bytes.split_inclusive(|&byte| byte == b'\n').count() + 1,
                "Extension zip",
                false,
            ));
        }
        rows
    }

    fn insertion(&self, offset: usize, line: usize, text: &str, block: bool) -> Target {
        Target {
            file: self.file.clone(),
            line,
            span: offset..offset,
            text: text.into(),
            shape: Shape::Sidecar(self.kind, block),
            keyword: None,
            insertion: true,
            masked: false,
        }
    }

    pub(super) fn charset(&self) -> Charset {
        match self.kind {
            Kind::Events => Charset::Utf8,
            Kind::Archivers => Charset::Cp437,
        }
    }

    pub(super) fn check(&self, bytes: &[u8], config: &SystemConfig, check: &mut ConfigCheck) {
        match self.kind {
            Kind::Events => {
                let parsed = EventFile::parse(bytes, &self.file);
                check.summary.events = parsed.events.len();
                check.diagnostics.retain(|d| {
                    d.location.file != self.file
                        && !(d.severity == Severity::Info
                            && d.message.starts_with("no event file "))
                });
                check.diagnostics.extend(parsed.diagnostics);
                event_links(config, config, self.bytes(), bytes, &self.file, check);
            }
            Kind::Archivers => {
                let parsed = ArchiverDefinitions::parse(bytes, &self.file, V3Platform::Nt);
                check.summary.archivers = parsed.archivers.len();
                check.diagnostics.retain(|d| d.location.file != self.file);
                check.diagnostics.extend(parsed.diagnostics);
            }
        }
    }
}

pub(super) const EVENT_LINK: &str = "Event exit level has no action mapping";

pub(super) fn event_links(
    config: &SystemConfig,
    baseline: &SystemConfig,
    before: &[u8],
    after: &[u8],
    path: &Path,
    check: &mut ConfigCheck,
) {
    let Ok(settings) = MaxCtlSettings::parse(config) else {
        return;
    };
    let baseline = MaxCtlSettings::parse(baseline).ok();
    let prior = EventFile::parse(before, path);
    for event in EventFile::parse(after, path).events {
        if let Some(level) = event.exit_errorlevel.filter(|&level| level != 0)
            && !settings
                .v4
                .event_actions
                .iter()
                .any(|action| action.errorlevel == level)
        {
            let existing = baseline.as_ref().is_some_and(|baseline| {
                !baseline
                    .v4
                    .event_actions
                    .iter()
                    .any(|action| action.errorlevel == level)
            }) && line(after, event.location.line).is_some_and(|(lo, hi)| {
                let content = &after[lo..hi];
                prior.events.iter().any(|prior| {
                    prior.exit_errorlevel == Some(level)
                        && line_bytes_match(content, prior.location.line, before)
                })
            });
            check.diagnostics.push(Diagnostic {
                location: event.location,
                severity: if existing {
                    Severity::Warning
                } else {
                    Severity::Error
                },
                message: EVENT_LINK.into(),
            });
        }
    }
}

fn line_bytes_match(content: &[u8], number: usize, bytes: &[u8]) -> bool {
    line(bytes, number).is_some_and(|(lo, hi)| content == &bytes[lo..hi])
}

pub(super) fn validate(kind: Kind, block: bool, target: &Target, text: &str) -> Result<()> {
    match kind {
        Kind::Events => validate_event(&target.file, text),
        Kind::Archivers => {
            let keyword = sidecar_keyword(text);
            ensure!(
                !text.contains(';'),
                "Comments are preserved outside the edited value"
            );
            ensure!(
                !text.is_empty()
                    && target
                        .keyword
                        .as_ref()
                        .is_none_or(|word| keyword.eq_ignore_ascii_case(word)),
                "Keep the original archiver keyword"
            );
            let lines = text.lines().collect::<Vec<_>>();
            if block {
                ensure!(
                    keyword.eq_ignore_ascii_case("archiver")
                        && lines.len() >= 2
                        && lines
                            .last()
                            .is_some_and(|line| line.trim().eq_ignore_ascii_case("End Archiver")),
                    "Use an Archiver block ending with End Archiver"
                );
                for line in &lines[1..lines.len() - 1] {
                    ensure!(
                        archive_field(sidecar_keyword(line)),
                        "Unknown archiver field"
                    );
                }
            } else {
                ensure!(
                    lines.len() == 1
                        && (archive_field(keyword)
                            || (target.keyword.is_some()
                                && keyword.eq_ignore_ascii_case("archiver"))),
                    "Enter one archiver field"
                );
            }
            let input = if block || keyword.eq_ignore_ascii_case("archiver") {
                text.to_owned()
            } else {
                format!("Archiver Validation\n{text}\nEnd Archiver")
            };
            let bytes = Charset::Cp437
                .encode(&input, ControlMode::Text)
                .map_err(|_| anyhow::anyhow!("Archiver settings must be encodable in CP437"))?;
            for platform in [V3Platform::Dos, V3Platform::Os2, V3Platform::Nt] {
                ensure!(
                    ArchiverDefinitions::parse(&bytes, &target.file, platform)
                        .diagnostics
                        .is_empty(),
                    "Invalid archiver definition: check the value and platform prefix"
                );
            }
            Ok(())
        }
    }
}

fn validate_event(path: &Path, text: &str) -> Result<()> {
    let parts: Vec<_> = text.split_ascii_whitespace().collect();
    ensure!(
        !text.contains(['\n', ';']) && parts.len() >= 3,
        "Use Event day start [end] [flags]"
    );
    let time = |value: &str, end: bool| {
        value
            .split_once(':')
            .filter(|(h, m)| {
                !h.is_empty()
                    && !m.is_empty()
                    && h.bytes().chain(m.bytes()).all(|byte| byte.is_ascii_digit())
            })
            .is_some_and(|(h, m)| {
                let pair = h.parse::<u8>().ok().zip(m.parse::<u8>().ok());
                pair.is_some_and(|(h, m)| (h < 24 && m < 60) || (end && h == 24 && m == 0))
            })
    };
    ensure!(
        time(parts[2], false),
        "Start time must be between 00:00 and 23:59"
    );
    let mut flags = &parts[3..];
    if let Some(end) = flags
        .first()
        .filter(|end| end.starts_with(|c: char| c.is_ascii_digit()))
    {
        ensure!(time(end, true), "End time must be between 00:00 and 24:00");
        flags = &flags[1..];
    }
    for flag in flags {
        let (word, value) = flag
            .split_once('=')
            .context("Event flags require a value")?;
        ensure!(
            !value.is_empty() && !value.contains('='),
            "Event flags require one value"
        );
        if word == "tune" {
            ensure!(value.len() <= MAX_TUNE_NAME, "Event tune name is too long");
        } else {
            ensure!(
                value.parse::<u16>().is_ok(),
                "Event flag requires an unsigned number"
            );
        }
    }
    let parsed = EventFile::parse(text.as_bytes(), path);
    ensure!(
        parsed.diagnostics.is_empty() && parsed.events.first().is_some_and(|event| event.days != 0),
        "Unknown event day or flag"
    );
    Ok(())
}

fn sidecar_keyword(text: &str) -> &str {
    text.split_ascii_whitespace()
        .find(|word| {
            !["dos", "os2", "nt"]
                .iter()
                .any(|prefix| word.eq_ignore_ascii_case(prefix))
        })
        .unwrap_or_default()
}

fn archive_keyword(word: &str) -> bool {
    word.eq_ignore_ascii_case("archiver") || archive_field(word)
}

fn archive_field(word: &str) -> bool {
    word.eq_ignore_ascii_case("extension")
        || word.eq_ignore_ascii_case("ident")
        || archive_command(word)
}

pub(super) fn archive_command(word: &str) -> bool {
    ["add", "extract", "view"]
        .iter()
        .any(|key| word.eq_ignore_ascii_case(key))
}
