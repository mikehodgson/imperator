#![allow(clippy::unwrap_used)]
//! Users: field mapping, logins with Maximus passwords, and name/alias clashes.

mod common;

use std::fs;

use imp_store::users::{self, ListOptions};

const RECORD: usize = 460;

fn put_str(record: &mut [u8], offset: usize, len: usize, value: &str) {
    record[offset..offset + len].fill(0);
    record[offset..offset + value.len()].copy_from_slice(value.as_bytes());
}

#[test]
fn imported_users_log_in_with_their_v3_passwords() {
    let (_temp, system) = common::lab_system();
    let (report, db, _out) = common::import(&system);
    assert_eq!(report.users.read, 2);
    assert_eq!(report.users.imported, 2);

    for name in ["Cora Bradley", "new sysop"] {
        let user = users::authenticate(&db, name, "LAB").unwrap();
        assert!(user.is_some(), "{name} cannot log in");
    }
    assert!(
        users::authenticate(&db, "Cora Bradley", "wrong")
            .unwrap()
            .is_none()
    );

    let cora = db
        .read(|conn| users::find_by_name(conn, "Cora Bradley"))
        .unwrap()
        .unwrap();
    assert_eq!(cora.priv_level, 100);
    assert_eq!(cora.lastread_slot, Some(1));
    // The legacy hash was upgraded by the successful login.
    assert!(!cora.password.is_legacy());
}

#[test]
fn synthetic_users_map_every_field_kind() {
    let (_temp, system) = common::lab_system();
    fs::copy(
        common::fixtures().join("synthetic/users/USER.BBS"),
        system.join("USER.BBS"),
    )
    .unwrap();
    fs::copy(
        common::fixtures().join("synthetic/users/USER.IDX"),
        system.join("USER.IDX"),
    )
    .unwrap();
    let (report, db, _out) = common::import(&system);
    assert_eq!(report.users.read, 5);
    assert_eq!(report.users.imported, 5);
    assert_eq!(report.users.deleted, 1);

    // Plaintext passwords are hashed at import with their stored case.
    assert!(
        users::authenticate(&db, "Ally", "wonderland")
            .unwrap()
            .is_some()
    );
    assert!(
        users::authenticate(&db, "Ally", "WONDERLAND")
            .unwrap()
            .is_none()
    );
    assert!(
        users::authenticate(&db, "Sysop", "secret")
            .unwrap()
            .is_some()
    );
    assert!(users::authenticate(&db, "Çaça", "grüße").unwrap().is_some());
    // Deleted users are imported, soft-deleted, and cannot log in.
    let gone = db
        .read(|conn| users::find_by_name(conn, "Deleted Person"))
        .unwrap()
        .unwrap();
    assert!(gone.is_deleted());
    assert!(
        users::authenticate(&db, "Gone", "secret")
            .unwrap()
            .is_none()
    );

    let long = db
        .read(|conn| users::find_by_name(conn, &"A".repeat(35)))
        .unwrap()
        .unwrap();
    assert_eq!(long.priv_level, 65535);
    assert_eq!(long.alias.as_deref(), Some("B".repeat(20).as_str()));
}

#[test]
fn legacy_archiver_preferences_are_translated_on_import() {
    let (_temp, system) = common::lab_system();
    let source = common::fixtures().join("synthetic/users/USER.BBS");
    fs::copy(&source, system.join("USER.BBS")).unwrap();
    fs::copy(
        common::fixtures().join("synthetic/users/USER.IDX"),
        system.join("USER.IDX"),
    )
    .unwrap();
    let mut data = fs::read(system.join("USER.BBS")).unwrap();
    data[234] = 1;
    data[RECORD + 234] = 2;
    data[2 * RECORD + 234] = 0;
    fs::write(system.join("USER.BBS"), data).unwrap();

    let (_report, db, _out) = common::import(&system);
    for (name, expected) in [
        ("Sysop Mike", Some(0)),
        ("Alice Example", Some(1)),
        ("Deleted Person", None),
    ] {
        let user = db
            .read(|conn| users::find_by_name(conn, name))
            .unwrap()
            .unwrap();
        assert_eq!(user.settings.archiver, expected, "{name}");
    }
}

#[test]
fn duplicate_names_and_aliases_are_reported_not_dropped() {
    let (_temp, system) = common::lab_system();
    let mut data = fs::read(system.join("USER.BBS")).unwrap();
    let cora = data[RECORD..2 * RECORD].to_vec();
    // Record 2: a second "Cora Bradley" sharing her last-read slot.
    data.extend_from_slice(&cora);
    // Record 3: a new user whose alias is Cora's name.
    let mut other = cora;
    put_str(&mut other, 0, 36, "Other Person");
    put_str(&mut other, 72, 21, "Cora Bradley");
    other[108..110].copy_from_slice(&7u16.to_le_bytes());
    data.extend_from_slice(&other);
    fs::write(system.join("USER.BBS"), &data).unwrap();

    let (report, db, _out) = common::import(&system);
    assert_eq!(report.users.read, 4);
    assert_eq!(report.users.imported, 4);
    assert_eq!(report.users.renamed, 2);
    assert_eq!(report.users.skipped, 0);

    let all = db
        .read(|conn| {
            users::list(
                conn,
                ListOptions {
                    include_deleted: true,
                    ..ListOptions::default()
                },
            )
        })
        .unwrap();
    let names: Vec<_> = all.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "New Sysop",
            "Cora Bradley",
            "Cora Bradley (v3 #2)",
            "Other Person"
        ]
    );
    let other = &all[3];
    assert_eq!(other.alias, None);
    assert_eq!(other.lastread_slot, Some(7));
    // The second Cora's slot clashes, so her last-read pointers are not imported.
    assert_eq!(all[2].lastread_slot, None);

    let warnings: Vec<_> = report.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("imported as `Cora Bradley (v3 #2)`"))
    );
    assert!(warnings.iter().any(|w| w.contains("alias `Cora Bradley`")));
    assert!(warnings.iter().any(|w| w.contains("last-read slot 1")));
}

#[test]
fn a_truncated_user_file_reports_the_partial_record() {
    let (_temp, system) = common::lab_system();
    fs::copy(
        common::fixtures().join("synthetic/users-truncated/USER.BBS"),
        system.join("USER.BBS"),
    )
    .unwrap();
    fs::remove_file(system.join("USER.IDX")).unwrap();
    let (report, _db, _out) = common::import(&system);
    assert_eq!(report.users.imported, 2);
    assert_eq!(report.users.skipped, 1);
    assert_eq!(report.skipped.len(), 1);
}
