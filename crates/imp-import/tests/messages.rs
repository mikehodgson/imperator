#![allow(clippy::unwrap_used)]
//! Message areas: Squish and `*.MSG` bases, reply links, high-water marks, and last-read
//! pointers.

mod common;

use std::fs;

use imp_import::{Report, Step};
use imp_store::Database;
use imp_store::messages::{self, Attributes, LastRead, Message};
use imp_store::users;

fn area<'a>(report: &'a Report, tag: &str) -> &'a imp_import::report::MessageAreaReport {
    report
        .message_areas
        .iter()
        .find(|a| a.tag == tag)
        .unwrap_or_else(|| panic!("no report entry for {tag}"))
}

fn all_messages(db: &Database, tag: &str) -> Vec<Message> {
    db.read(|c| {
        let area = messages::area_by_tag(c, tag)?.unwrap();
        let mut out = Vec::new();
        let mut number = 0;
        while let Some(m) = messages::next(c, area.id, number, &messages::Filter::default())? {
            number = m.number;
            out.push(m);
        }
        Ok(out)
    })
    .unwrap()
}

fn last_read(db: &Database, user: &str, tag: &str) -> LastRead {
    db.read(|c| {
        let user = users::find_by_name(c, user)?.unwrap();
        let area = messages::area_by_tag(c, tag)?.unwrap();
        messages::last_read(c, user.id, area.id)
    })
    .unwrap()
}

fn has_warning(report: &Report, item: &str, text: &str) -> bool {
    report
        .warnings
        .iter()
        .any(|w| w.step == Step::Messages && w.item.contains(item) && w.message.contains(text))
}

fn lfa_record(recipient: &str, area: &str, uid: u32, filename: &str, attributes: u32) -> [u8; 276] {
    let mut record = [0; 276];
    record[..4].copy_from_slice(&1u32.to_le_bytes());
    record[4..4 + recipient.len()].copy_from_slice(recipient.as_bytes());
    record[40..40 + area.len()].copy_from_slice(area.as_bytes());
    record[104..108].copy_from_slice(&uid.to_le_bytes());
    record[108..108 + 4].copy_from_slice(b"Test");
    record[144..144 + filename.len()].copy_from_slice(filename.as_bytes());
    record[264..268].copy_from_slice(&attributes.to_le_bytes());
    record
}

fn write_lfa_database(system: &std::path::Path, records: &[[u8; 276]]) {
    let mut data = vec![0; 276];
    for record in records {
        data.extend_from_slice(record);
    }
    fs::write(system.join("Att.db"), data).unwrap();
}

#[test]
fn lab_areas_keep_their_messages_threads_and_pointers() {
    let (_temp, system) = common::lab_system();
    let (report, db, _out) = common::import(&system);

    let muffin = area(&report, "MUF");
    assert_eq!(muffin.format, "squish");
    assert_eq!((muffin.source_messages, muffin.imported_messages), (2, 2));
    let msgs = all_messages(&db, "MUF");
    assert_eq!(
        msgs.iter().map(|m| (m.number, m.uid)).collect::<Vec<_>>(),
        [(1, 1), (2, 2)]
    );
    assert_eq!(msgs[0].data.to_name, "All");
    assert_eq!(msgs[0].data.replies, [2]);
    assert_eq!(msgs[1].data.reply_to_uid, Some(1));
    assert!(msgs[0].data.written_at.is_some());
    assert!(msgs[0].data.body.contains('\r'));
    assert!(!msgs[0].data.body.contains('\n'));
    assert!(muffin.last_read_pointers > 0);
    assert_eq!(last_read(&db, "Cora Bradley", "MUF").last_read_uid, 2);

    let private = area(&report, "1");
    assert_eq!(private.imported_messages, 1);
    let msg = &all_messages(&db, "1")[0];
    assert!(msg.data.attributes.contains(Attributes::PRIVATE));
    assert_eq!(private.last_read_pointers, 0);

    for empty in ["2", "NET"] {
        let entry = area(&report, empty);
        assert_eq!((entry.source_messages, entry.imported_messages), (0, 0));
    }

    let sdm = area(&report, "SDM");
    assert_eq!(sdm.format, "sdm");
    assert_eq!(sdm.imported_messages, 2);
    let msgs = all_messages(&db, "SDM");
    assert_eq!(
        msgs.iter().map(|m| m.uid).collect::<Vec<_>>(),
        [1, 2],
        "a local area keeps its first message in 1.MSG"
    );
    assert_eq!(msgs[0].data.to_name, "All");
    assert!(report.skipped.iter().all(|s| s.step != Step::Messages));
}

