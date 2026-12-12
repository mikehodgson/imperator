#![allow(clippy::unwrap_used)]
//! File areas: FILES.BBS merged with FILES.DAT/DMP, disk metadata, and missing files.

mod common;

use std::fs;

use max_import::Report;
use max_import::report::FileAreaReport;
use max_store::Database;
use max_store::files::{self, EntryData, FileData, FileFlags};

fn area<'a>(report: &'a Report, tag: &str) -> &'a FileAreaReport {
    report
        .file_areas
        .iter()
        .find(|a| a.tag == tag)
        .unwrap_or_else(|| panic!("no report entry for {tag}"))
}

fn listing(db: &Database, tag: &str) -> Vec<EntryData> {
    db.read(|c| {
        let area = files::area_by_tag(c, tag)?.unwrap();
        files::listing(c, area.id)
    })
    .unwrap()
    .into_iter()
    .map(|e| e.data)
    .collect()
}

fn file<'a>(entries: &'a [EntryData], name: &str) -> &'a FileData {
    entries
        .iter()
        .filter_map(EntryData::as_file)
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("{name} not listed"))
}

#[test]
fn the_lab_area_keeps_fb_metadata_and_reports_the_missing_file() {
    let (_temp, system) = common::lab_system();
    let (report, db, _out) = common::import(&system);

    let util = area(&report, "2");
    assert_eq!(util.source, "files.bbs+files.dat");
    assert_eq!((util.source_files, util.imported_files), (1, 1));
    assert_eq!(util.missing.len(), 1);
    assert!(util.missing[0].ends_with("CHECK.TXT"), "{:?}", util.missing);
    let entries = listing(&db, "2");
    let check = file(&entries, "CHECK.TXT");
    assert_eq!(check.description, ["Maximus compatibility test file"]);
    assert_eq!(check.access.as_deref(), Some("Demoted"));
    assert_eq!(check.size, Some(37));
    assert!(check.flags.contains(FileFlags::FILE | FileFlags::OFFLINE));
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.item == "2" && w.message.contains("not on disk"))
    );

    // The other areas have no listing and import empty.
    for tag in ["0", "1", "3"] {
        assert_eq!(area(&report, tag).source, "none");
        assert_eq!(listing(&db, tag), Vec::new());
    }
}

#[test]
fn files_on_disk_supply_size_and_stay_online() {
    let (_temp, system) = common::lab_system();
    fs::write(system.join("File/Util/check.txt"), b"hello").unwrap();
    let (report, db, _out) = common::import(&system);

    assert_eq!(area(&report, "2").missing, Vec::<String>::new());
    let entries = listing(&db, "2");
    let check = file(&entries, "CHECK.TXT");
    assert_eq!(check.size, Some(5));
    assert!(!check.flags.contains(FileFlags::OFFLINE));
}

#[test]
fn synthetic_listing_merges_switches_counters_and_paths() {
    let (_temp, system) = common::lab_system();
    let dir = system.join("File/Max");
    common::copy_dir(&common::fixtures().join("synthetic/files"), &dir);
    fs::write(dir.join("MAXIMUS.ZIP"), vec![0u8; 100]).unwrap();
    fs::write(dir.join("readme.txt"), b"read me").unwrap();
    let (report, db, _out) = common::import(&system);

    let max = area(&report, "3");
    assert_eq!(
        (max.source_files, max.imported_files, max.comments),
        (4, 4, 2)
    );
    assert_eq!(max.missing.len(), 2, "{:?}", max.missing);
    assert!(max.missing.iter().any(|m| m.contains("GONE.ZIP")));
    assert!(max.missing.iter().any(|m| m.contains("ELSEWHER.ARC")));

    let entries = listing(&db, "3");
    assert!(matches!(&entries[0], EntryData::Comment { text, .. } if text.starts_with("--")));
    let zip = file(&entries, "MAXIMUS.ZIP");
    assert_eq!(zip.download_count, 12);
    assert_eq!(zip.uploader.as_deref(), Some("Sysop Mike"));
    assert_eq!(zip.size, Some(100), "the disk size wins");
    assert!(zip.file_date.is_some());
    assert!(zip.flags.contains(FileFlags::DLCTR));
    let readme = file(&entries, "README.TXT");
    assert!(readme.flags.contains(FileFlags::NOTIME));
    assert!(!readme.flags.contains(FileFlags::OFFLINE));
    assert_eq!(
        readme.description,
        ["Read me first. Explains the synthetic area."]
    );
    assert!(
        file(&entries, "GONE.ZIP")
            .flags
            .contains(FileFlags::OFFLINE)
    );
    let elsewhere = file(&entries, "ELSEWHER.ARC");
    assert_eq!(elsewhere.path.as_deref(), Some("D:\\Archive\\"));
    assert_eq!(elsewhere.access.as_deref(), Some("priv>=100"));
}

#[test]
fn a_stale_files_dat_is_matched_by_name() {
    let (_temp, system) = common::lab_system();
    let dir = system.join("File/Util");
    common::append(&dir.join("FILES.BBS"), "\r\nNEW.ZIP Added after FB ran\r\n");
    let (report, db, _out) = common::import(&system);

    assert_eq!(area(&report, "2").source_files, 2);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.item == "2" && w.message.contains("out of date"))
    );
    let entries = listing(&db, "2");
    assert_eq!(
        file(&entries, "CHECK.TXT").access.as_deref(),
        Some("Demoted")
    );
    assert_eq!(file(&entries, "NEW.ZIP").access, None);
}
