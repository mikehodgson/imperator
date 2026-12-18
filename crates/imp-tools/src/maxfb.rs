use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
    fs,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail, ensure};
use clap::Args;
use imp_config::{
    AreaDefinitions, AreaEntry, FileArea, FileAreaFlag, MaxCtlSettings, SystemConfig,
    system_resolver,
};
use imp_core::charset::{Charset, ControlMode};
use imp_legacy::files::{ListedFile, ListingLine, MAX_NAME_LEN, parse_files_bbs};
use imp_paths::SysPath;
use imp_store::{
    Database,
    files::{self, EntryData, FileAreaId, FileData, FileFlags},
    rusqlite::Connection,
};
use jiff::{Timestamp, ZonedDateTime, civil::DateTime, tz::TimeZone};

#[cfg(test)]
mod tests {
    use crate::{Cli, Command};
    use clap::Parser;
    use std::path::Path;

    #[test]
    fn system_defaults_to_data_and_accepts_override() -> Result<(), clap::Error> {
        for (args, expected) in [
            (vec!["imp-tools", "impfb"], "data"),
            (vec!["imp-tools", "impfb", "--system", "."], "."),
        ] {
            assert!(matches!(
                Cli::try_parse_from(args)?.command,
                Command::Maxfb(options) if options.system == Path::new(expected)
            ));
        }
        Ok(())
    }
}

#[derive(Args, Debug)]
pub(super) struct Options {
    /// System directory or the max.ctl entry file.
    #[arg(long, default_value = imp_core::DEFAULT_SYSTEM_DIRECTORY)]
    system: PathBuf,
    /// Reconcile only this area tag (including its division prefix).
    #[arg(long)]
    area: Option<String>,
    /// Merge an existing legacy FILES.BBS before rescanning.
    #[arg(long, conflicts_with = "export_files_bbs")]
    import_files_bbs: bool,
    /// Export the current index to FILES.BBS instead of rescanning.
    #[arg(long)]
    export_files_bbs: bool,
    /// Allow export to replace an existing listing.
    #[arg(long, requires = "export_files_bbs")]
    replace: bool,
}

pub(super) fn run(options: &Options) -> Result<()> {
    let (config, warnings) =
        SystemConfig::load(&options.system).map_err(|error| anyhow::anyhow!("{error}"))?;
    let settings = MaxCtlSettings::parse(&config).map_err(|error| anyhow::anyhow!("{error}"))?;
    let definitions =
        AreaDefinitions::parse(&config).map_err(|error| anyhow::anyhow!("{error}"))?;
    for warning in warnings
        .iter()
        .chain(&settings.diagnostics)
        .chain(&definitions.diagnostics)
    {
        tracing::warn!(%warning, "configuration diagnostic");
    }
    let paths = system_resolver(&config, Some(&settings))?;
    let database = paths.resolve(&settings.v4.database_path)?;
    let db = Database::open(&database)?;
    let database = database.canonicalize()?;
    let mut protected = vec![config.entry.canonicalize()?, database.clone()];
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut companion = database.as_os_str().to_owned();
        companion.push(suffix);
        protected.push(PathBuf::from(companion));
    }
    let selected: Vec<_> = areas(&definitions.file)
        .into_iter()
        .filter(|area| {
            options
                .area
                .as_ref()
                .is_none_or(|tag| area.name.eq_ignore_ascii_case(tag))
        })
        .filter(|area| options.area.is_some() || area.download.is_some())
        .collect();
    ensure!(!selected.is_empty(), "no configured download areas match");
    for area in selected {
        maintain(&db, &paths, area, options, &protected)
            .with_context(|| format!("file area {}", area.name))?;
    }
    Ok(())
}

fn areas(entries: &[AreaEntry<FileArea>]) -> Vec<&FileArea> {
    let mut result = Vec::new();
    for entry in entries {
        match entry {
            AreaEntry::Area(area) => result.push(area),
            AreaEntry::Division(group) => result.extend(areas(&group.children)),
        }
    }
    result
}

