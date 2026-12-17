//! AreaFix administration against a real system configuration and database.
#![allow(clippy::unwrap_used)]

use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_maxctl"))
        .arg("--system")
        .arg(root)
        .arg("area-fix")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn import_is_visible_and_edits_survive_subsequent_loads() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    fs::write(
        root.join("max.ctl"),
        "System Section\n Path Database state/mail.db\nEnd System Section\n",
    )
    .unwrap();
    fs::write(
        root.join("squish.cfg"),
        "Address 2:244/2\nAreasBBS AREAS.BBS\n\
        EchoArea TEST echo 2:244/1\nPassword 2:244/1 Legacy01\n",
    )
    .unwrap();
    fs::write(
        root.join("AREAS.BBS"),
        "Test Station!Sysop\n$echo TEST 2:244/3\n",
    )
    .unwrap();
    let listed = run(root, &["list"]);
    assert!(listed.contains("TEST 2:244/1") && listed.contains("TEST 2:244/3"));
    assert!(listed.contains("robot-password=false packet-password=true"));
    assert!(!listed.contains("Legacy01"));
    run(root, &["subscribe", "2:244/1", "TEST", "--remove"]);
    run(
        root,
        &[
            "set",
            "2:244/4",
            "--groups",
            "INFO",
            "--flavour",
            "crash",
            "--auto-create",
            "true",
        ],
    );
    run(root, &["subscribe", "2:244/4", "test"]);
    run(root, &["remove", "2:244/3"]);
    let listed = run(root, &["list"]);
    assert!(listed.contains("TEST 2:244/4") && listed.contains("2:244/4 Crash groups=INFO"));
    assert!(!listed.contains("TEST 2:244/1") && !listed.contains("2:244/3"));
}

#[test]
#[ignore = "set MAXIMUS_TEST_SQUISH_CFG to the published legacy sample"]
fn imports_published_squish_sample_with_site_sidecars() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    fs::write(
        root.join("max.ctl"),
        "System Section\n Path Remap N:\\im legacy\nEnd System Section\n",
    )
    .unwrap();
    fs::copy(
        std::env::var_os("MAXIMUS_TEST_SQUISH_CFG").unwrap(),
        root.join("squish.cfg"),
    )
    .unwrap();
    fs::create_dir_all(root.join("legacy").join("system")).unwrap();
    fs::write(root.join("legacy").join("Route.Cfg"), "").unwrap();
    fs::write(
        root.join("legacy").join("system").join("Areas.BBS"),
        "Test Station!Sysop\n$echo WELCOME 1:103/706\n",
    )
    .unwrap();
    assert!(run(root, &["list"]).contains("WELCOME 1:103/706"));
}
