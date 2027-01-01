//! The line-oriented Squish configuration edited through the Mail Networks menu.

use std::fs;
use std::ops::Range;
use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use imp_config::{MaxCtlSettings, SystemConfig, squish::SquishConfig, system_resolver};
use imp_paths::PathError;

use crate::{ctl, source::newline};

pub(crate) struct Squish {
    pub(crate) file: PathBuf,
    original: Option<Vec<u8>>,
    bytes: Vec<u8>,
}

impl Squish {
    pub(crate) fn open(config: &SystemConfig) -> Result<Self> {
        let settings = MaxCtlSettings::parse(config)
            .map_err(|error| anyhow::anyhow!("Check control settings at {}", error.location))?;
        let paths = system_resolver(config, Some(&settings))?;
        let path = settings
            .v4
            .binkp
            .squish
            .clone()
            .unwrap_or_else(|| "squish.cfg".into());
        let file = match paths.resolve(&path) {
            Ok(path) | Err(PathError::NotFound(path)) => path,
            Err(error) => return Err(error.into()),
        };
        ensure!(
            !config.files.contains(&file),
            "Squish configuration cannot also be a loaded control file"
        );
        let original = match fs::symlink_metadata(&file) {
            Ok(meta) => {
                ensure!(meta.is_file(), "Squish configuration is not a regular file");
                Some(fs::read(&file).context("Cannot read Squish configuration")?)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error).context("Cannot inspect Squish configuration"),
        };
        let bytes = original.clone().unwrap_or_default();
        if original.is_some() {
            SquishConfig::load(&paths, &path)
                .map_err(|_| anyhow::anyhow!("Cannot parse Squish configuration or sidecars"))?;
        }
        Ok(Self {
            file,
            original,
            bytes,
        })
    }

    pub(crate) fn dirty(&self) -> bool {
        self.bytes != self.original.as_deref().unwrap_or_default()
    }

    pub(crate) fn exists(&self) -> bool {
        self.original.is_some() || self.dirty()
    }

    fn entries(&self) -> Vec<(Range<usize>, String)> {
        let mut entries = Vec::new();
        let mut start = 0;
        for raw in self.bytes.split_inclusive(|&byte| byte == b'\n') {
            let body = raw
                .strip_suffix(b"\n")
                .map_or(raw, |body| body.strip_suffix(b"\r").unwrap_or(body));
            let line = String::from_utf8_lossy(body);
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with(';') {
                entries.push((start..start + body.len(), line.into_owned()));
            }
            start += raw.len();
        }
        entries
    }

    pub(crate) fn list(&self) -> Vec<String> {
        self.entries().into_iter().map(|(_, line)| line).collect()
    }

    pub(crate) fn preview(&self) -> Vec<String> {
        self.list()
            .into_iter()
            .map(|line| {
                if password_line(&line) {
                    "Password [hidden]".to_owned()
                } else {
                    line
                }
            })
            .collect()
    }

    pub(crate) fn parsed(&self, paths: &imp_paths::SysPath) -> Result<SquishConfig> {
        SquishConfig::load_bytes(paths, &self.file, &self.bytes)
            .map_err(|_| anyhow::anyhow!("Cannot parse Squish configuration or sidecars"))
    }

    pub(crate) fn set(&mut self, index: Option<usize>, value: Option<&str>) -> Result<()> {
        let mut bytes = self.bytes.clone();
        match (index, value) {
            (Some(index), Some(value)) => {
                let entries = self.entries();
                let (span, _) = entries
                    .get(index)
                    .context("That Squish setting no longer exists")?;
                let line = validate(value)?;
                bytes.splice(span.clone(), line);
            }
            (Some(index), None) => {
                let entries = self.entries();
                let (span, _) = entries
                    .get(index)
                    .context("That Squish setting no longer exists")?;
                let end = bytes[span.end..]
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .map_or(bytes.len(), |at| span.end + at + 1);
                bytes.splice(span.start..end, []);
            }
            (None, Some(value)) => {
                let line = validate(value)?;
                let nl = newline(&bytes);
                if !bytes.is_empty() && !bytes.ends_with(b"\n") {
                    bytes.extend_from_slice(nl);
                }
                bytes.extend(line);
                bytes.extend_from_slice(nl);
            }
            (None, None) => return Ok(()),
        }
        validate_bytes(&self.file, &bytes)?;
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

pub(crate) fn password_line(line: &str) -> bool {
    line.split_whitespace()
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("password"))
}

fn validate(line: &str) -> Result<Vec<u8>> {
    ensure!(
        !line.trim().is_empty() && !line.contains(['\r', '\n']),
        "Enter one Squish setting per line"
    );
    Ok(line.as_bytes().to_vec())
}

fn validate_bytes(file: &std::path::Path, bytes: &[u8]) -> Result<()> {
    SquishConfig::parse(file, bytes).map_err(|_| anyhow::anyhow!("Invalid Squish setting"))?;
    Ok(())
}
