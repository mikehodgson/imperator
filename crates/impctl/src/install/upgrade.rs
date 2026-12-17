//! Validate and import a v3 system before publishing its new configuration.

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use imp_config::{ConfigCheck, MaxCtlSettings, SystemConfig, SystemPath, system_resolver};
use imp_core::charset::{Charset, ControlMode};
use imp_paths::SysPath;
use tempfile::{NamedTempFile, TempPath};

use super::{DATABASE, Listeners, config_value};

const BACKUP: &str = "max.ctl.v3.bak";
const MARKER: &str = "; Imperator settings added by impctl init";

pub(super) fn legacy_entry(directory: &Path) -> Result<Option<PathBuf>> {
    let files = root_entries(directory)?;
    Ok(find(&files, "max.ctl")?.or(find(&files, "max.prm")?))
}

pub(super) fn run(
    directory: &Path,
    dry_run: bool,
    listeners: Listeners,
    remaps: &[String],
) -> Result<()> {
    let files = root_entries(directory)?;
    let Some(entry) = find(&files, "max.ctl")? else {
        if find(&files, "max.prm")?.is_some() {
            bail!("found max.prm but no max.ctl; restore the v3 control sources before upgrading");
        }
        bail!("{} has no v3 max.ctl to upgrade", directory.display());
    };
    let metadata = fs::symlink_metadata(&entry)?;
    ensure!(
        metadata.is_file(),
        "not a regular file: {}",
        entry.display()
    );
    ensure_no_upgrade_outputs(&files)?;

    let original = fs::read(&entry).with_context(|| format!("cannot read {}", entry.display()))?;
    let (existing, _) = SystemConfig::load_with_contents(&entry, &original)?;
    let settings = MaxCtlSettings::parse(&existing)?;
    ensure!(
        settings.v4.database_path.eq_ignore_ascii_case(DATABASE),
        "this system specifies a custom Path Database; use imp-import for a manual upgrade"
    );
    let mut block = format!("{MARKER}\n{}", listeners.directives(false)?);
    writeln!(block, "Path Database {DATABASE}")?;
    add_remaps(&mut block, &existing, &settings, remaps)?;
    let updated = append_block(&original, &block)?;
    let (config, diagnostics) = SystemConfig::load_with_contents(&entry, &updated)?;
    let parsed = MaxCtlSettings::parse(&config)?;
    let resolver = system_resolver(&config, Some(&parsed))?;
    let root = config.entry.parent().context("missing system directory")?;
    ensure!(
        resolver.resolve(&parsed.v4.database_path)? == root.join(DATABASE),
        "Path Remap must not redirect the new {DATABASE}"
    );
    let check = ConfigCheck::from_config(&config, diagnostics.clone());
    print!("{}", crate::render(&check));
    ensure!(
        !check.has_errors(),
        "fix the configuration errors before upgrading"
    );

    if dry_run {
        println!(
            "\nWould back up {} to {BACKUP}, append the settings below, and create {DATABASE}.\n{block}\
             No system files will be written.",
            entry.display()
        );
    }
    let staging = if dry_run {
        None
    } else {
        Some(
            tempfile::Builder::new()
                .prefix(".max-upgrade-")
                .tempdir_in(directory)?,
        )
    };
    let mut report = imp_import::run_with_config(
        &imp_import::Options {
            database: staging.as_ref().map(|dir| dir.path().join(DATABASE)),
            dry_run,
            ..imp_import::Options::default()
        },
        &config,
        &diagnostics,
        &mut |event| {
            if let imp_import::Progress::Step {
                number,
                total,
                name,
            } = event
            {
                eprintln!("[{number}/{total}] {name}");
            }
        },
    )?;
    report.database = None;
    if let Some(staging) = staging
        && report.invariant_failures.is_empty()
    {
        publish(
            &entry,
            &original,
            &updated,
            metadata.permissions(),
            &staging.path().join(DATABASE),
        )?;
        report.database = Some(directory.join(DATABASE).display().to_string());
    }
    print!("\n{report}");
    ensure!(
        report.invariant_failures.is_empty(),
        "import verification failed; no upgrade was published"
    );
    Ok(())
}

