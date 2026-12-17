//! S03: the message repository.

use std::error::Error as StdError;
use std::time::{Duration, Instant};

use jiff::civil::date;
use imp_core::ftn_address::FtnAddress;
use imp_store::messages::{self, Attributes, Filter, LastRead, MessageData};
use imp_store::password::PasswordHash;
use imp_store::users::{self, User};
use imp_store::{Database, Error, qwk};

type TestResult = Result<(), Box<dyn StdError>>;

fn open() -> Result<(tempfile::TempDir, Database), Box<dyn StdError>> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("max.db"))?;
    Ok((dir, db))
}

fn msg(from: &str, to: &str, subject: &str) -> MessageData {
    MessageData {
        from_name: from.into(),
        to_name: to.into(),
        subject: subject.into(),
        body: format!("{subject}\r"),
        ..MessageData::default()
    }
}

fn add_user(db: &Database, name: &str) -> imp_store::Result<i64> {
    let user = User::new(
        name,
        PasswordHash::legacy_md5([0; 16]),
        date(2026, 1, 1).at(0, 0, 0, 0),
    );
    db.write(|tx| users::insert(tx, &user))
}

#[test]
fn qwk_conferences_survive_restart_and_never_reuse_deleted_numbers() -> TestResult {
    let (dir, db) = open()?;
    let ada = add_user(&db, "Ada Lovelace")?;
    let grace = add_user(&db, "Grace Hopper")?;
    let (general, replies) = db.write(|tx| {
        let general = messages::ensure_area(tx, "GENERAL")?;
        let replies = messages::ensure_area(tx, "REPLIES")?;
        assert_eq!(qwk::conference_for(tx, ada, general)?, 1);
        assert_eq!(qwk::conference_for(tx, ada, replies)?, 2);
        assert_eq!(qwk::conference_for(tx, grace, replies)?, 1);
        Ok((general, replies))
    })?;
    drop(db);
    let db = Database::open(dir.path().join("max.db"))?;
    db.write(|tx| {
        assert_eq!(qwk::conference_for(tx, ada, replies)?, 2);
        assert_eq!(qwk::area_for(tx, grace, 1)?, Some(replies));
        tx.execute("DELETE FROM msg_areas WHERE id = ?1", [general])?;
        let readded = messages::ensure_area(tx, "GENERAL")?;
        assert_eq!(qwk::conference_for(tx, ada, readded)?, 3);
        assert_eq!(qwk::area_for(tx, ada, 1)?, None);
        assert_eq!(qwk::area_for(tx, ada, 2)?, Some(replies));
        Ok(())
    })?;
    Ok(())
}

#[test]
fn native_attachment_follows_message_move_and_is_deleted_with_it() -> TestResult {
    let (dir, db) = open()?;
    let data = msg("Author", "Recipient", "Attached file");
    let attachment = messages::Attachment {
        filename: "example.bin".into(),
        content: vec![0, 13, 10, 255],
        modified: Some(1_700_000_000),
    };
    let (from, to, source, target) = db.write(|tx| {
        let from = messages::ensure_area(tx, "original")?;
        let to = messages::ensure_area(tx, "destination")?;
        let source = messages::append(tx, from, &data)?;
        messages::add_attachment(tx, source.id, &attachment)?;
        let target = messages::append(tx, to, &data)?;
        messages::move_attachment(tx, source.id, target.id)?;
        assert!(messages::kill(tx, from, source.number)?);
        Ok((from, to, source, target))
    })?;
    drop(db);
    let db = Database::open(dir.path().join("max.db"))?;
    db.read(|conn| {
        assert!(messages::by_uid(conn, from, source.uid)?.is_none());
        assert_eq!(messages::attachment(conn, target.id)?, Some(attachment));
        Ok(())
    })?;
    assert!(db.write(|tx| messages::kill(tx, to, target.number))?);
    assert!(
        db.read(|conn| messages::attachment(conn, target.id))?
            .is_none()
    );
    Ok(())
}

