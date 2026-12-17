//! S04: file areas. `FILES.BBS` stays the source of truth for the listing's order, names and
//! descriptions; `FILES.DAT`/`FILES.DMP` (when FB has compiled them) add uploaders, dates,
//! access strings and passwords; the disk supplies sizes and dates FB never recorded.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use imp_config::FileArea;
use imp_legacy::files::{self as v3, FileRecord, ListedFile, ListingLine};
use imp_store::files::{self, EntryData, FileData, FileFlags};

use crate::report::{FileAreaReport, Step};
use crate::{Importer, Progress};

/// Imports every configured file area.
pub(crate) fn import(imp: &mut Importer<'_>) -> Result<()> {
    let areas = imp.system.file_areas();
    let total = areas.len();
    for (done, area) in areas.into_iter().enumerate() {
        import_area(imp, area)?;
        (imp.progress)(Progress::Items {
            name: "file areas",
            done: done + 1,
            total,
        });
    }
    Ok(())
}

fn import_area(imp: &mut Importer<'_>, area: &FileArea) -> Result<()> {
    let tag = area.name.clone();
    if imp.db.read(|c| files::area_by_tag(c, &tag))?.is_some() {
        imp.report.skip(
            Step::Files,
            &tag,
            "another area already has this name (names are case-insensitive)",
        );
        return Ok(());
    }
    let download = area
        .download
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .and_then(|d| match imp.system.resolve(d) {
            Ok(dir) => Some(dir),
            Err(e) => {
                imp.report.warn(
                    Step::Files,
                    &tag,
                    format!("cannot resolve Download {d}: {e}"),
                );
                None
            }
        });
    let listing = listing_path(imp, area, download.as_deref());

    let mut entry = FileAreaReport {
        tag: tag.clone(),
        source: "none".into(),
        listing: listing
            .as_ref()
            .map_or_else(String::new, |p| p.display().to_string()),
        ..FileAreaReport::default()
    };
    let lines = read_lines(imp, listing.as_deref(), download.as_deref(), &mut entry);

    let mut entries = Vec::with_capacity(lines.len());
    for line in lines {
        match line {
            Line::Comment(text) => {
                entry.comments += 1;
                entries.push(EntryData::comment(text));
            }
            Line::Listed(listed, record) => {
                entry.source_files += 1;
                let mut file = from_listing(listed, record);
                check_disk(imp, download.as_deref(), &mut file, &mut entry);
                entries.push(EntryData::File(file));
            }
            Line::Compiled(record) => {
                entry.source_files += 1;
                let mut file = from_record(record);
                check_disk(imp, download.as_deref(), &mut file, &mut entry);
                entries.push(EntryData::File(file));
            }
        }
    }
    entry.imported_files = entry.source_files;
    if !entry.missing.is_empty() {
        imp.report.warn(
            Step::Files,
            &tag,
            format!(
                "{} listed file(s) are not on disk and were marked offline",
                entry.missing.len()
            ),
        );
    }
    imp.db.write(|tx| {
        let id = files::create_area(tx, &tag)?;
        files::replace_listing(tx, id, &entries)
    })?;
    imp.report.file_areas.push(entry);
    Ok(())
}

/// The area's listing lines from FILES.BBS and/or FILES.DAT, recording the source.
fn read_lines(
    imp: &mut Importer<'_>,
    listing: Option<&Path>,
    download: Option<&Path>,
    entry: &mut FileAreaReport,
) -> Vec<Line> {
    let tag = entry.tag.clone();
    let tag = tag.as_str();
    let bbs = listing.and_then(|p| fs::read(p).ok());
    let dat = listing.and_then(|p| read_dat(imp, tag, p));
    match (bbs, dat) {
        (Some(bbs), dat) => {
            entry.source = if dat.is_some() {
                "files.bbs+files.dat".into()
            } else {
                "files.bbs".into()
            };
            merge(
                imp,
                tag,
                &v3::parse_files_bbs(&bbs),
                dat.unwrap_or_default(),
            )
        }
        (None, Some(dat)) => {
            entry.source = "files.dat".into();
            imp.report.warn(
                Step::Files,
                tag,
                "FILES.BBS is missing; the listing was rebuilt from FILES.DAT",
            );
            dat.into_iter().map(Line::Compiled).collect()
        }
        (None, None) => {
            if download.is_some_and(Path::is_dir) {
                imp.report
                    .warn(Step::Files, tag, "no FILES.BBS; the area was created empty");
            }
            Vec::new()
        }
    }
}

/// The listing file: `FileList` when set, otherwise `FILES.BBS` in the download directory.
fn listing_path(
    imp: &mut Importer<'_>,
    area: &FileArea,
    download: Option<&Path>,
) -> Option<PathBuf> {
    let Some(list) = area.file_list.as_deref().filter(|f| !f.trim().is_empty()) else {
        let dir = download?;
        return Some(crate::find_in(dir, "FILES.BBS").unwrap_or_else(|| dir.join("FILES.BBS")));
    };
    match imp.system.resolve(list) {
        Ok(path) => Some(path),
        Err(e) => {
            imp.report.warn(
                Step::Files,
                &area.name,
                format!("cannot resolve FileList {list}: {e}"),
            );
            None
        }
    }
}