fn maintain(
    db: &Database,
    paths: &SysPath,
    area: &FileArea,
    options: &Options,
    protected: &[PathBuf],
) -> Result<()> {
    let directory = area
        .download
        .as_deref()
        .context("no Download directory configured")?;
    let legacy = area
        .file_list
        .clone()
        .unwrap_or_else(|| join(directory, "FILES.BBS"));
    let listing = paths.resolve(&legacy)?;
    if options.export_files_bbs || options.import_files_bbs {
        ensure!(
            !protected.contains(&listing)
                && (!listing.try_exists()? || !protected.contains(&listing.canonicalize()?)),
            "FileList points to the configuration or database"
        );
    }
    if options.export_files_bbs {
        let entries = db.read(|tx| {
            let area = files::area_by_tag(tx, &area.name)?
                .ok_or(imp_store::Error::NotFound("file area index"))?;
            files::listing(tx, area.id)
        })?;
        let bytes = export(entries.into_iter().map(|entry| entry.data))?;
        write_listing(&listing, &bytes, options.replace)?;
        println!("{}: exported {}", area.name, listing.display());
        return Ok(());
    }
    let root = paths.resolve_existing(directory)?;
    let mut excluded = protected.to_vec();
    let parent = listing.parent().context("missing FileList parent")?;
    let name = listing.file_name().context("missing FileList name")?;
    excluded.push(listing.clone());
    if parent.try_exists()? {
        let canonical_listing = parent.canonicalize()?.join(name);
        for extension in ["DAT", "IDX", "DMP"] {
            excluded.push(canonical_listing.with_extension(extension));
        }
        excluded.push(canonical_listing);
    }
    let disk = scan(&root, &excluded)?;
    let listed = if options.import_files_bbs {
        import_listing(&listing)?
    } else {
        Vec::new()
    };
    let (added, offline) = db.write(|tx| {
        let id = files::ensure_area(tx, &area.name)?;
        if !listed.is_empty() {
            merge_listing(tx, id, listed)?;
        }
        reconcile(tx, id, area, paths, disk, &excluded)
    })?;
    println!("{}: {added} added, {offline} offline", area.name);
    Ok(())
}

fn import_listing(path: &Path) -> Result<Vec<ListingLine>> {
    const MAX_LISTING: u64 = 16 * 1024 * 1024;
    ensure!(
        fs::metadata(path)?.is_file(),
        "FileList is not a regular file"
    );
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_LISTING + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_LISTING,
        "FILES.BBS exceeds the import size limit"
    );
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    Ok(parse_files_bbs(&bytes))
}

fn merge_listing(
    tx: &Connection,
    area_id: FileAreaId,
    listed: Vec<ListingLine>,
) -> imp_store::Result<()> {
    let mut seen: HashSet<_> = files::listing(tx, area_id)?
        .into_iter()
        .filter_map(|entry| match entry.data {
            EntryData::Comment { text, .. } => Some(text),
            EntryData::File(_) => None,
        })
        .collect();
    for line in listed {
        match line {
            ListingLine::Comment(text) if seen.insert(text.clone()) => {
                files::append(tx, area_id, &EntryData::comment(text))?;
            }
            ListingLine::Comment(_) => {}
            ListingLine::File(listed) => {
                if !basename(&listed.name) {
                    return Err(imp_store::Error::Invalid {
                        field: "FILES.BBS filename",
                        reason: format!("{:?} is not a basename", listed.name),
                    });
                }
                let old = files::find(tx, area_id, &listed.name)?;
                let mut file = old
                    .as_ref()
                    .and_then(|entry| entry.data.as_file())
                    .cloned()
                    .unwrap_or_else(|| FileData {
                        name: listed.name,
                        ..FileData::default()
                    });
                file.path = file.path.or(listed.path);
                file.description = vec![listed.description];
                file.download_count = file.download_count.max(listed.times_dl);
                file.flags |= FileFlags(listed.flags);
                let data = EntryData::File(file);
                if let Some(entry) = old {
                    files::update(tx, entry.id, &data)?;
                } else {
                    files::append(tx, area_id, &data)?;
                }
            }
        }
    }
    Ok(())
}