#[test]
fn attribute_bits_match_msgapi() {
    let expected = [
        (Attributes::PRIVATE, 0x1),
        (Attributes::CRASH, 0x2),
        (Attributes::RECEIVED, 0x4),
        (Attributes::SENT, 0x8),
        (Attributes::FILE_ATTACH, 0x10),
        (Attributes::IN_TRANSIT, 0x20),
        (Attributes::ORPHAN, 0x40),
        (Attributes::KILL_SENT, 0x80),
        (Attributes::LOCAL, 0x100),
        (Attributes::HOLD, 0x200),
        (Attributes::RESERVED_0400, 0x400),
        (Attributes::FILE_REQUEST, 0x800),
        (Attributes::RECEIPT_REQUEST, 0x1000),
        (Attributes::IS_RECEIPT, 0x2000),
        (Attributes::AUDIT_REQUEST, 0x4000),
        (Attributes::FILE_UPDATE_REQUEST, 0x8000),
        (Attributes::SCANNED, 0x1_0000),
        (Attributes::UID_VALID, 0x2_0000),
    ];
    for (attr, bits) in expected {
        assert_eq!(attr.bits(), bits);
    }
    let mixed = Attributes::PRIVATE | Attributes::LOCAL | Attributes(0x8000_0000);
    assert!(mixed.contains(Attributes::PRIVATE | Attributes::LOCAL));
    assert!(!mixed.contains(Attributes::PRIVATE | Attributes::SENT));
    assert!(mixed.intersects(Attributes::SENT | Attributes::LOCAL));
    assert_eq!(mixed.without(Attributes::PRIVATE).bits(), 0x8000_0100);
}

#[test]
fn append_and_read_round_trip() -> TestResult {
    let (_dir, db) = open()?;
    let area = db.write(|tx| messages::create_area(tx, "FIDO.TEST"))?;
    assert!(matches!(
        db.write(|tx| messages::create_area(tx, "fido.test")),
        Err(Error::Conflict { .. })
    ));
    assert_eq!(db.write(|tx| messages::ensure_area(tx, "Fido.Test"))?, area);

    let data = MessageData {
        from_name: "Kim Sysop".into(),
        author_id: None,
        to_name: "All".into(),
        subject: "Hello".into(),
        orig: Some(FtnAddress::parse("1:234/56.7")?),
        dest: Some(FtnAddress::parse("2:345/6")?),
        written_at: Some(date(2024, 6, 19).at(15, 22, 45, 0)),
        arrived_at: Some(date(2024, 6, 19).at(16, 0, 0, 0)),
        utc_offset_minutes: Some(-300),
        // Unknown high bits survive.
        attributes: Attributes::LOCAL | Attributes::UID_VALID | Attributes(0x8000_0000),
        reply_to_uid: Some(9),
        replies: vec![11, 12],
        body: "Line one\rLine two\r".into(),
        kludges: vec!["MSGID: 1:234/56.7 12345678".into(), "CHRS: CP437 2".into()],
        seen_by: vec!["234/56 345/6".into()],
        path: vec!["234/56".into()],
        charset: Some("CP437".into()),
        fts_date: Some("19 Jun 24  15:22:45".into()),
    };
    let key = db.write(|tx| messages::append(tx, area, &data))?;
    assert_eq!((key.number, key.uid), (1, 1));

    let by_number = db
        .read(|c| messages::by_number(c, area, 1))?
        .ok_or("missing")?;
    assert_eq!(by_number.data, data);
    let by_uid = db
        .read(|c| messages::by_uid(c, area, 1))?
        .ok_or("missing")?;
    assert_eq!(by_uid, by_number);

    db.write(|tx| messages::add_reply(tx, area, 1, 13))?;
    db.write(|tx| messages::set_attributes(tx, area, 1, Attributes::SENT))?;
    let changed = db
        .read(|c| messages::by_uid(c, area, 1))?
        .ok_or("missing")?;
    assert_eq!(changed.data.replies, [11, 12, 13]);
    assert_eq!(changed.data.attributes, Attributes::SENT);

    let mut edited = changed.data.clone();
    edited.subject = "Edited".into();
    edited.replies = vec![14];
    db.write(|tx| messages::update(tx, area, 1, &edited))?;
    assert_eq!(
        db.read(|c| messages::by_uid(c, area, 1))?
            .ok_or("missing")?
            .data,
        edited
    );
    assert!(matches!(
        db.write(|tx| messages::update(tx, area, 99, &edited)),
        Err(Error::NotFound(_))
    ));
    Ok(())
}

