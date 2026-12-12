#![allow(clippy::unwrap_used)]
//! End to end: the `max-import` binary imports the full fixture system (the lab data
//! plus the synthetic bases and listing) and the invariant checker passes. Tampering with the
//! result is caught.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use tempfile::TempDir;

/// The lab system with the synthetic message areas and file listing added.
fn full_system() -> (TempDir, PathBuf) {
    let (temp, system) = common::lab_system();
    common::add_synthetic_message_areas(&system);
    common::copy_dir(
        &common::fixtures().join("synthetic/files"),
        &system.join("File/Max"),
    );
    (temp, system)
}

fn total(areas: &Value, field: &str) -> u64 {
    areas
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a[field].as_u64().unwrap())
        .sum()
}

#[test]
fn the_cli_imports_the_fixture_system_and_the_invariants_hold() {
    let (temp, system) = full_system();
    let before = common::tree_hashes(&system);
    let db = temp.path().join("v4.db");
    let json = temp.path().join("report.json");
    let output = Command::new(env!("CARGO_BIN_EXE_max-import"))
        .arg(&system)
        .args([Path::new("--db"), &db, Path::new("--report"), &json])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("Callers: 4 read, 4 imported"), "{stdout}");
    assert_eq!(before, common::tree_hashes(&system), "the v3 tree changed");

    let report: Value = serde_json::from_str(&fs::read_to_string(&json).unwrap()).unwrap();
    assert_eq!(report["invariant_failures"], json!([]));
    assert_eq!(report["users"]["imported"], 2);
    // Lab MUF 2 + Private 1 + SDM 2, synthetic SYN 5 + ECHO 3.
    assert_eq!(total(&report["message_areas"], "imported_messages"), 13);
    // Lab area 2: 1 file; synthetic area 3: 4 files and 2 comments.
    assert_eq!(total(&report["file_areas"], "imported_files"), 5);
    assert_eq!(total(&report["file_areas"], "comments"), 2);
    assert_eq!(report["callers"]["imported"], 4);
    assert_eq!(report["nodes"][0]["num_callers"], 4);
    assert!(db.is_file());
}

#[test]
fn the_checker_reports_tampering() {
    let (_temp, system) = full_system();
    let (report, db, _out) = common::import(&system);
    assert_eq!(report.invariant_failures, Vec::<String>::new());
    assert_eq!(
        max_import::verify(&db, &report).unwrap(),
        Vec::<String>::new()
    );

    db.write(|tx| {
        tx.execute_batch(
            "DELETE FROM callers WHERE id = (SELECT min(id) FROM callers);
             UPDATE messages SET reply_to_uid = 999 WHERE id = (SELECT min(id) FROM messages);
             UPDATE msg_areas SET high_water_uid = 999 WHERE tag = 'ECHO';",
        )?;
        Ok(())
    })
    .unwrap();
    let failures = max_import::verify(&db, &report).unwrap();
    assert_eq!(failures.len(), 3, "{failures:?}");
    assert_eq!(failures[0], "calls: database has 3, report says 4");
    assert!(failures[1].contains("replying to a uid"), "{failures:?}");
    assert!(failures[2].contains("high-water mark"), "{failures:?}");
}
