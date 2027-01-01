//! The Maximus to Imperator importer: reads a Maximus system read-only and converts users, message areas,
//! file areas, and statistics into the Imperator SQLite database.
//!
//! [`run`] loads the Maximus control files, imports into a scratch database next to the target, and
//! renames it into place only when every step has finished, so a failed import never leaves a
//! half-written database behind. The Maximus tree is only ever read. A dry run imports into a
//! temporary database that is deleted afterwards, so it reports exactly what a real run would.

mod callers;
mod files;
mod messages;
pub mod report;
mod system;
mod users;
mod verify;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use imp_config::{Diagnostic, SystemConfig};
use imp_store::Database;
use imp_store::users::UserId;
use jiff::civil::DateTime;

pub use report::{Issue, Report, Step};
use system::V3System;

/// What to import and where.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The Maximus system directory, or its `max.ctl`.
    pub system: PathBuf,
    /// The Imperator database to create. `None` uses `Database` from `max.ctl` (default `Imperator.db`
    /// in the system directory).
    pub database: Option<PathBuf>,
    /// Import into a temporary database and discard it.
    pub dry_run: bool,
    /// Replace an existing target database.
    pub force: bool,
}

/// Progress notifications for long imports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress<'a> {
    /// A step is starting.
    Step {
        /// 1-based step number.
        number: usize,
        /// Number of steps.
        total: usize,
        /// What the step imports.
        name: &'a str,
    },
    /// Items done within one part of a step (an area, a file).
    Items {
        /// What is being imported.
        name: &'a str,
        /// Items done so far.
        done: usize,
        /// Items in total.
        total: usize,
    },
}

/// State shared by the import steps.
pub(crate) struct Importer<'a> {
    pub system: &'a V3System,
    pub db: &'a Database,
    pub report: &'a mut Report,
    pub progress: &'a mut dyn FnMut(Progress<'_>),
    /// The import time, used for `created_at` and Maximus deletions.
    pub now: DateTime,
    /// Imported users by Maximus last-read slot.
    pub users_by_slot: HashMap<u16, UserId>,
}

type StepFn = fn(&mut Importer<'_>) -> Result<()>;

/// The import steps, in order.
const STEPS: &[(&str, StepFn)] = &[
    ("users", users::import),
    ("messages", messages::import),
    ("files", files::import),
    ("callers", callers::import),
    ("verify", verify::import),
];

/// Runs an import and returns its report.
///
/// # Errors
///
/// Returns an error when the Maximus configuration cannot be loaded, the target exists without
/// [`Options::force`], or the database cannot be written. Problems with individual records are
/// reported, not returned.
pub fn run(options: &Options, progress: &mut dyn FnMut(Progress<'_>)) -> Result<Report> {
    let mut report = Report {
        dry_run: options.dry_run,
        ..Report::default()
    };
    let system = V3System::load(&options.system, &mut report)?;
    import(options, progress, &system, report)
}

/// Imports using a configuration already loaded by the caller instead of [`Options::system`].
///
/// # Errors
///
/// As [`run`]. Configuration diagnostics are included in the report.
pub fn run_with_config(
    options: &Options,
    config: &SystemConfig,
    diagnostics: &[Diagnostic],
    progress: &mut dyn FnMut(Progress<'_>),
) -> Result<Report> {
    let mut report = Report {
        dry_run: options.dry_run,
        ..Report::default()
    };
    let system = V3System::from_config(config, diagnostics, &mut report)?;
    import(options, progress, &system, report)
}

fn import(
    options: &Options,
    progress: &mut dyn FnMut(Progress<'_>),
    system: &V3System,
    mut report: Report,
) -> Result<Report> {
    report.source = system.entry.display().to_string();

    let target = match &options.database {
        Some(path) => path.clone(),
        None => system
            .default_database()
            .context("cannot resolve the `Database` path from max.ctl")?,
    };
    let scratch_dir;
    let work = if options.dry_run {
        scratch_dir = tempfile::tempdir().context("cannot create a temporary directory")?;
        scratch_dir.path().join("dry-run.db")
    } else {
        if is_v3_file(&target) {
            bail!(
                "refusing to write over a Maximus file: {}",
                target.display()
            );
        }
        if target.exists() && !options.force {
            bail!(
                "{} already exists; use --force to replace it",
                target.display()
            );
        }
        let work = sidecar(&target, ".importing");
        remove_database(&work)?;
        work
    };

    let db = Database::open(&work)
        .with_context(|| format!("cannot create the database {}", work.display()))?;
    db.write(|tx| {
        imp_store::meta::set(tx, "imported_from", "Maximus v3")?;
        imp_store::meta::set(tx, "import_source", &report.source)
    })?;
    {
        let mut importer = Importer {
            system,
            db: &db,
            report: &mut report,
            progress,
            now: jiff::ZonedDateTime::now().datetime(),
            users_by_slot: HashMap::new(),
        };
        for (number, (name, step)) in STEPS.iter().enumerate() {
            (importer.progress)(Progress::Step {
                number: number + 1,
                total: STEPS.len(),
                name,
            });
            step(&mut importer)?;
        }
    }
    drop(db);

    if !options.dry_run {
        remove_database(&target)?;
        fs::rename(&work, &target)
            .with_context(|| format!("cannot move {} to {}", work.display(), target.display()))?;
        report.database = Some(target.display().to_string());
    }
    Ok(report)
}

/// Checks an imported database against its report: counts, links, SQLite integrity, and
/// foreign keys. Returns the violated invariants; empty when the database is consistent.
/// [`run`] does this as its last step and stores the result in
/// [`Report::invariant_failures`].
///
/// # Errors
///
/// Returns an error when the database cannot be read.
pub fn verify(db: &Database, report: &Report) -> Result<Vec<String>> {
    verify::check(db, report)
}

/// `path` with `suffix` appended to its file name.
fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// The file beside `path` with the same stem and extension `extension`, matched
/// case-insensitively; `path` with that extension when there is none.
pub(crate) fn sibling(path: &Path, extension: &str) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let wanted = format!("{stem}.{extension}");
    find_in(path.parent().unwrap_or(Path::new(".")), &wanted)
        .unwrap_or_else(|| path.with_file_name(wanted))
}

/// The entry of `dir` named `name`, matched case-insensitively.
pub(crate) fn find_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.exists() {
        return Some(exact);
    }
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

/// Removes a database file and its WAL and shared-memory files, if present.
fn remove_database(path: &Path) -> Result<()> {
    for file in [
        path.to_path_buf(),
        sidecar(path, "-wal"),
        sidecar(path, "-shm"),
    ] {
        match fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("cannot remove {}", file.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Whether `path` has an extension that Maximus uses for its own data or control files.
fn is_v3_file(path: &Path) -> bool {
    const V3: &[&str] = &[
        "bbs", "ctl", "idx", "sqd", "sqi", "sql", "msg", "dat", "dmp", "prm", "mnu", "ltf",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| V3.iter().any(|v| e.eq_ignore_ascii_case(v)))
}
