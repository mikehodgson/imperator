//! S04: the file repository.

use std::error::Error as StdError;

use jiff::civil::date;
use max_store::files::{self, EntryData, FileData, FileFlags};
use max_store::password::PasswordHash;
use max_store::users::{self, User};
use max_store::{Database, Error};

type TestResult = Result<(), Box<dyn StdError>>;

fn open() -> Result<(tempfile::TempDir, Database), Box<dyn StdError>> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("max.db"))?;
    Ok((dir, db))
}

fn file(name: &str) -> EntryData {
    EntryData::File(FileData {
        name: name.into(),
        size: Some(1024),
        description: vec![format!("{name} description")],
        flags: FileFlags::FILE,
        ..FileData::default()
    })
}

fn names(entries: &[files::Located]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|found| found.entry.data.as_file().map(|f| f.name.clone()))
        .collect()
}

#[test]
fn flag_bits_match_fb() {
    let all = [
        (FileFlags::FILE, 0x01),
        (FileFlags::OFFLINE, 0x02),
        (FileFlags::DELETED, 0x04),
        (FileFlags::COMMENT, 0x08),
        (FileFlags::NOTIME, 0x10),
        (FileFlags::NOBYTES, 0x20),
        (FileFlags::DLCTR, 0x40),
    ];
    for (flag, bits) in all {
        assert_eq!(flag.bits(), bits);
    }
    assert!((FileFlags::FILE | FileFlags::NOTIME).contains(FileFlags::NOTIME));
}

#[test]
fn listing_round_trips_files_and_comments_in_order() -> TestResult {
    let (_dir, db) = open()?;
    let full = EntryData::File(FileData {
        name: "MAX302.ZIP".into(),
        size: Some(5_000_000_000),
        file_date: Some(date(1998, 3, 1).at(12, 0, 0, 0)),
        upload_date: Some(date(2026, 1, 2).at(3, 4, 5, 0)),
        uploader: Some("Sysop".into()),
        description: vec!["Maximus 3.02".into(), "  second line".into()],
        download_count: 42,
        flags: FileFlags::FILE
            | FileFlags::NOTIME
            | FileFlags::NOBYTES
            | FileFlags::DLCTR
            | FileFlags(0x8000),
        password: Some("SECRET".into()),
        path: Some("D:\\CDROM\\".into()),
        access: Some("Normal".into()),
    });
    let listing = vec![
        EntryData::comment("--- Maximus releases ---"),
        full,
        EntryData::comment(""),
        file("README.TXT"),
        EntryData::Comment {
            text: "offline comment".into(),
            flags: FileFlags::COMMENT | FileFlags::OFFLINE,
        },
    ];
    let area = db.write(|tx| {
        let area = files::create_area(tx, "MAX")?;
        files::replace_listing(tx, area, &listing)?;
        Ok(area)
    })?;
    let stored = db.read(|c| files::listing(c, area))?;
    let data: Vec<_> = stored.iter().map(|e| e.data.clone()).collect();
    assert_eq!(data, listing);
    assert_eq!(
        stored.iter().map(|e| e.position).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );

    let found = db
        .read(|c| files::find(c, area, "max302.zip"))?
        .ok_or("missing")?;
    assert_eq!(found.position, 2);
    db.write(|tx| files::record_download(tx, found.id))?;
    let again = db.read(|c| files::entry(c, found.id))?.ok_or("missing")?;
    assert_eq!(again.data.as_file().map(|f| f.download_count), Some(43));

    let comment_id = stored[0].id;
    assert!(matches!(
        db.write(|tx| files::record_download(tx, comment_id)),
        Err(Error::NotFound(_))
    ));
    Ok(())
}

#[test]
fn insert_update_and_remove_keep_order() -> TestResult {
    let (_dir, db) = open()?;
    let area = db.write(|tx| files::create_area(tx, "UPLOADS"))?;
    db.write(|tx| {
        for name in ["A.ZIP", "B.ZIP", "D.ZIP"] {
            files::append(tx, area, &file(name))?;
        }
        files::insert_at(tx, area, 3, &file("C.ZIP"))?;
        files::insert_at(tx, area, 1, &EntryData::comment("header"))?;
        files::append(tx, area, &file("E.ZIP"))
    })?;
    let order = |db: &Database| -> max_store::Result<Vec<String>> {
        Ok(db
            .read(|c| files::listing(c, area))?
            .into_iter()
            .map(|e| match e.data {
                EntryData::File(f) => f.name,
                EntryData::Comment { text, .. } => text,
            })
            .collect())
    };
    assert_eq!(
        order(&db)?,
        ["header", "A.ZIP", "B.ZIP", "C.ZIP", "D.ZIP", "E.ZIP"]
    );

    let b = db
        .read(|c| files::find(c, area, "B.ZIP"))?
        .ok_or("missing")?;
    db.write(|tx| files::update(tx, b.id, &file("B2.ZIP")))?;
    assert!(db.write(|tx| files::remove(tx, b.id))?);
    assert!(!db.write(|tx| files::remove(tx, b.id))?);
    assert_eq!(order(&db)?, ["header", "A.ZIP", "C.ZIP", "D.ZIP", "E.ZIP"]);
    let e = db.write(|tx| files::append(tx, area, &file("F.ZIP")))?;
    assert_eq!(e.position, 7);

    assert!(matches!(
        db.write(|tx| files::append(tx, area, &file(""))),
        Err(Error::Invalid { field: "name", .. })
    ));
    assert!(matches!(
        db.write(|tx| files::update(tx, 9999, &file("X"))),
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        db.write(|tx| files::create_area(tx, "uploads")),
        Err(Error::Conflict { .. })
    ));
    Ok(())
}

