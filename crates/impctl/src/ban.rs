//! Offline editing for shared IP bans and connection limits.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use clap::{Subcommand, ValueEnum};
use imp_config::{ConfigItem, Directive, MaxCtlSettings, SystemConfig};
use tempfile::NamedTempFile;

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Set a scalar ban or rate-limit value.
    Set {
        /// Setting to change.
        setting: ScalarSetting,
        /// A positive integer or duration such as 30s, 15m, or 1h.
        value: String,
    },
    /// Add an address or CIDR network to an access list.
    Add {
        /// The list to update.
        list: AddressList,
        /// IP address or CIDR network.
        address: String,
    },
    /// Remove an exact address or CIDR entry from an access list.
    Remove {
        /// The list to update.
        list: AddressList,
        /// IP address or CIDR network as written in max.ctl.
        address: String,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ScalarSetting {
    Rate,
    RateWindow,
    Attempts,
    Window,
    Duration,
}

impl ScalarSetting {
    const fn keyword(self) -> &'static str {
        match self {
            Self::Rate => "rate",
            Self::RateWindow => "ratewindow",
            Self::Attempts => "attempts",
            Self::Window => "window",
            Self::Duration => "duration",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum AddressList {
    Deny,
    Allow,
}

impl AddressList {
    const fn keyword(self) -> &'static str {
        match self {
            Self::Deny => "deny",
            Self::Allow => "allow",
        }
    }
}

pub(crate) fn run(system: &Path, command: Command) -> Result<()> {
    let (config, _) = SystemConfig::load(system)
        .map_err(|error| anyhow::anyhow!("{}: {}", error.location, error.message))?;
    MaxCtlSettings::parse(&config)
        .map_err(|error| anyhow::anyhow!("{}: {}", error.location, error.message))?;

    let mut staged = BTreeMap::new();
    match command {
        Command::Set { setting, value } => {
            ensure_single_token(&value)?;
            let directive = format!("Ban {} {value}", setting.keyword());
            let target = directives(&config)
                .into_iter()
                .filter(|directive| is_ban(directive, setting.keyword()))
                .last();
            if let Some(target) = target {
                stage_line(
                    &mut staged,
                    &target.keyword.location.file,
                    target.keyword.location.line,
                    Some(directive.as_bytes()),
                )?;
            } else {
                stage_append(&mut staged, &config.entry, directive.as_bytes())?;
            }
        }
        Command::Add { list, address } => {
            ensure_single_token(&address)?;
            let directive = format!("Ban {} {address}", list.keyword());
            stage_append(&mut staged, &config.entry, directive.as_bytes())?;
        }
        Command::Remove { list, address } => {
            ensure_single_token(&address)?;
            let found: Vec<_> = directives(&config)
                .into_iter()
                .filter(|directive| {
                    is_ban(directive, list.keyword())
                        && directive
                            .arguments
                            .get(1)
                            .is_some_and(|value| value.text.eq_ignore_ascii_case(&address))
                })
                .collect();
            ensure!(!found.is_empty(), "address is not present in the {} list", list.keyword());
            for directive in found {
                stage_line(
                    &mut staged,
                    &directive.keyword.location.file,
                    directive.keyword.location.line,
                    None,
                )?;
            }
        }
    }

    let (candidate, _) = SystemConfig::load_with_reader(&config.entry, |file| {
        staged
            .get(file)
            .cloned()
            .map(Ok)
            .unwrap_or_else(|| fs::read(file))
    })
    .map_err(|error| anyhow::anyhow!("{}: {}", error.location, error.message))?;
    MaxCtlSettings::parse(&candidate)
        .map_err(|error| anyhow::anyhow!("{}: {}", error.location, error.message))?;
    publish(staged)?;
    println!("Updated ban settings; restart impd to apply.");
    Ok(())
}

fn ensure_single_token(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && !value
                .bytes()
                .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control()),
        "value must be a single non-empty token"
    );
    Ok(())
}

fn directives(config: &SystemConfig) -> Vec<&Directive> {
    config
        .items
        .iter()
        .flat_map(|item| match item {
            ConfigItem::Directive(directive) => std::slice::from_ref(directive),
            ConfigItem::Section(section) => section.directives.as_slice(),
        })
        .collect()
}

