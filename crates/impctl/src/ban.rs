//! Offline editing for shared IP bans and connection limits.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use clap::{Subcommand, ValueEnum};
use imp_config::{ConfigItem, Directive, MaxCtlSettings, SectionKind, SystemConfig};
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
pub(crate) enum ScalarSetting {
    Rate,
    RateWindow,
    Attempts,
    Window,
    Duration,
}

impl ScalarSetting {
    const fn keyword(self) -> &'static str {
        match self {
            Self::Rate => "Rate",
            Self::RateWindow => "RateWindow",
            Self::Attempts => "Attempts",
            Self::Window => "Window",
            Self::Duration => "Duration",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum AddressList {
    Deny,
    Allow,
}

impl AddressList {
    const fn keyword(self) -> &'static str {
        match self {
            Self::Deny => "Deny",
            Self::Allow => "Allow",
        }
    }
}

pub(crate) fn run(system: &Path, command: Command) -> Result<()> {
    let (config, original_files) = load_configuration(system)?;
    let current_settings = MaxCtlSettings::parse(&config)
        .map_err(|error| anyhow::anyhow!("{}: {}", error.location, error.message))?;
    let staged = stage_command(command, &config, &original_files, &current_settings)?;
    let (candidate, _) = SystemConfig::load_with_reader(&config.entry, |file| {
        staged
            .get(file)
            .cloned()
            .or_else(|| original_files.get(file).cloned())
            .ok_or_else(|| std::io::Error::other("configuration file was not in the original load"))
    })
    .map_err(|error| anyhow::anyhow!("{}: {}", error.location, error.message))?;
    MaxCtlSettings::parse(&candidate)
        .map_err(|error| anyhow::anyhow!("{}: {}", error.location, error.message))?;
    publish(staged, &original_files)?;
    println!("Updated ban settings; restart impd to apply.");
    Ok(())
}

fn load_configuration(system: &Path) -> Result<(SystemConfig, BTreeMap<PathBuf, Vec<u8>>)> {
    let mut original_files: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();
    let (config, _) = SystemConfig::load_with_reader(system, |file| {
        if let Some(contents) = original_files.get(file) {
            return Ok(contents.clone());
        }
        let contents = fs::read(file)?;
        original_files.insert(file.to_owned(), contents.clone());
        Ok(contents)
    })
    .map_err(|error| anyhow::anyhow!("{}: {}", error.location, error.message))?;
    Ok((config, original_files))
}

fn stage_command(
    command: Command,
    config: &SystemConfig,
    original_files: &BTreeMap<PathBuf, Vec<u8>>,
    current_settings: &MaxCtlSettings,
) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut staged = BTreeMap::new();
    match command {
        Command::Set { setting, value } => {
            ensure_single_token(&value)?;
            let directive = format!("Ban {} {value}", setting.keyword());
            let target = directives(config)
                .into_iter()
                .rfind(|directive| is_ban(directive, setting.keyword()));
            if let Some(target) = target {
                stage_line(
                    &mut staged,
                    original_files,
                    &target.keyword.location.file,
                    target.keyword.location.line,
                    Some(directive.as_bytes()),
                )?;
            } else {
                stage_append(
                    &mut staged,
                    original_files,
                    &config.entry,
                    directive.as_bytes(),
                )?;
            }
        }
        Command::Add { list, address } => {
            ensure_single_token(&address)?;
            let current = match list {
                AddressList::Deny => &current_settings.v4.ban_deny,
                AddressList::Allow => &current_settings.v4.ban_allow,
            };
            ensure!(
                !current
                    .iter()
                    .any(|entry| entry.eq_ignore_ascii_case(&address)),
                "address is already present in the {} list",
                list.keyword()
            );
            let directive = format!("Ban {} {address}", list.keyword());
            stage_append(
                &mut staged,
                original_files,
                &config.entry,
                directive.as_bytes(),
            )?;
        }
        Command::Remove { list, address } => {
            ensure_single_token(&address)?;
            let mut found: Vec<_> = directives(config)
                .into_iter()
                .filter(|directive| {
                    is_ban(directive, list.keyword())
                        && directive
                            .arguments
                            .get(1)
                            .is_some_and(|value| value.text.eq_ignore_ascii_case(&address))
                })
                .collect();
            ensure!(
                !found.is_empty(),
                "address is not present in the {} list",
                list.keyword()
            );
            found.sort_by(|left, right| {
                left.keyword
                    .location
                    .file
                    .cmp(&right.keyword.location.file)
                    .then_with(|| right.keyword.location.line.cmp(&left.keyword.location.line))
            });
            found.dedup_by(|left, right| {
                left.keyword.location.file == right.keyword.location.file
                    && left.keyword.location.line == right.keyword.location.line
            });
            ensure!(
                found
                    .iter()
                    .all(|directive| directive.keyword.location.file
                        == found[0].keyword.location.file),
                "matching entries are in multiple control files; consolidate them before removing"
            );
            for directive in found {
                stage_line(
                    &mut staged,
                    original_files,
                    &directive.keyword.location.file,
                    directive.keyword.location.line,
                    None,
                )?;
            }
        }
    }
    Ok(staged)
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
            ConfigItem::Section(section) if section.kind == SectionKind::System => {
                section.directives.as_slice()
            }
            ConfigItem::Section(_) => &[],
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
    original_files: &BTreeMap<PathBuf, Vec<u8>>,
    file: &Path,
    line: usize,
    replacement: Option<&[u8]>,
) -> Result<()> {
    if !staged.contains_key(file) {
        staged.insert(
            file.to_owned(),
            original_files
                .get(file)
                .context("source file was not in the original load")?
                .clone(),
        );
    }
    let contents = staged.get_mut(file).context("file was not staged")?;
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
    original_files: &BTreeMap<PathBuf, Vec<u8>>,
    file: &Path,
    directive: &[u8],
) -> Result<()> {
    if !staged.contains_key(file) {
        staged.insert(
            file.to_owned(),
            original_files
                .get(file)
                .context("source file was not in the original load")?
                .clone(),
        );
    }
    let contents = staged.get_mut(file).context("file was not staged")?;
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

fn publish(
    staged: BTreeMap<PathBuf, Vec<u8>>,
    original_files: &BTreeMap<PathBuf, Vec<u8>>,
) -> Result<()> {
    ensure!(
        staged.len() <= 1,
        "one command cannot update multiple control files"
    );
    let mut replacements = Vec::new();
    for (path, updated) in staged {
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("cannot inspect {}", path.display()))?;
        ensure!(
            metadata.is_file(),
            "refusing to replace non-regular control file {}",
            path.display()
        );
        let original = original_files
            .get(&path)
            .context("source file was not in the original load")?
            .clone();
        let mut replacement = NamedTempFile::new_in(path.parent().context("missing parent")?)?;
        replacement.write_all(&updated)?;
        replacement
            .as_file()
            .set_permissions(metadata.permissions())?;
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