#[test]
fn imports_lfa_files_from_configured_roots_and_preserves_the_source() {
    let (_temp, system) = common::lab_system();
    fs::create_dir_all(system.join("Attach")).unwrap();
    fs::write(system.join("Attach/default.bin"), b"default attachment").unwrap();
    fs::create_dir_all(system.join("PerArea")).unwrap();
    fs::write(system.join("PerArea/area.bin"), b"area attachment").unwrap();
    fs::write(system.join("outside.bin"), b"outside attachment").unwrap();
    fs::create_dir_all(system.join("Msg/Extra")).unwrap();
    fs::copy(system.join("Msg/Sdm/1.MSG"), system.join("Msg/Extra/1.MSG")).unwrap();
    common::append(
        &system.join("msgarea.ctl"),
        "\nMsgArea EXTRA\n        Style   *.MSG Local Pub\n        Path    Msg\\Extra\n        AttachPath PerArea\nEnd MsgArea\n",
    );
    write_lfa_database(
        &system,
        &[
            lfa_record("All", "MUF", 1, "default.bin", 0),
            lfa_record("All", "EXTRA", 1, "area.bin", 0x2000),
            lfa_record(
                "Cora Bradley",
                "MUF",
                2,
                &system.join("outside.bin").display().to_string(),
                0x1000,
            ),
        ],
    );
    let before = common::tree_hashes(&system);
    let (report, db, _out) = common::import(&system);

    for (tag, uid, name, content) in [
        ("MUF", 1, "default.bin", &b"default attachment"[..]),
        ("EXTRA", 1, "area.bin", &b"area attachment"[..]),
    ] {
        let attachment = db
            .read(|conn| {
                let area = messages::area_by_tag(conn, tag)?.unwrap();
                let message = messages::by_uid(conn, area.id, uid)?.unwrap();
                messages::attachment(conn, message.id)
            })
            .unwrap()
            .unwrap();
        assert_eq!(attachment.filename, name);
        assert_eq!(attachment.content, content);
    }
    assert!(report.warnings.iter().all(|warning| {
        !warning.item.contains("LFA block")
            || (!warning.message.contains("missing") && !warning.message.contains("ambiguous"))
    }));
    assert!(has_warning(
        &report,
        "MUF LFA block",
        "outside its configured root"
    ));
    let second = all_messages(&db, "MUF")[1].id;
    assert!(
        db.read(|conn| messages::attachment(conn, second))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        before,
        common::tree_hashes(&system),
        "the Maximus tree changed"
    );
}

#[test]
fn lfa_import_reports_duplicate_missing_and_recipient_mismatches() {
    let (_temp, system) = common::lab_system();
    fs::create_dir_all(system.join("Attach")).unwrap();
    write_lfa_database(
        &system,
        &[
            lfa_record("All", "MUF", 1, "duplicate.bin", 0),
            lfa_record("All", "MUF", 1, "duplicate.bin", 0),
            lfa_record("Cora Bradley", "MUF", 2, "missing.bin", 0),
            lfa_record("not the recipient", "SDM", 1, "wrong.bin", 0),
            lfa_record("All", "UNKNOWN", 1, "unknown.bin", 0),
        ],
    );
    let (report, db, _out) = common::import(&system);

    assert!(has_warning(&report, "MUF LFA block", "ambiguous"));
    assert!(
        has_warning(&report, "uid 2", "is missing"),
        "{:#?}",
        report.warnings
    );
    assert!(has_warning(&report, "uid 1", "recipient"));
    assert!(has_warning(
        &report,
        "UNKNOWN LFA block",
        "no imported message area"
    ));
    let first = all_messages(&db, "MUF")[0].id;
    assert!(
        db.read(|conn| messages::attachment(conn, first))
            .unwrap()
            .is_none()
    );
}