#[test]
fn wildcard_conversion() {
    assert_eq!(files::dos_wildcard_to_like("*.*"), "%");
    assert_eq!(files::dos_wildcard_to_like("MAX*.Z?P"), "MAX%.Z_P");
    assert_eq!(files::dos_wildcard_to_like("A_B%C\\"), "A\\_B\\%C\\\\");
}

#[test]
fn locate_matches_across_areas() -> TestResult {
    let (_dir, db) = open()?;
    db.write(|tx| {
        let one = files::create_area(tx, "B-AREA")?;
        files::replace_listing(
            tx,
            one,
            &[
                file("MAX302.ZIP"),
                EntryData::comment("MAX comment is not a file"),
                file("MAX_UTIL.ZIP"),
                file("MAXIMUS.TXT"),
            ],
        )?;
        let two = files::create_area(tx, "A-AREA")?;
        let mut deleted = FileData {
            name: "MAXOLD.ZIP".into(),
            flags: FileFlags::FILE | FileFlags::DELETED,
            ..FileData::default()
        };
        files::replace_listing(
            tx,
            two,
            &[file("max200.zip"), EntryData::File(deleted.clone())],
        )?;
        deleted.flags = FileFlags::FILE;
        files::append(
            tx,
            two,
            &EntryData::File(FileData {
                name: "MAXAB.ZIP".into(),
                ..deleted
            }),
        )?;
        Ok(())
    })?;

    let found = db.read(|c| files::locate(c, "max*.zip"))?;
    assert_eq!(
        names(&found),
        ["max200.zip", "MAXAB.ZIP", "MAX302.ZIP", "MAX_UTIL.ZIP"]
    );
    assert_eq!(found[0].area_tag, "A-AREA");
    assert_eq!(
        names(&db.read(|c| files::locate(c, "MAX_*"))?),
        ["MAX_UTIL.ZIP"]
    );
    assert_eq!(
        names(&db.read(|c| files::locate(c, "MAX???.ZIP"))?),
        ["max200.zip", "MAX302.ZIP"]
    );
    assert_eq!(db.read(|c| files::locate(c, "*.*"))?.len(), 5);
    assert_eq!(
        names(&db.read(|c| files::locate(c, "NOPE*"))?),
        Vec::<String>::new()
    );
    Ok(())
}

#[test]
fn prefix_locate_uses_the_filename_index() -> TestResult {
    let (_dir, db) = open()?;
    let plan: Vec<String> = db.read(|c| {
        let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {}", files::LOCATE_SQL))?;
        let rows = stmt.query_map(
            max_store::rusqlite::params![
                files::dos_wildcard_to_like("MAX_*.ZIP"),
                FileFlags::DELETED.bits()
            ],
            |row| row.get::<_, String>(3),
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    })?;
    assert!(
        plan.iter().any(|step| step.contains("INDEX files_name")),
        "plan does not use the index: {plan:?}"
    );
    assert!(
        !plan.iter().any(|step| step.starts_with("SCAN f")),
        "{plan:?}"
    );
    Ok(())
}

#[test]
fn download_queue_keeps_order_and_cascades() -> TestResult {
    let (_dir, db) = open()?;
    let user = User::new(
        "Queue User",
        PasswordHash::legacy_md5([0; 16]),
        date(2026, 1, 1).at(0, 0, 0, 0),
    );
    let user_id = db.write(|tx| users::insert(tx, &user))?;
    let (area, ids) = db.write(|tx| {
        let area = files::create_area(tx, "Q")?;
        let ids = ["ONE.ZIP", "TWO.ZIP", "THREE.ZIP"]
            .into_iter()
            .map(|name| files::append(tx, area, &file(name)).map(|e| e.id))
            .collect::<max_store::Result<Vec<_>>>()?;
        Ok((area, ids))
    })?;

    db.write(|tx| {
        files::queue_download(tx, user_id, ids[2])?;
        files::queue_download(tx, user_id, ids[0])?;
        files::queue_download(tx, user_id, ids[2])?;
        files::queue_download(tx, user_id, ids[1])
    })?;
    let queued = db.read(|c| files::queued_downloads(c, user_id))?;
    assert_eq!(names(&queued), ["THREE.ZIP", "ONE.ZIP", "TWO.ZIP"]);
    assert_eq!(queued[0].area_tag, "Q");

    assert!(db.write(|tx| files::unqueue_download(tx, user_id, ids[0]))?);
    db.write(|tx| files::remove(tx, ids[2]).map(drop))?;
    assert_eq!(
        names(&db.read(|c| files::queued_downloads(c, user_id))?),
        ["TWO.ZIP"]
    );

    db.write(|tx| files::delete_area(tx, area))?;
    assert_eq!(
        names(&db.read(|c| files::queued_downloads(c, user_id))?),
        Vec::<String>::new()
    );
    db.write(|tx| files::clear_queue(tx, user_id))?;
    assert!(matches!(
        db.write(|tx| files::delete_area(tx, area)),
        Err(Error::NotFound(_))
    ));
    Ok(())
}
