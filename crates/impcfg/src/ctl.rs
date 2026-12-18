use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use imp_config::{
    CheckSummary, ConfigCheck, ConfigItem, Diagnostic, Directive, MaxCtlSettings, SectionKind,
    SystemConfig,
};
use imp_core::charset::{Charset, ControlMode};
use imp_paths::private;
use tempfile::NamedTempFile;

pub(crate) struct Control {
    entry: PathBuf,
    files: BTreeMap<PathBuf, Vec<u8>>,
    name: Option<Name>,
    pub(crate) database: Option<PathBuf>,
}

struct Name {
    path: PathBuf,
    line: usize,
    bytes: Range<usize>,
    value: String,
}

pub(crate) struct Published {
    pub(crate) backup: PathBuf,
    pub(crate) sync_error: Option<io::Error>,
}

impl Control {
    pub(crate) fn open(path: &Path) -> (Option<Self>, ConfigCheck) {
        let mut files = BTreeMap::new();
        let loaded = SystemConfig::load_with_reader(path, |file| {
            if let Some(bytes) = files.get(file) {
                return Ok(Vec::clone(bytes));
            }
            let bytes = fs::read(file)?;
            files.insert(file.to_owned(), bytes.clone());
            Ok(bytes)
        });
        match loaded {
            Ok((config, diagnostics)) => {
                let check = ConfigCheck::from_config(&config, diagnostics);
                let name = find_name(&config, &files);
                let database = MaxCtlSettings::parse(&config).ok().and_then(|settings| {
                    imp_config::system_resolver(&config, Some(&settings))
                        .and_then(|paths| paths.resolve(&settings.v4.database_path))
                        .ok()
                });
                (
                    Some(Self {
                        entry: config.entry,
                        files,
                        name,
                        database,
                    }),
                    check,
                )
            }
            Err(error) => (
                None,
                ConfigCheck {
                    entry: path.to_owned(),
                    files: files.into_keys().collect(),
                    diagnostics: vec![error],
                    summary: CheckSummary::default(),
                },
            ),
        }
    }

    pub(crate) fn name(&self) -> Option<(&str, &Path, usize)> {
        let name = self.name.as_ref()?;
        Some((&name.value, &name.path, name.line))
    }

    pub(crate) fn entry(&self) -> &Path {
        &self.entry
    }

    pub(crate) fn bytes(&self, path: &Path) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    pub(crate) fn preview(&self, value: &str) -> Result<ConfigCheck> {
        let (source, bytes) = self.propose(value)?;
        Ok(self.check_candidate(source, &bytes))
    }

    fn propose(&self, value: &str) -> Result<(&Path, Vec<u8>)> {
        let name = self
            .name
            .as_ref()
            .context("no existing System Name to edit")?;
        ensure!(
            !value.trim().is_empty()
                && !value.contains('"')
                && !value.chars().any(char::is_control),
            "Board name requires nonblank text without quotes or control characters"
        );
        let original = &self.files[&name.path];
        let quoted = format!("\"{value}\"");
        let encoded = charset(original)
            .encode(&quoted, ControlMode::Text)
            .map_err(|_| anyhow::anyhow!("Board name cannot be encoded in this control file"))?;
        let mut contents = original.clone();
        contents.splice(name.bytes.clone(), encoded);
        Ok((&name.path, contents))
    }

    pub(crate) fn load_candidate(
        &self,
        source: &Path,
        bytes: &[u8],
    ) -> std::result::Result<(SystemConfig, Vec<Diagnostic>), Diagnostic> {
        SystemConfig::load_with_reader(&self.entry, |file| {
            if file == source {
                Ok(bytes.to_vec())
            } else {
                self.files.get(file).cloned().ok_or_else(conflict)
            }
        })
    }

    pub(crate) fn check_candidate(&self, source: &Path, bytes: &[u8]) -> ConfigCheck {
        match self.load_candidate(source, bytes) {
            Ok((config, diagnostics)) => ConfigCheck::from_config(&config, diagnostics),
            Err(error) => ConfigCheck {
                entry: self.entry.clone(),
                files: self.files.keys().cloned().collect(),
                diagnostics: vec![error],
                summary: CheckSummary::default(),
            },
        }
    }

    pub(crate) fn current_check(&self) -> Result<ConfigCheck> {
        let (config, diagnostics) = self.current()?;
        Ok(ConfigCheck::from_config(&config, diagnostics))
    }

    fn current(&self) -> Result<(SystemConfig, Vec<Diagnostic>)> {
        SystemConfig::load_with_reader(&self.entry, |file| {
            let contents = fs::read(file)?;
            if self.files.get(file) != Some(&contents) {
                return Err(conflict());
            }
            Ok(contents)
        })
        .map_err(|error| {
            anyhow::anyhow!(
                "Control file changed or became unreadable at {}:{}; reopen the system before saving",
                error.location.file.display(),
                error.location.line
            )
        })
    }

    pub(crate) fn lock(&self) -> Result<File> {
        let root = self.entry.parent().context("missing control root")?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".impcfg.lock"))
            .context("cannot open the impcfg save lock")?;
        file.try_lock()
            .context("cannot lock the system for an impcfg save")?;
        Ok(file)
    }

    pub(crate) fn save_name(&self, value: &str) -> Result<Published> {
        let (source, contents) = self.propose(value)?;
        self.save_file(source, &contents)
    }

    pub(crate) fn save_file(&self, source: &Path, contents: &[u8]) -> Result<Published> {
        let original = self
            .files
            .get(source)
            .context("not a loaded control file")?;
        ensure!(
            !self.check_candidate(source, contents).has_errors(),
            "Configuration errors must be fixed before saving; see Diagnostics"
        );
        let _lock = self.lock()?;
        let validate = || {
            self.current()?;
            ensure!(
                !self.check_candidate(source, contents).has_errors(),
                "Configuration no longer passes validation; reopen the system"
            );
            Ok(())
        };
        save_existing(source, original, contents, validate)
    }
}