#[test]
fn synthetic_bases_keep_uids_gaps_high_water_and_last_read() {
    let (_temp, system) = common::lab_system();
    common::add_synthetic_message_areas(&system);
    let (report, db, _out) = common::import(&system);

    let syn = area(&report, "SYN");
    assert_eq!((syn.source_messages, syn.imported_messages), (5, 5));
    let msgs = all_messages(&db, "SYN");
    assert_eq!(
        msgs.iter().map(|m| m.uid).collect::<Vec<_>>(),
        [1, 3, 5, 6, 7]
    );
    assert_eq!(msgs[1].data.reply_to_uid, Some(1));
    assert!(msgs[2].data.body.len() > 64 * 1024, "the >64 KiB message");
    // Lab users: New Sysop has slot 0, Cora Bradley slot 1.
    assert_eq!(last_read(&db, "New Sysop", "SYN").last_read_uid, 7);
    assert_eq!(last_read(&db, "Cora Bradley", "SYN").last_read_uid, 3);
    let next = db
        .read(|c| messages::area_by_tag(c, "SYN"))
        .unwrap()
        .unwrap()
        .next_uid;
    assert!(next >= 8);

    let echo = area(&report, "ECHO");
    assert_eq!((echo.source_messages, echo.imported_messages), (3, 3));
    assert_eq!(echo.high_water, 3);
    let msgs = all_messages(&db, "ECHO");
    assert_eq!(msgs.iter().map(|m| m.uid).collect::<Vec<_>>(), [2, 3, 5]);
    assert_eq!(msgs[0].data.replies, [3]);
    assert_eq!(msgs[1].data.reply_to_uid, Some(2));
    let netmail = &msgs[2].data;
    assert!(netmail.attributes.contains(Attributes::PRIVATE));
    let orig = netmail.orig.as_ref().unwrap();
    let dest = netmail.dest.as_ref().unwrap();
    assert_ne!(orig.zone, 0, "zone from INTL");
    assert_ne!((orig.point, dest.point), (0, 0), "points from FMPT/TOPT");
    assert_eq!(
        db.read(|c| messages::area_by_tag(c, "ECHO"))
            .unwrap()
            .unwrap()
            .high_water_uid,
        3
    );
    assert_eq!(last_read(&db, "New Sysop", "ECHO").last_read_uid, 3);
    assert_eq!(last_read(&db, "Cora Bradley", "ECHO").last_read_uid, 2);
}

#[test]
fn damaged_missing_and_misconfigured_bases_are_reported() {
    let (_temp, system) = common::lab_system();
    let synthetic = common::fixtures().join("synthetic");
    for ext in ["SQD", "SQI"] {
        fs::copy(
            synthetic.join(format!("squish-corrupt/BADID.{ext}")),
            system.join(format!("Msg/BADID.{ext}")),
        )
        .unwrap();
    }
    common::copy_dir(&synthetic.join("sdm"), &system.join("Msg/Wrong"));
    common::add_msg_area(&system, "BAD", "Squish Local Pub", "Msg\\Badid");
    common::add_msg_area(&system, "GONE", "Squish Local Pub", "Msg\\Nothere");
    common::add_msg_area(&system, "WRONG", "Squish Local Pub", "Msg\\Wrong");
    let (report, db, _out) = common::import(&system);

    let bad = area(&report, "BAD");
    assert!(bad.imported_messages < 5);
    assert!(has_warning(&report, "BAD", ""), "{:#?}", report.warnings);

    assert_eq!(area(&report, "GONE").imported_messages, 0);
    assert!(has_warning(&report, "GONE", "no message base"));
    assert!(
        db.read(|c| messages::area_by_tag(c, "gone"))
            .unwrap()
            .is_some()
    );

    let wrong = area(&report, "WRONG");
    assert_eq!((wrong.format.as_str(), wrong.imported_messages), ("sdm", 3));
    assert!(has_warning(&report, "WRONG", "only *.MSG files"));
}

#[test]
fn messages_survive_with_charset_and_seen_by() {
    let (_temp, system) = common::lab_system();
    let dir = system.join("Msg/Latin");
    fs::create_dir_all(&dir).unwrap();
    // A *.MSG message in Latin-1 with SEEN-BY lines and a PATH kludge.
    let mut data = vec![0u8; 190];
    data[..4].copy_from_slice(b"Joe\0");
    data[36..40].copy_from_slice(b"All\0");
    data[72..77].copy_from_slice(b"Test\0");
    data.extend_from_slice(
        b"\x01CHRS: LATIN-1 2\rCaf\xe9\r--- \rSEEN-BY: 1/2 3\r\x01PATH: 1/2\r\0",
    );
    fs::write(dir.join("1.MSG"), data).unwrap();
    common::add_msg_area(&system, "LATIN", "*.MSG Echo Pub", "Msg\\Latin");
    let (_report, db, _out) = common::import(&system);

    let msg = &all_messages(&db, "LATIN")[0].data;
    assert_eq!(msg.body, "Caf\u{e9}\r--- \r");
    assert_eq!(msg.seen_by, ["1/2 3"]);
    assert_eq!(msg.path, ["1/2"]);
    assert_eq!(msg.charset.as_deref(), Some("LATIN-1"));
    assert!(msg.kludges.iter().any(|k| k.starts_with("CHRS:")));
}

#[test]
fn imported_bases_report_progress_per_area() {
    let (_temp, system) = common::lab_system();
    let out = tempfile::tempdir().unwrap();
    let mut areas = Vec::new();
    imp_import::run(
        &imp_import::Options {
            system,
            database: Some(out.path().join("v4.db")),
            ..imp_import::Options::default()
        },
        &mut |p| {
            if let imp_import::Progress::Items { name, done, total } = p
                && done == total
            {
                areas.push(name.to_owned());
            }
        },
    )
    .unwrap();
    assert!(areas.contains(&"MUF".to_owned()), "{areas:?}");
}