fn is_ban(directive: &Directive, keyword: &str) -> bool {
    directive.keyword.is_keyword("ban")
        && directive
            .arguments
            .first()
            .is_some_and(|argument| argument.is_keyword(keyword))
}

fn stage_line(
    staged: &mut BTreeMap<PathBuf, Vec<u8>>,
    file: &Path,
    line: usize,
    replacement: Option<&[u8]>,
) -> Result<()> {
    let contents = staged
        .entry(file.to_owned())
        .or_insert_with(|| fs::read(file).expect("config loader already read this file"));
    let (start, end) = line_range(contents, line)
        .with_context(|| format!("invalid source location {}:{line}", file.display()))?;
    let original = &contents[start..end];
    let (body_end, newline) = if original.ends_with(b"\r\n") {
        (original.len() - 2, &original[original.len() - 2..])
    } else if original.ends_with(b"\n") {
        (original.len() - 1, &original[original.len() - 1..])
    } else {
        (original.len(), &original[original.len()..])
    };
    let body = &original[..body_end];
    let indentation = body
        .iter()
        .take_while(|byte| **byte == b' ' || **byte == b'\t')
        .count();
    let comment = inline_comment(body);
    let mut updated = Vec::new();
    if let Some(replacement) = replacement {
        updated.extend_from_slice(&body[..indentation]);
        updated.extend_from_slice(replacement);
        if let Some(comment) = comment {
            updated.extend_from_slice(b" ");
            updated.extend_from_slice(&body[comment..]);
        }
    } else if let Some(comment) = comment {
        updated.extend_from_slice(&body[..indentation]);
        updated.extend_from_slice(&body[comment..]);
    }
    updated.extend_from_slice(newline);
    contents.splice(start..end, updated);
    Ok(())
}

fn inline_comment(line: &[u8]) -> Option<usize> {
    let mut quoted = false;
    for (index, byte) in line.iter().copied().enumerate() {
        if byte == b'"' {
            quoted = !quoted;
        } else if !quoted
            && matches!(byte, b';' | b'%')
            && (index == 0 || line[index - 1].is_ascii_whitespace())
        {
            return Some(index);
        }
    }
    None
}

fn line_range(contents: &[u8], line: usize) -> Option<(usize, usize)> {
    let mut current = 1;
    let mut start = 0;
    for (index, byte) in contents.iter().enumerate() {
        if current == line && *byte == b'\n' {
            return Some((start, index + 1));
        }
        if *byte == b'\n' {
            current += 1;
            start = index + 1;
        }
    }
    (current == line && start < contents.len()).then_some((start, contents.len()))
}

fn stage_append(
    staged: &mut BTreeMap<PathBuf, Vec<u8>>,
    file: &Path,
    directive: &[u8],
) -> Result<()> {
    let contents = staged
        .entry(file.to_owned())
        .or_insert_with(|| fs::read(file).expect("config loader already read this file"));
    let newline: &[u8] = if contents.windows(2).any(|pair| pair == b"\r\n") {
        b"\r\n"
    } else {
        b"\n"
    };
    if !contents.is_empty() && !contents.ends_with(b"\n") {
        contents.extend_from_slice(newline);
    }
    contents.extend_from_slice(directive);
    contents.extend_from_slice(newline);
    Ok(())
}

fn publish(staged: BTreeMap<PathBuf, Vec<u8>>) -> Result<()> {
    let mut replacements = Vec::new();
    for (path, updated) in staged {
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("cannot inspect {}", path.display()))?;
        ensure!(
            metadata.is_file(),
            "refusing to replace non-regular control file {}",
            path.display()
        );
        let original = fs::read(&path)?;
        let mut replacement = NamedTempFile::new_in(path.parent().context("missing parent")?)?;
        replacement.write_all(&updated)?;
        replacement.as_file().set_permissions(metadata.permissions())?;
        replacement.as_file().sync_all()?;
        replacements.push((path, original, replacement));
    }
    for (path, original, _) in &replacements {
        ensure!(
            fs::read(path)? == *original,
            "{} changed while updating ban settings; refusing to overwrite it",
            path.display()
        );
    }
    for (path, _, replacement) in replacements {
        replacement
            .persist(&path)
            .with_context(|| format!("cannot update {}", path.display()))?;
    }
    Ok(())
}