type DiskFiles = BTreeMap<String, (String, DiskFile)>;

fn reconcile(
    tx: &Connection,
    area_id: FileAreaId,
    area: &FileArea,
    paths: &SysPath,
    disk: DiskFiles,
    excluded: &[PathBuf],
) -> imp_store::Result<(usize, usize)> {
    let mut offline = 0;
    let mut known = HashSet::new();
    for entry in files::listing(tx, area_id)? {
        let EntryData::File(mut file) = entry.data else {
            continue;
        };
        let key = file.name.to_ascii_uppercase();
        let local = disk.get(&key).map(|(_, meta)| *meta);
        known.insert(key);
        if file.flags.contains(FileFlags::DELETED) {
            continue;
        }
        let info = if let Some(explicit) = &file.path {
            explicit_file(paths, explicit, &file.name, excluded).map_err(|error| {
                imp_store::Error::Invalid {
                    field: "indexed file location",
                    reason: format!("{}: {error:#}", file.name),
                }
            })?
        } else {
            local
        };
        if let Some(info) = info {
            file.flags.0 &= !FileFlags::OFFLINE.0;
            file.size = Some(info.size);
            file.file_date = Some(info.stamp);
        } else {
            file.flags |= FileFlags::OFFLINE;
            offline += 1;
        }
        files::update(tx, entry.id, &EntryData::File(file))?;
    }
    let mut added = 0;
    let now = ZonedDateTime::now().datetime();
    let mut flags = FileFlags::FILE;
    if area.kind.flags.contains(&FileAreaFlag::FreeBytes) {
        flags |= FileFlags::NOBYTES;
    }
    if area.kind.flags.contains(&FileAreaFlag::FreeTime) {
        flags |= FileFlags::NOTIME;
    }
    for (key, (name, meta)) in disk {
        if known.contains(&key) {
            continue;
        }
        files::append(
            tx,
            area_id,
            &EntryData::File(FileData {
                name,
                size: Some(meta.size),
                file_date: Some(meta.stamp),
                upload_date: Some(now),
                flags,
                ..FileData::default()
            }),
        )?;
        added += 1;
    }
    Ok((added, offline))
}

#[derive(Clone, Copy)]
struct DiskFile {
    size: u64,
    stamp: DateTime,
}

fn basename(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(['\\', '/', ':', '*', '?'])
        && !name.chars().any(char::is_control)
}

fn join(directory: &str, name: &str) -> String {
    format!(r"{}\{name}", directory.trim_end_matches(['\\', '/']))
}

fn disk_file(path: &Path) -> Result<Option<DiskFile>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("stat {}", path.display())),
    };
    Ok(Some(DiskFile {
        size: meta.len(),
        stamp: Timestamp::try_from(meta.modified()?)?
            .to_zoned_datetime(TimeZone::system())
            .datetime(),
    }))
}

fn explicit_file(
    paths: &SysPath,
    directory: &str,
    name: &str,
    excluded: &[PathBuf],
) -> Result<Option<DiskFile>> {
    ensure!(basename(name), "invalid indexed filename");
    let path = paths.resolve(&join(directory, name))?;
    let Some(info) = disk_file(&path)? else {
        return Ok(None);
    };
    Ok((!excluded.contains(&path.canonicalize()?)).then_some(info))
}

fn scan(root: &Path, excluded: &[PathBuf]) -> Result<DiskFiles> {
    let mut disk = BTreeMap::new();
    for item in fs::read_dir(root)? {
        let item = item?;
        let path = item.path();
        let name = item.file_name();
        let Some(name) = name.to_str() else {
            tracing::warn!(path = %path.display(), "skipping non-Unicode filename");
            continue;
        };
        let key = name.to_ascii_uppercase();
        if !basename(name)
            || excluded.iter().any(|other| {
                other.parent() == Some(root)
                    && other
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|other| other.eq_ignore_ascii_case(name))
            })
            || matches!(
                key.as_str(),
                "FILES.BBS" | "FILES.DAT" | "FILES.IDX" | "FILES.DMP" | "MAXFILES.IDX"
            )
        {
            continue;
        }
        if let Some(meta) = disk_file(&path)? {
            ensure!(
                disk.insert(key, (name.to_owned(), meta)).is_none(),
                "case-insensitive filename collision: {name}"
            );
        }
    }
    Ok(disk)
}

