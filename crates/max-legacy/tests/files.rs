//! File-area decoding against synthetic and authentic fixtures (M2-E02-S04).

#![allow(clippy::unwrap_used)]

mod common;

use max_legacy::Diagnostic;
use max_legacy::files::{
    FileDat, FileIndexEntry, ListedFile, ListingLine, flags, parse_files_bbs, read_file_index,
    read_files_dat,
};

fn listed(lines: &[ListingLine]) -> Vec<&ListedFile> {
    lines
        .iter()
        .filter_map(|line| match line {
            ListingLine::File(file) => Some(file),
            ListingLine::Comment(_) => None,
        })
        .collect()
}

/// FB derives these fields from the listing; the rest come from the disk or uploads.
const LISTING_FLAGS: u16 = flags::FILE | flags::NOTIME | flags::NOBYTES | flags::DLCTR;

fn assert_listing_matches_dat(lines: &[ListingLine], dat: &FileDat) {
    let files = listed(lines);
    assert_eq!(files.len(), dat.records.len());
    for (file, record) in files.iter().zip(&dat.records) {
        assert_eq!(file.name, record.name);
        assert_eq!(file.path, record.path, "{}", file.name);
        assert_eq!(file.description, record.description, "{}", file.name);
        assert_eq!(file.times_dl, record.times_dl, "{}", file.name);
        assert_eq!(file.flags, record.flag & LISTING_FLAGS, "{}", file.name);
    }
}

#[test]
fn synthetic_listing_parses_as_fb_would() {
    let lines = parse_files_bbs(&common::synthetic("files/FILES.BBS"));
    assert_eq!(lines.len(), 6);
    assert_eq!(
        lines[0],
        ListingLine::Comment("-- Synthetic file area \u{2550}\u{2550}\u{2550}".into())
    );
    assert!(matches!(&lines[4], ListingLine::Comment(text) if text.starts_with("   An indented")));
    let files = listed(&lines);
    assert_eq!(
        *files[1],
        ListedFile {
            name: "README.TXT".into(),
            path: None,
            description: "Read me first. Explains the synthetic area.".into(),
            flags: flags::FILE | flags::NOTIME,
            times_dl: 0,
        }
    );
    assert_eq!(files[3].path.as_deref(), Some("D:\\Archive\\"));
    assert_eq!(files[3].description, "Lives in another directory \u{2592}");
}

#[test]
fn synthetic_dat_matches_listing() {
    let dat = read_files_dat(
        &common::synthetic("files/FILES.DAT"),
        &common::synthetic("files/FILES.DMP"),
    );
    assert_eq!(dat.diagnostics, Vec::<Diagnostic>::new());
    assert_listing_matches_dat(
        &parse_files_bbs(&common::synthetic("files/FILES.BBS")),
        &dat,
    );

    let maximus = &dat.records[0];
    assert_eq!(maximus.struct_len, 64);
    assert_eq!(maximus.fsize, 1_234_567);
    assert_eq!(maximus.uploader.as_deref(), Some("Sysop Mike"));
    assert_eq!(common::stamp(maximus.fdate), "2002-03-01 12:00:00");
    assert_eq!(dat.records[2].flag, flags::FILE | flags::OFFLINE);
    assert_eq!(dat.records[3].acs.as_deref(), Some("priv>=100"));
    assert_eq!(dat.records[3].password, None);
}

#[test]
fn synthetic_index_points_at_dat_records() {
    let index = read_file_index(&common::synthetic("files/FILES.IDX"));
    let dat = read_files_dat(
        &common::synthetic("files/FILES.DAT"),
        &common::synthetic("files/FILES.DMP"),
    );
    let names: Vec<_> = index.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        ["ELSEWHER.ARC", "GONE.ZIP", "MAXIMUS.ZIP", "README.TXT"]
    );
    for entry in &index {
        assert_eq!(dat.records[usize::from(entry.position)].name, entry.name);
    }
}

#[test]
fn bad_dmp_offsets_and_truncation_are_reported() {
    let mut dat = common::synthetic("files/FILES.DAT");
    dat[42..46].copy_from_slice(&9999u32.to_le_bytes());
    dat.truncate(dat.len() - 10);
    let decoded = read_files_dat(&dat, &common::synthetic("files/FILES.DMP"));
    assert_eq!(decoded.records.len(), 3);
    assert_eq!(decoded.records[0].description, "");
    assert_eq!(decoded.diagnostics.len(), 2);
    assert_eq!(decoded.diagnostics[0].offset, Some(42));
    assert_eq!(decoded.diagnostics[1].offset, Some(192));
}

#[test]
fn authentic_area_round_trips_through_fb() {
    let dat = read_files_dat(
        &common::lab("FILE/UTIL/FILES.DAT"),
        &common::lab("FILE/UTIL/FILES.DMP"),
    );
    assert_eq!(dat.diagnostics, Vec::<Diagnostic>::new());
    assert_listing_matches_dat(&parse_files_bbs(&common::lab("FILE/UTIL/FILES.BBS")), &dat);

    let check = &dat.records[0];
    assert_eq!(check.name, "CHECK.TXT");
    assert_eq!(check.flag, flags::FILE);
    assert_eq!(check.description, "Maximus compatibility test file");
    assert_eq!(check.acs.as_deref(), Some("Demoted"));
    assert_eq!(check.fsize, 37);
    assert_eq!((check.uploader.as_ref(), check.path.as_ref()), (None, None));

    let expected = vec![FileIndexEntry {
        name: "CHECK.TXT".into(),
        area: 2,
        position: 0,
    }];
    assert_eq!(
        read_file_index(&common::lab("FILE/UTIL/FILES.IDX")),
        expected
    );
    assert_eq!(read_file_index(&common::lab("MAXFILES.IDX")), expected);
}
