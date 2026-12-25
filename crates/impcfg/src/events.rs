//! The scheduled events file (`eventsNN.bbs`), a line-based sidecar edited
//! alongside the control files. Each `Event` line is one entry; comments and
//! other lines are kept as they are.

use std::fs;
use std::ops::Range;
use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use imp_config::{EventFile, MAX_TUNE_NAME, MaxCtlSettings, SystemConfig, system_resolver};
use imp_paths::PathError;

use crate::ctl;
use crate::source::newline;

pub(crate) const HELP: &str = "One event per line: days, start time, optional end time, and \
flags. Days are sun to sat, all, wkday, or wkend, joined with |. Times are HH:MM; an end time \
may be 24:00. Flags: exit=N runs the Event Action with errorlevel N, bells=N and maxyell=N \
yell at callers, tune=name picks the yell tune. Example: wkday 02:00 03:00 exit=7";

pub(crate) struct Events {
    pub(crate) file: PathBuf,
    original: Option<Vec<u8>>,
    bytes: Vec<u8>,
}

impl Events {
    pub(crate) fn open(config: &SystemConfig) -> Result<Self> {
        let settings = MaxCtlSettings::parse(config)
            .map_err(|error| anyhow::anyhow!("Check control settings at {}", error.location))?;
        let paths = system_resolver(config, Some(&settings))?;
        let file = match paths.resolve_existing(&EventFile::file_name(settings.system.task)) {
            Ok(path) | Err(PathError::NotFound(path)) => path,
            Err(error) => return Err(error.into()),
        };
        ensure!(
            !config.files.contains(&file),
            "The events file is a loaded control file"
        );
        let original = match fs::symlink_metadata(&file) {
            Ok(meta) => {
                ensure!(meta.is_file(), "The events file is not a regular file");
                Some(fs::read(&file).context("Cannot read the events file")?)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).context("Cannot inspect the events file"),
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

    /// The `Event` lines: each line's span (without its ending) and the text
    /// after the keyword, comments included.
    fn entries(&self) -> Vec<(Range<usize>, String)> {
        let mut entries = Vec::new();
        let mut start = 0;
        for raw in self.bytes.split_inclusive(|&byte| byte == b'\n') {
            let body = raw
                .strip_suffix(b"\n")
                .map_or(raw, |body| body.strip_suffix(b"\r").unwrap_or(body));
            let text = String::from_utf8_lossy(body);
            let trimmed = text.trim_start();
            let keyword = trimmed.split_ascii_whitespace().next().unwrap_or_default();
            if keyword.eq_ignore_ascii_case("event") {
                let rest = trimmed[keyword.len()..].trim().to_owned();
                entries.push((start..start + body.len(), rest));
            }
            start += raw.len();
        }
        entries
    }

    pub(crate) fn list(&self) -> Vec<String> {
        self.entries().into_iter().map(|(_, text)| text).collect()
    }

    /// Exit levels used by events that no Event Action handles.
    pub(crate) fn unmapped(&self, settings: &MaxCtlSettings) -> Vec<(usize, u16)> {
        EventFile::parse(&self.bytes, &self.file)
            .events
            .iter()
            .filter_map(|event| {
                let level = event.exit_errorlevel.filter(|&level| level != 0)?;
                (!mapped(settings, level)).then_some((event.location.line, level))
            })
            .collect()
    }

    /// Adds (`index` is `None`), replaces, or with `None` removes an event.
    pub(crate) fn set(
        &mut self,
        index: Option<usize>,
        value: Option<&str>,
        settings: &MaxCtlSettings,
    ) -> Result<()> {
        let line = value
            .map(|value| validate(&self.file, value, settings))
            .transpose()?;
        let entries = self.entries();
        let mut bytes = self.bytes.clone();
        match (index, line) {
            (Some(index), line) => {
                let (span, _) = entries.get(index).context("That event no longer exists")?;
                if let Some(line) = line {
                    bytes.splice(span.clone(), line.into_bytes());
                } else {
                    let end = bytes[span.end..]
                        .iter()
                        .position(|&byte| byte == b'\n')
                        .map_or(bytes.len(), |at| span.end + at + 1);
                    bytes.splice(span.start..end, []);
                }
            }
            (None, Some(line)) => {
                let nl = newline(&self.bytes);
                if !bytes.is_empty() && !bytes.ends_with(b"\n") {
                    bytes.extend_from_slice(nl);
                }
                bytes.extend(line.into_bytes());
                bytes.extend_from_slice(nl);
            }
            (None, None) => return Ok(()),
        }
        self.bytes = bytes;
        Ok(())
    }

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

fn mapped(settings: &MaxCtlSettings, level: u16) -> bool {
    settings
        .v4
        .event_actions
        .iter()
        .any(|action| action.errorlevel == level)
}

/// Checks the text after `Event` and returns the whole line.
fn validate(path: &std::path::Path, text: &str, settings: &MaxCtlSettings) -> Result<String> {
    let text = text.trim();
    let parts: Vec<_> = text.split_ascii_whitespace().collect();
    ensure!(
        !text.contains(['\r', '\n', ';']) && parts.len() >= 2,
        "Enter days, a start time, and optional end time and flags"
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
        time(parts[1], false),
        "Start time must be between 00:00 and 23:59"
    );
    let mut flags = &parts[2..];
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
            .context("Event flags need a value, such as exit=7")?;
        ensure!(
            !value.is_empty() && !value.contains('='),
            "Event flags need one value"
        );
        if word == "tune" {
            ensure!(value.len() <= MAX_TUNE_NAME, "The tune name is too long");
        } else {
            let number = value
                .parse::<u16>()
                .ok()
                .with_context(|| format!("{word} needs a number from 0 to 65535"))?;
            if word.eq_ignore_ascii_case("exit") && number != 0 {
                ensure!(
                    mapped(settings, number),
                    "No Event Action handles errorlevel {number}; add one under Events first"
                );
            }
        }
    }
    let line = format!("Event {text}");
    let parsed = EventFile::parse(line.as_bytes(), path);
    ensure!(
        parsed.diagnostics.is_empty() && parsed.events.first().is_some_and(|event| event.days != 0),
        "Unknown event day or flag"
    );
    Ok(line)
}