#[test]
fn next_and_prev_apply_filters() -> TestResult {
    let (_dir, db) = open()?;
    let area = db.write(|tx| messages::create_area(tx, "MUFFIN"))?;
    db.write(|tx| {
        messages::append(tx, area, &msg("Ann", "All", "1"))?;
        let mut private = msg("Bob", "Cy", "2");
        private.attributes = Attributes::PRIVATE;
        messages::append(tx, area, &private)?;
        messages::append(tx, area, &msg("Cy", "ann", "3"))?;
        let mut sent = msg("Ann", "Bob", "4");
        sent.attributes = Attributes::SENT;
        messages::append(tx, area, &sent)?;
        Ok(())
    })?;
    let subjects = |filter: &Filter, forward: bool| -> imp_store::Result<Vec<String>> {
        db.read(|c| {
            let mut out = Vec::new();
            let mut at = if forward { 0 } else { u32::MAX };
            loop {
                let found = if forward {
                    messages::next(c, area, at, filter)?
                } else {
                    messages::prev(c, area, at, filter)?
                };
                let Some(m) = found else { break };
                at = m.number;
                out.push(m.data.subject);
            }
            Ok(out)
        })
    };
    assert_eq!(subjects(&Filter::default(), true)?, ["1", "2", "3", "4"]);
    assert_eq!(subjects(&Filter::default(), false)?, ["4", "3", "2", "1"]);
    let to_ann = Filter {
        to: Some("ANN".into()),
        ..Filter::default()
    };
    assert_eq!(subjects(&to_ann, true)?, ["3"]);
    let from_ann = Filter {
        from: Some("ann".into()),
        none_of: Attributes::SENT,
        ..Filter::default()
    };
    assert_eq!(subjects(&from_ann, true)?, ["1"]);
    for (viewer, expected) in [
        ("Ann", vec!["1", "3", "4"]),
        ("cy", vec!["1", "2", "3", "4"]),
    ] {
        let filter = Filter {
            visible_to: Some(viewer.into()),
            ..Filter::default()
        };
        assert_eq!(subjects(&filter, true)?, expected, "viewer {viewer}");
    }
    let sent_only = Filter {
        all_of: Attributes::SENT,
        ..Filter::default()
    };
    assert_eq!(subjects(&sent_only, false)?, ["4"]);
    Ok(())
}

#[test]
fn kill_and_renumber_keep_uids_and_pointers() -> TestResult {
    let (_dir, db) = open()?;
    let user = add_user(&db, "Reader")?;
    let area = db.write(|tx| messages::create_area(tx, "LOCAL"))?;
    db.write(|tx| {
        for n in 1..=5 {
            messages::append(tx, area, &msg("A", "B", &n.to_string()))?;
        }
        messages::mark_read(tx, user, area, 4)
    })?;

    assert!(db.write(|tx| messages::kill(tx, area, 2))?);
    assert!(!db.write(|tx| messages::kill(tx, area, 2))?);
    assert!(db.write(|tx| messages::kill(tx, area, 3))?);
    assert_eq!(db.read(|c| messages::count(c, area))?, 3);
    assert_eq!(db.read(|c| messages::highest_number(c, area))?, 5);

    assert_eq!(db.write(|tx| messages::renumber(tx, area))?, 3);
    let listed: Vec<(u32, u32, String)> = db.read(|c| {
        let mut out = Vec::new();
        let mut at = 0;
        while let Some(m) = messages::next(c, area, at, &Filter::default())? {
            at = m.number;
            out.push((m.number, m.uid, m.data.subject));
        }
        Ok(out)
    })?;
    assert_eq!(
        listed,
        [(1, 1, "1".into()), (2, 4, "4".into()), (3, 5, "5".into())]
    );

    // The pointer is a uid, so it still means "read through subject 4".
    let pointers = db.read(|c| messages::last_read(c, user, area))?;
    assert_eq!(pointers.last_read_uid, 4);
    assert_eq!(
        db.read(|c| messages::first_number_after_uid(c, area, pointers.last_read_uid))?,
        Some(3)
    );

    // New messages continue the uid sequence and take the next number.
    let key = db.write(|tx| messages::append(tx, area, &msg("A", "B", "6")))?;
    assert_eq!((key.number, key.uid), (4, 6));
    Ok(())
}

#[test]
fn imported_uids_high_water_and_pointers() -> TestResult {
    let (_dir, db) = open()?;
    let user = add_user(&db, "Reader")?;
    let area = db.write(|tx| messages::create_area(tx, "ECHO"))?;

    let key = db.write(|tx| messages::append_with_uid(tx, area, 100, &msg("A", "B", "x")))?;
    assert_eq!((key.number, key.uid), (1, 100));
    assert!(matches!(
        db.write(|tx| messages::append_with_uid(tx, area, 50, &msg("A", "B", "y"))),
        Err(Error::Invalid { .. })
    ));
    assert_eq!(
        db.write(|tx| messages::append(tx, area, &msg("A", "B", "z")))?
            .uid,
        101
    );

    assert_eq!(db.read(|c| messages::high_water(c, area))?, 0);
    db.write(|tx| messages::set_high_water(tx, area, 100))?;
    assert_eq!(db.read(|c| messages::high_water(c, area))?, 100);

    assert_eq!(
        db.read(|c| messages::last_read(c, user, area))?,
        LastRead::default()
    );
    db.write(|tx| messages::mark_read(tx, user, area, 101))?;
    db.write(|tx| messages::mark_read(tx, user, area, 100))?;
    assert_eq!(
        db.read(|c| messages::last_read(c, user, area))?,
        LastRead {
            last_read_uid: 100,
            high_read_uid: 101
        }
    );
    let exact = LastRead {
        last_read_uid: 7,
        high_read_uid: 7,
    };
    db.write(|tx| messages::set_last_read(tx, user, area, exact))?;
    assert_eq!(db.read(|c| messages::last_read(c, user, area))?, exact);
    Ok(())
}

