use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use imp_config::{CheckSummary, ConfigCheck, Diagnostic, MaxCtlSettings, SystemConfig};
use imp_core::charset::Charset;
use imp_paths::private;
use tempfile::NamedTempFile;

pub(crate) struct Control {
    entry: PathBuf,
    files: BTreeMap<PathBuf, Vec<u8>>,
    pub(crate) database: Option<PathBuf>,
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
                let database = MaxCtlSettings::parse(&config).ok().and_then(|settings| {
                    imp_config::system_resolver(&config, Some(&settings))
                        .and_then(|paths| paths.resolve(&settings.v4.database_path))
                        .ok()
                });
                (
                    Some(Self {
                        entry: config.entry,
                        files,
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

    pub(crate) fn entry(&self) -> &Path {
        &self.entry
    }

    pub(crate) fn bytes(&self, path: &Path) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    /// Loads the configuration with staged replacements for some files.
    pub(crate) fn load_candidates(
        &self,
        staged: &BTreeMap<PathBuf, Vec<u8>>,
    ) -> std::result::Result<(SystemConfig, Vec<Diagnostic>), Diagnostic> {
        SystemConfig::load_with_reader(&self.entry, |file| {
            staged
                .get(file)
                .or_else(|| self.files.get(file))
                .cloned()
                .ok_or_else(conflict)
        })
    }

    pub(crate) fn check_candidates(&self, staged: &BTreeMap<PathBuf, Vec<u8>>) -> ConfigCheck {
        match self.load_candidates(staged) {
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
        let (config, diagnostics) = self.current(&BTreeMap::new())?;
        Ok(ConfigCheck::from_config(&config, diagnostics))
    }

    /// Reloads from disk, requiring every file to match what was opened or,
    /// for files in `published`, what this save already wrote.
    fn current(
        &self,
        published: &BTreeMap<&Path, &[u8]>,
    ) -> Result<(SystemConfig, Vec<Diagnostic>)> {
        SystemConfig::load_with_reader(&self.entry, |file| {
            let contents = fs::read(file)?;
            let expected = published
                .get(file)
                .copied()
                .or_else(|| self.files.get(file).map(Vec::as_slice));
            if expected != Some(contents.as_slice()) {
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

    /// Publishes every staged file under one lock, validating the complete
    /// staged configuration before each replacement. Stops at the first
    /// failure; files already published are reported in the error.
    pub(crate) fn save_files(
        &self,
        staged: &BTreeMap<PathBuf, Vec<u8>>,
    ) -> Result<Vec<(PathBuf, Published)>> {
        ensure!(
            !self.check_candidates(staged).has_errors(),
            "Configuration errors must be fixed before saving; see the configuration check"
        );
        let _lock = self.lock()?;
        let mut done = Vec::new();
        for (source, contents) in staged {
            let original = self
                .files
                .get(source)
                .context("not a loaded control file")?;
            let published: BTreeMap<&Path, &[u8]> = done
                .iter()
                .map(|(path, _): &(PathBuf, Published)| (path.as_path(), staged[path].as_slice()))
                .collect();
            let validate = || {
                self.current(&published)?;
                ensure!(
                    !self.check_candidates(staged).has_errors(),
                    "Configuration no longer passes validation; reopen the system"
                );
                Ok(())
            };
            let saved = save_existing(source, original, contents, validate).with_context(|| {
                if done.is_empty() {
                    String::from("Nothing was saved")
                } else {
                    format!(
                        "Already saved: {}",
                        done.iter()
                            .map(|(path, _)| display_name(path))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            })?;
            done.push((source.clone(), saved));
        }
        Ok(done)
    }
}

pub(crate) fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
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

/// Creates a file that did not exist, without replacing one that appeared.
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
            .context("Cannot create the file without replacing an existing one")?;
        Ok(())
    };
    let result = publish();
    if let Err(error) = fs::remove_dir(&directory) {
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