pub(crate) fn save_existing(
    source: &Path,
    original: &[u8],
    contents: &[u8],
    validate: impl Fn() -> Result<()>,
) -> Result<Published> {
    let unchanged = || {
        validate()?;
        ensure!(
            fs::symlink_metadata(source)?.is_file() && fs::read(source)? == original,
            "Source file changed; reopen the system before saving"
        );
        Ok(())
    };
    unchanged()?;
    let parent = source.parent().context("missing source directory")?;
    let directory = parent.join(format!(".impcfg-backup-{:016x}", rand::random::<u64>()));
    private::create_dir(&directory).context("could not create a private backup directory")?;
    let publish = || -> Result<Published> {
        let filename = source.file_name().context("missing source filename")?;
        let mut backup = NamedTempFile::new_in(&directory)?;
        backup.write_all(original)?;
        backup.as_file().sync_all()?;
        let backup_path = directory.join(filename);
        backup.persist_noclobber(&backup_path)?;
        #[cfg(unix)]
        {
            sync_directory(&directory)?;
            sync_directory(parent)?;
        }

        let replacement = staged(&directory, contents)?.into_temp_path();
        unchanged()?;
        private::replace_file(source, &replacement)?;
        Ok(Published {
            backup: backup_path,
            sync_error: sync_parent(parent),
        })
    };
    publish().with_context(|| {
        format!(
            "Save did not complete; check the original and recovery directory {}",
            directory.display()
        )
    })
}

pub(crate) fn save_new(
    source: &Path,
    contents: &[u8],
    validate: impl Fn() -> Result<()>,
) -> Result<Option<io::Error>> {
    validate()?;
    let parent = source.parent().context("missing source directory")?;
    let directory = parent.join(format!(".impcfg-stage-{:016x}", rand::random::<u64>()));
    private::create_dir(&directory).context("could not create a private staging directory")?;
    let publish = || -> Result<()> {
        let replacement = staged(&directory, contents)?;
        validate()?;
        replacement
            .persist_noclobber(source)
            .context("Cannot create source without replacing an existing file")?;
        Ok(())
    };
    let result = publish();
    let cleanup = fs::remove_dir(&directory);
    if let Err(error) = cleanup {
        let context = format!(
            "Could not remove staging directory {}: {error}",
            directory.display()
        );
        return result
            .map(|()| Some(io::Error::other(context.clone())))
            .with_context(|| context);
    }
    result?;
    Ok(sync_parent(parent))
}

fn staged(directory: &Path, contents: &[u8]) -> io::Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(directory)?;
    file.write_all(contents)?;
    file.as_file().sync_all()?;
    Ok(file)
}

#[cfg(unix)]
fn sync_parent(parent: &Path) -> Option<io::Error> {
    sync_directory(parent).err()
}

#[cfg(windows)]
fn sync_parent(_: &Path) -> Option<io::Error> {
    None
}

fn conflict() -> io::Error {
    io::Error::other("control file changed since it was opened")
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

pub(crate) fn charset(bytes: &[u8]) -> Charset {
    if bytes.starts_with(b"\xef\xbb\xbf") {
        Charset::Utf8
    } else {
        Charset::Cp437
    }
}

fn find_name(config: &SystemConfig, files: &BTreeMap<PathBuf, Vec<u8>>) -> Option<Name> {
    let directive = config
        .items
        .iter()
        .filter_map(|item| match item {
            ConfigItem::Section(section) if section.kind == SectionKind::System => Some(section),
            _ => None,
        })
        .flat_map(|section| &section.directives)
        .rfind(|directive| directive.keyword.text.eq_ignore_ascii_case("name"))?;
    let location = &directive.keyword.location;
    let bytes = files.get(&location.file)?;
    Some(Name {
        path: location.file.clone(),
        line: location.line,
        bytes: value_range(bytes, directive)?,
        value: directive
            .arguments
            .iter()
            .map(|token| token.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    })
}

fn value_range(bytes: &[u8], directive: &Directive) -> Option<Range<usize>> {
    let bom = if charset(bytes) == Charset::Utf8 {
        3
    } else {
        0
    };
    let mut lines = bytes[bom..].split(|&byte| byte == b'\n');
    let start = bom
        + lines
            .by_ref()
            .take(directive.keyword.location.line - 1)
            .map(|line| line.len() + 1)
            .sum::<usize>();
    let raw = lines.next()?;
    let first = directive.arguments.first()?;
    let last = directive.arguments.last()?;
    let lo = first.location.column - 1;
    let hi = last.location.column - 1 + last.text.chars().count() + 2 * usize::from(last.quoted);
    if bom == 0 {
        return (hi <= raw.len()).then_some(start + lo..start + hi);
    }
    let line = std::str::from_utf8(raw).ok()?;
    let at = |column| {
        line.char_indices()
            .map(|(index, _)| index)
            .chain([line.len()])
            .nth(column)
    };
    Some(start + at(lo)?..start + at(hi)?)
}
