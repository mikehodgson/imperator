#![allow(clippy::unwrap_used)]
//! The importer framework: target selection, dry runs, `--force`, and the read-only Maximus tree.

mod common;

use imp_import::{Options, Progress, run};
use imp_store::Database;

fn options(system: &std::path::Path) -> Options {
    Options {
        system: system.to_path_buf(),
        ..Options::default()
    }
}

#[test]
fn imports_into_the_configured_database_and_leaves_the_v3_tree_unchanged() {
    let (_temp, system) = common::lab_system();
    let before = common::tree_hashes(&system);
    let report = run(&options(&system), &mut |_| {}).unwrap();

    let target = system.join("Imperator.db");
    // Compared canonically: on Windows the temporary directory may be reported in its 8.3 form.
    let reported = std::path::PathBuf::from(report.database.as_deref().unwrap());
    assert_eq!(
        reported.canonicalize().unwrap(),
        target.canonicalize().unwrap()
    );
    let mut after = common::tree_hashes(&system);
    after.retain(|path, _| !path.starts_with("Imperator.db"));
    assert_eq!(before, after, "the v3 tree changed");
    assert!(!system.join("Imperator.db.importing").exists());

    let db = Database::open(&target).unwrap();
    let source = db
        .read(|conn| imp_store::meta::get(conn, "imported_from"))
        .unwrap();
    assert_eq!(source.as_deref(), Some("Maximus v3"));
}

#[test]
fn a_dry_run_writes_nothing() {
    let (temp, system) = common::lab_system();
    let before = common::tree_hashes(temp.path());
    let report = run(
        &Options {
            dry_run: true,
            ..options(&system)
        },
        &mut |_| {},
    )
    .unwrap();
    assert!(report.dry_run);
    assert_eq!(report.database, None);
    assert_eq!(report.users.imported, 2);
    assert_eq!(before, common::tree_hashes(temp.path()));
}

#[test]
fn an_existing_database_is_kept_unless_forced() {
    let (temp, system) = common::lab_system();
    let target = temp.path().join("v4.db");
    std::fs::write(&target, b"keep me").unwrap();
    let opts = Options {
        database: Some(target.clone()),
        ..options(&system)
    };
    let error = run(&opts, &mut |_| {}).unwrap_err();
    assert!(error.to_string().contains("--force"), "{error}");
    assert_eq!(std::fs::read(&target).unwrap(), b"keep me");

    run(
        &Options {
            force: true,
            ..opts
        },
        &mut |_| {},
    )
    .unwrap();
    let db = Database::open(&target).unwrap();
    assert_eq!(
        db.read(|conn| imp_store::users::count(conn, true)).unwrap(),
        2
    );
}

#[test]
fn refuses_to_write_over_a_v3_file() {
    let (_temp, system) = common::lab_system();
    let error = run(
        &Options {
            database: Some(system.join("USER.BBS")),
            force: true,
            ..options(&system)
        },
        &mut |_| {},
    )
    .unwrap_err();
    assert!(error.to_string().contains("Maximus file"), "{error}");
}

#[test]
fn reports_progress_for_every_step() {
    let (_temp, system) = common::lab_system();
    let mut steps = Vec::new();
    run(
        &Options {
            dry_run: true,
            ..options(&system)
        },
        &mut |event| {
            if let Progress::Step {
                number,
                total,
                name,
            } = event
            {
                steps.push((number, total, name.to_owned()));
            }
        },
    )
    .unwrap();
    assert_ne!(steps.len(), 0);
    let total = steps[0].1;
    assert_eq!(steps.len(), total);
    assert!(steps.iter().enumerate().all(|(i, s)| s.0 == i + 1));
}

#[test]
fn the_report_renders_as_text_and_json() {
    let (_temp, system) = common::lab_system();
    let report = run(
        &Options {
            dry_run: true,
            ..options(&system)
        },
        &mut |_| {},
    )
    .unwrap();
    let text = report.to_string();
    assert!(text.contains("dry run: nothing written"), "{text}");
    assert!(text.contains("Users: 2 read, 2 imported"), "{text}");
    let json: serde_json::Value = serde_json::from_str(&report.to_json().unwrap()).unwrap();
    assert_eq!(json["users"]["imported"], 2);
    assert_eq!(json["dry_run"], true);
}

#[test]
fn a_missing_system_is_an_error() {
    let temp = tempfile::tempdir().unwrap();
    assert!(run(&options(temp.path()), &mut |_| {}).is_err());
}