fn add_remaps(
    block: &mut String,
    config: &SystemConfig,
    settings: &MaxCtlSettings,
    remaps: &[String],
) -> Result<()> {
    let (remaps, remainder) = remaps.as_chunks::<2>();
    ensure!(
        remainder.is_empty(),
        "Path Remap needs a source and a target"
    );
    for [source, target] in remaps {
        writeln!(
            block,
            "Path Remap {} {}",
            config_value(source)?,
            config_value(target)?
        )?;
    }
    let Some((_, system)) = settings
        .system
        .paths
        .iter()
        .rev()
        .find(|(kind, _)| *kind == SystemPath::System)
    else {
        return Ok(());
    };
    if system.as_bytes().get(1) != Some(&b':') {
        return Ok(());
    }
    let mut resolver = SysPath::new(config.entry.parent().context("missing system directory")?)?;
    for remap in &settings.v4.path_remaps {
        resolver.add_remap(remap.clone());
    }
    for [source, target] in remaps {
        resolver.add_remap(imp_paths::PathRemap::new(source, target));
    }
    if matches!(
        resolver.resolve(system),
        Err(imp_paths::PathError::UnmappedDrive(_) | imp_paths::PathError::OutsideRoots(_))
    ) && !remaps
        .iter()
        .any(|[source, _]| system.eq_ignore_ascii_case(source))
    {
        writeln!(block, "Path Remap {} \".\"", config_value(system)?)?;
    }
    Ok(())
}

fn append_block(original: &[u8], block: &str) -> Result<Vec<u8>> {
    let block = format!("\n\n{block}");
    let block = if original.windows(2).any(|pair| pair == b"\r\n") {
        block.replace('\n', "\r\n")
    } else {
        block
    };
    let charset = if original.starts_with(b"\xef\xbb\xbf") {
        Charset::Utf8
    } else {
        Charset::Cp437
    };
    let mut contents = original.to_vec();
    contents.extend(
        charset
            .encode(&block, ControlMode::Text)
            .context("new settings cannot be represented in the existing control file encoding")?,
    );
    Ok(contents)
}

fn publish(
    entry: &Path,
    original: &[u8],
    updated: &[u8],
    permissions: fs::Permissions,
    staged_db: &Path,
) -> Result<()> {
    let directory = entry.parent().context("missing system directory")?;
    let mut replacement = NamedTempFile::new_in(directory)?;
    replacement.write_all(updated)?;
    replacement.as_file().set_permissions(permissions)?;
    replacement.as_file().sync_all()?;
    let mut backup = NamedTempFile::new_in(directory)?;
    backup.write_all(original)?;
    backup.as_file().sync_all()?;
    ensure!(
        fs::read(entry)? == original,
        "max.ctl changed during the import; refusing to replace it"
    );
    ensure_no_upgrade_outputs(&root_entries(directory)?)?;
    backup
        .persist_noclobber(directory.join(BACKUP))
        .context("cannot publish max.ctl backup")?;
    let database = directory.join(DATABASE);
    TempPath::try_from_path(staged_db)?
        .persist_noclobber(&database)
        .with_context(|| format!("cannot publish {}", database.display()))?;
    if let Err(error) = replacement.persist(entry) {
        fs::remove_file(&database).with_context(|| {
            format!(
                "cannot update max.ctl ({error}); also could not remove {}",
                database.display()
            )
        })?;
        return Err(error).context("cannot update max.ctl; its backup was retained");
    }
    Ok(())
}

fn ensure_no_upgrade_outputs(files: &[PathBuf]) -> Result<()> {
    for name in [
        BACKUP,
        DATABASE,
        "Maximus.db",
        "Maximus.db-wal",
        "Maximus.db-shm",
        "Maximus.db-journal",
        "Imperator.db-wal",
        "Imperator.db-shm",
        "Imperator.db-journal",
    ] {
        ensure!(
            find(files, name)?.is_none(),
            "{name} already exists; refusing to overwrite an existing upgrade or database"
        );
    }
    Ok(())
}

fn root_entries(directory: &Path) -> Result<Vec<PathBuf>> {
    fs::read_dir(directory)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.path()))
                .collect()
        })
        .with_context(|| format!("cannot list {}", directory.display()))
}

fn find(files: &[PathBuf], name: &str) -> Result<Option<PathBuf>> {
    let mut matches = files.iter().filter(|path| {
        path.file_name()
            .and_then(|filename| filename.to_str())
            .is_some_and(|filename| filename.eq_ignore_ascii_case(name))
    });
    let found = matches.next();
    ensure!(
        matches.next().is_none(),
        "multiple entries match {name} case-insensitively"
    );
    Ok(found.cloned())
}