#[test]
fn tagged_areas_and_cascades() -> TestResult {
    let (_dir, db) = open()?;
    let user = add_user(&db, "Tagger")?;
    let (a, b) = db.write(|tx| {
        Ok((
            messages::create_area(tx, "B.AREA")?,
            messages::create_area(tx, "A.AREA")?,
        ))
    })?;
    db.write(|tx| {
        messages::tag_area(tx, user, a)?;
        messages::tag_area(tx, user, b)?;
        messages::tag_area(tx, user, b)?;
        messages::append(tx, a, &msg("A", "B", "x"))?;
        messages::mark_read(tx, user, a, 1)
    })?;
    let tags = |db: &Database| -> imp_store::Result<Vec<String>> {
        Ok(db
            .read(|c| messages::tagged_areas(c, user))?
            .into_iter()
            .map(|area| area.tag)
            .collect())
    };
    assert_eq!(tags(&db)?, ["A.AREA", "B.AREA"]);
    assert!(db.write(|tx| messages::untag_area(tx, user, b))?);
    assert_eq!(tags(&db)?, ["B.AREA"]);

    db.write(|tx| messages::delete_area(tx, a))?;
    assert_eq!(tags(&db)?, Vec::<String>::new());
    assert_eq!(
        db.read(|c| messages::last_read(c, user, a))?,
        LastRead::default()
    );
    let names: Vec<String> = db
        .read(messages::list_areas)?
        .into_iter()
        .map(|area| area.tag)
        .collect();
    assert_eq!(names, ["A.AREA"]);
    Ok(())
}

/// Acceptance: read-next in a 100k-message area takes under 1 ms.
#[test]
fn read_next_in_100k_area_is_under_a_millisecond() -> TestResult {
    const MESSAGES: u32 = 100_000;
    const READS: u32 = 2_000;
    let (_dir, db) = open()?;
    let area = db.write(|tx| {
        let area = messages::create_area(tx, "BIG")?;
        tx.execute(
            "INSERT INTO messages (area_id, number, uid, from_name, to_name, subject, body)
             WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < ?2)
             SELECT ?1, x, x, 'Sender', 'All', 'Subject ' || x, 'Body of message ' || x
             FROM n",
            imp_store::rusqlite::params![area, MESSAGES],
        )?;
        Ok(area)
    })?;
    assert_eq!(db.read(|c| messages::count(c, area))?, MESSAGES);

    let elapsed = db.read(|c| {
        // Warm the statement cache and page cache.
        messages::next(c, area, 0, &Filter::default())?;
        let start = Instant::now();
        let stride = MESSAGES / READS;
        for i in 0..READS {
            let found = messages::next(c, area, i * stride + 7, &Filter::default())?;
            assert_eq!(found.map(|m| m.number), Some(i * stride + 8));
        }
        Ok(start.elapsed())
    })?;
    let per_read = elapsed / READS;
    assert!(
        per_read < Duration::from_millis(1),
        "read-next took {per_read:?} on average"
    );
    Ok(())
}

#[test]
fn raise_next_uid_reserves_uids_but_never_lowers() -> TestResult {
    let (_dir, db) = open()?;
    let area = db.write(|tx| messages::create_area(tx, "SQUISH"))?;
    db.write(|tx| messages::append_with_uid(tx, area, 4, &msg("A", "B", "one")))?;
    db.write(|tx| messages::raise_next_uid(tx, area, 10))?;
    db.write(|tx| messages::raise_next_uid(tx, area, 7))?;
    let key = db.write(|tx| messages::append(tx, area, &msg("A", "B", "two")))?;
    assert_eq!((key.number, key.uid), (2, 10));
    assert!(matches!(
        db.write(|tx| messages::raise_next_uid(tx, area + 1, 1)),
        Err(Error::NotFound(_))
    ));
    Ok(())
}