/// Reads the compiled `.DAT`/`.DMP` beside the listing, if FB has built them.
fn read_dat(imp: &mut Importer<'_>, tag: &str, listing: &Path) -> Option<Vec<FileRecord>> {
    let dat = fs::read(crate::sibling(listing, "DAT")).ok()?;
    let dmp = fs::read(crate::sibling(listing, "DMP")).unwrap_or_default();
    let decoded = v3::read_files_dat(&dat, &dmp);
    for d in &decoded.diagnostics {
        imp.report.warn(Step::Files, tag, format!("FILES.DAT: {d}"));
    }
    Some(decoded.records)
}

/// One listing line before conversion.
enum Line {
    Comment(String),
    /// A FILES.BBS entry, with its FILES.DAT record when one matched.
    Listed(ListedFile, Option<FileRecord>),
    /// A FILES.DAT record with no FILES.BBS.
    Compiled(FileRecord),
}

/// Pairs FILES.BBS entries with FILES.DAT records. FB writes records in listing order, so the
/// pairing is positional; when the two disagree (FILES.BBS was edited after FB ran), records
/// are matched by name instead.
fn merge(
    imp: &mut Importer<'_>,
    tag: &str,
    lines: &[ListingLine],
    records: Vec<FileRecord>,
) -> Vec<Line> {
    let listed: Vec<&ListedFile> = lines
        .iter()
        .filter_map(|l| match l {
            ListingLine::File(f) => Some(f),
            ListingLine::Comment(_) => None,
        })
        .collect();
    let in_order = !records.is_empty()
        && records.len() == listed.len()
        && records
            .iter()
            .zip(&listed)
            .all(|(r, l)| r.name.eq_ignore_ascii_case(&l.name));
    if !records.is_empty() && !in_order {
        imp.report.warn(
            Step::Files,
            tag,
            "FILES.DAT is out of date with FILES.BBS (run FB to rebuild it); records were \
             matched by name",
        );
    }
    let mut by_name: HashMap<String, FileRecord> = records
        .into_iter()
        .map(|r| (r.name.to_ascii_uppercase(), r))
        .collect();
    lines
        .iter()
        .map(|line| match line {
            ListingLine::Comment(text) => Line::Comment(text.clone()),
            ListingLine::File(file) => {
                let record = by_name.remove(&file.name.to_ascii_uppercase());
                Line::Listed(file.clone(), record)
            }
        })
        .collect()
}

/// A FILES.BBS entry, completed from its FILES.DAT record when there is one.
fn from_listing(listed: ListedFile, record: Option<FileRecord>) -> FileData {
    let mut file = record.map_or_else(FileData::default, from_record);
    file.name = listed.name;
    file.path = listed.path.or(file.path);
    file.description = vec![listed.description];
    file.download_count = file.download_count.max(listed.times_dl);
    file.flags = FileFlags(file.flags.0 | listed.flags);
    file
}

fn from_record(record: FileRecord) -> FileData {
    FileData {
        name: record.name,
        size: (record.fsize != 0).then_some(u64::from(record.fsize)),
        file_date: record.fdate.to_datetime(),
        upload_date: record.udate.to_datetime(),
        uploader: record.uploader.filter(|u| !u.is_empty()),
        description: vec![record.description],
        download_count: record.times_dl,
        flags: FileFlags(record.flag),
        password: record.password.filter(|p| !p.is_empty()),
        path: record.path.filter(|p| !p.is_empty()),
        access: record.acs.filter(|a| !a.is_empty()),
    }
}

/// Fills size and date from the disk and sets or clears `OFFLINE`. A missing file is listed
/// in the report with the path that was checked.
fn check_disk(
    imp: &Importer<'_>,
    download: Option<&Path>,
    file: &mut FileData,
    entry: &mut FileAreaReport,
) {
    let dir = match file.path.as_deref() {
        Some(path) => imp.system.resolve(path).ok(),
        None => download.map(Path::to_path_buf),
    };
    let found = dir
        .as_deref()
        .and_then(|d| crate::find_in(d, &file.name))
        .and_then(|p| fs::metadata(&p).ok().filter(fs::Metadata::is_file));
    let Some(meta) = found else {
        file.flags = FileFlags(file.flags.0 | FileFlags::OFFLINE.0);
        let shown = match (&dir, &file.path) {
            (Some(d), _) => d.join(&file.name).display().to_string(),
            (None, Some(p)) => format!("{p}{}", file.name),
            (None, None) => file.name.clone(),
        };
        entry.missing.push(shown);
        return;
    };
    file.flags = FileFlags(file.flags.0 & !FileFlags::OFFLINE.0);
    file.size = Some(meta.len());
    if file.file_date.is_none() {
        file.file_date = meta
            .modified()
            .ok()
            .and_then(|t| jiff::ZonedDateTime::try_from(t).ok())
            .map(|z| z.datetime());
    }
}
