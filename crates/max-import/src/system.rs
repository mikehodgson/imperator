//! The v3 system being imported: its control files, resolved paths, and area definitions.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use max_config::{
    AreaDefinitions, AreaEntry, FileArea, MaxCtlSettings, MessageArea, Severity, SystemConfig,
    SystemFile, SystemPath,
};
use max_paths::{PathError, PathRemap, SysPath};

use crate::report::{Report, Step};

/// A loaded v3 system. Nothing here writes to the v3 tree.
pub struct V3System {
    /// The canonical entry control file.
    pub entry: PathBuf,
    /// Typed `max.ctl` settings.
    pub settings: MaxCtlSettings,
    /// Message and file areas.
    pub areas: AreaDefinitions,
    resolver: SysPath,
}

impl V3System {
    /// Loads `path`, which is a system directory holding `max.ctl` or the entry file itself.
    /// Configuration warnings go to the report; errors stop the import.
    ///
    /// # Errors
    ///
    /// Returns an error when the control files cannot be read or contain errors.
    pub fn load(path: &Path, report: &mut Report) -> Result<Self> {
        let entry = if path.is_dir() {
            find_entry(path)?
        } else {
            path.to_path_buf()
        };
        let (config, diagnostics) = SystemConfig::load(&entry)
            .map_err(|d| anyhow::anyhow!("{}: {}", d.location, d.message))?;
        let areas = AreaDefinitions::parse(&config)
            .map_err(|d| anyhow::anyhow!("{}: {}", d.location, d.message))?;
        let settings = MaxCtlSettings::parse(&config)
            .map_err(|d| anyhow::anyhow!("{}: {}", d.location, d.message))?;
        let mut errors = Vec::new();
        for d in diagnostics
            .iter()
            .chain(&settings.diagnostics)
            .chain(&areas.diagnostics)
        {
            match d.severity {
                Severity::Error => errors.push(format!("{}: {}", d.location, d.message)),
                Severity::Warning => report.warn(Step::Config, d.location.to_string(), &d.message),
                Severity::Info => {}
            }
        }
        if !errors.is_empty() {
            bail!(
                "the v3 configuration has errors; fix them (see `maxctl config check`):\n  {}",
                errors.join("\n  ")
            );
        }
        let root = config
            .entry
            .parent()
            .context("the entry control file has no directory")?
            .to_path_buf();
        let resolver = resolver(&root, &settings)?;
        Ok(Self {
            entry: simplify(config.entry),
            settings,
            areas,
            resolver,
        })
    }

    /// Resolves a v3 path (relative to the system directory, or a remapped DOS path)
    /// case-insensitively. Existing absolute paths outside the system tree are allowed, since
    /// v3 areas often live on other drives.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid paths or DOS drives without a `Path Remap`.
    pub fn resolve(&self, v3_path: &str) -> Result<PathBuf, PathError> {
        self.resolve_inner(v3_path).map(simplify)
    }

    fn resolve_inner(&self, v3_path: &str) -> Result<PathBuf, PathError> {
        match self.resolver.resolve(v3_path) {
            Err(PathError::OutsideRoots(path)) => {
                let mut wider = self.resolver.clone();
                match existing_ancestor(&path) {
                    Some(ancestor) => {
                        wider.allow_root(ancestor)?;
                        wider.resolve(v3_path)
                    }
                    None => Ok(path),
                }
            }
            other => other,
        }
    }

    /// Resolves a `File` setting such as `File Password User` with an extension appended.
    pub fn system_file(&self, kind: SystemFile, extension: &str) -> Option<String> {
        self.settings
            .system
            .files
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, name)| format!("{name}{extension}"))
    }

    /// The default v4 database path from `max.ctl`, resolved within the system directory.
    ///
    /// # Errors
    ///
    /// Returns an error when the configured path cannot be resolved.
    pub fn default_database(&self) -> Result<PathBuf, PathError> {
        self.resolve(&self.settings.v4.database_path)
    }

    /// Every message area, divisions flattened, in control-file order.
    pub fn message_areas(&self) -> Vec<&MessageArea> {
        let mut out = Vec::new();
        flatten(&self.areas.message, &mut out);
        out
    }

    /// Every file area, divisions flattened, in control-file order.
    pub fn file_areas(&self) -> Vec<&FileArea> {
        let mut out = Vec::new();
        flatten(&self.areas.file, &mut out);
        out
    }

    /// The node (task) number from `max.ctl`.
    pub fn task(&self) -> u8 {
        self.settings.system.task
    }
}

fn find_entry(dir: &Path) -> Result<PathBuf> {
    let listing = fs::read_dir(dir).with_context(|| format!("cannot list {}", dir.display()))?;
    for item in listing.flatten() {
        if item
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case("max.ctl")
        {
            return Ok(item.path());
        }
    }
    bail!("{} has no max.ctl", dir.display())
}

/// Builds the resolver: the system root, `Path Remap` entries, and `Path System` mapped onto
/// the root when nothing else covers it (as `maxctl config check` does).
fn resolver(root: &Path, settings: &MaxCtlSettings) -> Result<SysPath> {
    let mut resolver = SysPath::new(root)?;
    for remap in &settings.v4.path_remaps {
        resolver.add_remap(remap.clone());
    }
    if let Some((_, system)) = settings
        .system
        .paths
        .iter()
        .rev()
        .find(|(kind, _)| *kind == SystemPath::System)
        && !system.is_empty()
        && resolver.resolve(system).is_err()
    {
        resolver.add_remap(PathRemap::new(system, root));
    }
    Ok(resolver)
}

/// Drops the `\\?\` prefix Windows canonicalisation adds to ordinary drive paths, so
/// reports show the paths sysops know. Other paths are returned unchanged.
pub(crate) fn simplify(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

fn existing_ancestor(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|p| p.is_dir())
}

fn flatten<'a, T>(entries: &'a [AreaEntry<T>], out: &mut Vec<&'a T>) {
    for entry in entries {
        match entry {
            AreaEntry::Area(area) => out.push(area),
            AreaEntry::Division(division) => flatten(&division.children, out),
        }
    }
}