fn export(listing: impl IntoIterator<Item = EntryData>) -> Result<Vec<u8>> {
    let mut text = String::new();
    let mut expected = Vec::new();
    for entry in listing {
        match entry {
            EntryData::Comment { text: mut line, .. } => {
                ensure!(
                    !line.contains(['\n', '\r', '\0']),
                    "multiline catalogue comment"
                );
                if line
                    .as_bytes()
                    .first()
                    .is_some_and(|&b| b.is_ascii_graphic() && b != b'-')
                    || line.trim_start().starts_with(['+', '|'])
                {
                    line.insert_str(0, "- ");
                }
                write!(text, "{line}\r\n")?;
                expected.push(ListingLine::Comment(line));
            }
            EntryData::File(file) if file.flags.contains(FileFlags::DELETED) => {}
            EntryData::File(file) => {
                expected.push(ListingLine::File(export_file(&mut text, file)?));
            }
        }
    }
    let bytes = Charset::Cp437.encode(&text, ControlMode::Text)?;
    if Charset::Cp437.decode(&bytes, ControlMode::Text)? != text {
        bail!("catalogue text contains characters not representable in CP437");
    }
    if !bytes.is_empty() {
        ensure!(
            parse_files_bbs(&bytes) == expected,
            "catalogue text cannot round-trip through FILES.BBS (check names, indentation, switches and counters)"
        );
    }
    Ok(bytes)
}

fn export_file(text: &mut String, mut file: FileData) -> Result<ListedFile> {
    let name = file.name.to_ascii_uppercase();
    ensure!(
        basename(&name)
            && name.is_ascii()
            && name.len() <= MAX_NAME_LEN
            && !name.starts_with('-')
            && !name.chars().any(char::is_whitespace),
        "{name:?} is not a legacy FILES.BBS filename"
    );
    if let Some(path) = &mut file.path {
        ensure!(
            !path.is_empty() && !path.chars().any(|ch| ch.is_whitespace() || ch.is_control()),
            "{path:?} is not a legacy FILES.BBS path"
        );
        if !path.ends_with(['\\', '/']) {
            path.push('\\');
        }
        text.push_str(path);
    }
    write!(text, "{name} ")?;
    let switches = file.flags.0 & (FileFlags::NOTIME.0 | FileFlags::NOBYTES.0);
    if switches != 0 {
        text.push('/');
        if file.flags.contains(FileFlags::NOTIME) {
            text.push('t');
        }
        if file.flags.contains(FileFlags::NOBYTES) {
            text.push('b');
        }
        text.push(' ');
    }
    let mut flags = FileFlags::FILE.0 | switches;
    if file.download_count != 0 || file.flags.contains(FileFlags::DLCTR) {
        write!(text, "[{}] ", file.download_count)?;
        flags |= FileFlags::DLCTR.0;
    }
    for (index, line) in file.description.iter().enumerate() {
        ensure!(
            !line.contains(['\r', '\n', '\0']),
            "{name}: invalid description line"
        );
        if index != 0 {
            text.push_str("\r\n | ");
        }
        text.push_str(line);
    }
    text.push_str("\r\n");
    Ok(ListedFile {
        name,
        path: file.path,
        description: file.description.join(" "),
        flags,
        times_dl: file.download_count,
    })
}

fn write_listing(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let mut output =
        tempfile::NamedTempFile::new_in(path.parent().context("missing listing directory")?)?;
    output.write_all(bytes)?;
    output.as_file().sync_all()?;
    if replace {
        output.persist(path)?;
    } else {
        output.persist_noclobber(path)?;
    }
    Ok(())
}
