//! Rebuild MECCA display variants through the CLI.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn mecca(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_imp-tools"))
        .current_dir(directory)
        .arg("mecca")
        .args(args)
        .output()
        .unwrap()
}

fn assert_success(result: &Output) {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn rebuilds_all_variants_from_either_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("Logo.mec"), b"ANSI logo\n").unwrap();
    fs::write(path.join("Logo.MER"), b"!|T0000RIP logo\n").unwrap();
    for source in ["Logo.mec", "Logo.MER"] {
        for output in ["Logo.bbs", "Logo.GBS", "Logo.rbs"] {
            fs::write(path.join(output), b"old logo").unwrap();
        }

        assert_success(&mecca(path, &[source]));

        for output in ["Logo.bbs", "Logo.GBS"] {
            assert_eq!(fs::read(path.join(output)).unwrap(), b"ANSI logo\r\n");
        }
        assert_eq!(
            fs::read(path.join("Logo.rbs")).unwrap(),
            b"!|T0000RIP logo\r\n"
        );
    }
}

#[test]
fn missing_companion_leaves_its_variants_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("Logo.mec"), b"ANSI logo").unwrap();
    fs::write(path.join("Logo.rbs"), b"Keep this RIP art").unwrap();
    fs::write(path.join("RIPOnly.mer"), b"!|T0000RIP art").unwrap();

    assert_success(&mecca(path, &["Logo.mec"]));
    assert_success(&mecca(path, &["RIPOnly.mer"]));

    for output in ["Logo.bbs", "Logo.gbs"] {
        assert_eq!(fs::read(path.join(output)).unwrap(), b"ANSI logo");
    }
    assert_eq!(
        fs::read(path.join("Logo.rbs")).unwrap(),
        b"Keep this RIP art"
    );
    assert_eq!(
        fs::read(path.join("RIPOnly.rbs")).unwrap(),
        b"!|T0000RIP art"
    );
    assert!(!path.join("RIPOnly.bbs").exists());
    assert!(!path.join("RIPOnly.gbs").exists());
}

#[test]
fn invalid_companion_fails_before_replacing_any_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("Logo.mec"), b"ANSI logo").unwrap();
    fs::write(path.join("Logo.mer"), b"[unterminated").unwrap();
    for output in ["Logo.bbs", "Logo.gbs", "Logo.rbs"] {
        fs::write(path.join(output), b"keep existing output").unwrap();
    }

    let result = mecca(path, &["Logo.mec"]);

    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("Logo.mer:1:"), "{stderr}");
    for output in ["Logo.bbs", "Logo.gbs", "Logo.rbs"] {
        assert_eq!(
            fs::read(path.join(output)).unwrap(),
            b"keep existing output"
        );
    }
}

#[test]
fn explicit_output_compiles_only_the_named_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("Logo.mec"), b"ANSI logo").unwrap();
    fs::write(path.join("Logo.mer"), b"[unterminated").unwrap();

    assert_success(&mecca(path, &["Logo.mec", "--output", "custom.gbs"]));

    assert_eq!(fs::read(path.join("custom.gbs")).unwrap(), b"ANSI logo");
    for output in ["Logo.bbs", "Logo.gbs", "Logo.rbs"] {
        assert!(!path.join(output).exists());
    }
}
