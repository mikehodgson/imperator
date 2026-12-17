//! End-to-end catalogue maintenance with a temporary system and the shipped CLI.
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use imp_legacy::files::parse_files_bbs;
use imp_store::{
    Database,
    files::{self, EntryData, FileFlags},
};

const AREA: &str = "MAIN";
const CATALOG: &str = "catalog.lst";

fn fixture() -> (tempfile::TempDir, Database) {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("max.ctl"),
        r"FileArea MAIN
 Download Files
 FileList Files\CATALOG.LST
End FileArea
",
    )
    .unwrap();
    fs::create_dir(root.path().join("Files")).unwrap();
    let db = Database::open(root.path().join("Imperator.db")).unwrap();
    (root, db)
}

fn run(root: &Path, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_imp-tools"))
        .args(["maxfb", "--system"])
        .arg(root)
        .args(["--area", "main"])
        .args(flags)
        .output()
        .unwrap()
}

fn succeed(root: &Path, flags: &[&str]) -> Output {
    let output = run(root, flags);
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn listing(db: &Database) -> Vec<files::Entry> {
    db.read(|tx| files::listing(tx, files::area_by_tag(tx, AREA)?.unwrap().id))
        .unwrap()
}

#[test]
fn rescan_discovers_files_and_preserves_the_record_when_missing_or_restored() {
    let (root, db) = fixture();
    let area = root.path().join("Files");
    let payload = area.join("paper.txt");
    fs::write(&payload, "one").unwrap();
    let legacy = area.join(CATALOG);
    fs::write(&legacy, "OTHER.ZIP This listing is not implicitly imported").unwrap();
    fs::write(area.join("FILES.DAT"), "old binary index").unwrap();
    fs::write(area.join("catalog.idx"), "custom binary index").unwrap();
    fs::create_dir(area.join("directory")).unwrap();
    let result = succeed(root.path(), &[]);
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 added, 0 offline"));
    let entries = listing(&db);
    assert_eq!(entries.len(), 1);
    let id = entries[0].id;
    let mut file = entries[0].data.as_file().unwrap().clone();
    assert_eq!((file.name.as_str(), file.size), ("paper.txt", Some(3)));
    assert!(file.file_date.is_some() && file.upload_date.is_some());
    file.description = vec!["Kept".into()];
    file.access = Some("Sysop".into());
    file.uploader = Some("Ada".into());
    db.write(|tx| {
        files::update(tx, id, &EntryData::File(file.clone()))?;
        files::record_download(tx, id)
    })
    .unwrap();

    fs::remove_file(&payload).unwrap();
    let result = succeed(root.path(), &[]);
    assert!(String::from_utf8_lossy(&result.stdout).contains("0 added, 1 offline"));
    let entries = listing(&db);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, id);
    assert!(
        entries[0]
            .data
            .as_file()
            .unwrap()
            .flags
            .contains(FileFlags::OFFLINE)
    );
    fs::write(payload, "restored").unwrap();
    succeed(root.path(), &[]);
    let entries = listing(&db);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, id);
    let restored = entries[0].data.as_file().unwrap();
    assert!(!restored.flags.contains(FileFlags::OFFLINE));
    assert_eq!(restored.size, Some(8));
    assert_eq!(restored.download_count, 1);
    assert_eq!(restored.upload_date, file.upload_date);
    assert_eq!(restored.description, file.description);
    assert_eq!(restored.access, file.access);
    assert_eq!(restored.uploader, file.uploader);
    assert_eq!(
        fs::read_to_string(legacy).unwrap(),
        "OTHER.ZIP This listing is not implicitly imported"
    );
}

#[test]
fn explicit_import_export_preserves_legacy_fields_and_refuses_lossy_replacement() {
    let (root, db) = fixture();
    let area = root.path().join("Files");
    let legacy = area.join(CATALOG);
    let original = b"- Downloads\r\nPACK.ZIP /tb [3] Caf\x82\r\n | tools\r\n";
    fs::write(&legacy, original).unwrap();
    fs::write(area.join("pack.zip"), b"file").unwrap();
    succeed(root.path(), &["--import-files-bbs"]);
    succeed(root.path(), &["--import-files-bbs"]);
    let entries = listing(&db);
    assert_eq!(entries.len(), 2);
    assert!(matches!(&entries[0].data, EntryData::Comment { text, .. } if text == "- Downloads"));
    let id = entries[1].id;
    let file = entries[1].data.as_file().unwrap();
    assert_eq!(file.description, ["Caf\u{e9} tools"]);
    assert_eq!(file.download_count, 3);
    assert!(
        file.flags
            .contains(FileFlags::NOTIME | FileFlags::NOBYTES | FileFlags::DLCTR)
    );

    let refused = run(root.path(), &["--export-files-bbs"]);
    assert!(!refused.status.success());
    assert_eq!(fs::read(&legacy).unwrap(), original);
    succeed(root.path(), &["--export-files-bbs", "--replace"]);
    let exported = fs::read(&legacy).unwrap();
    assert_eq!(parse_files_bbs(&exported), parse_files_bbs(original));

    db.write(|tx| {
        let mut entry = file.clone();
        entry.flags = FileFlags::FILE;
        entry.download_count = 0;
        entry.description = vec!["[7] Literal description, not a counter".into()];
        files::update(tx, id, &EntryData::File(entry))
    })
    .unwrap();
    let refused = run(root.path(), &["--export-files-bbs", "--replace"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("cannot round-trip"));
    assert_eq!(fs::read(legacy).unwrap(), exported);
}

#[test]
fn failed_import_rolls_back_catalogue_changes() {
    let (root, db) = fixture();
    let area = root.path().join("Files");
    fs::write(
        area.join(CATALOG),
        b"- New header\r\nKEEP.TXT [99] Changed\r\n..\\outside\\BAD.TXT Invalid location\r\n",
    )
    .unwrap();
    fs::write(area.join("KEEP.TXT"), b"payload").unwrap();
    succeed(root.path(), &[]);
    let before = listing(&db);
    let refused = run(root.path(), &["--import-files-bbs"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("invalid indexed file location"));
    assert_eq!(listing(&db), before);
}
