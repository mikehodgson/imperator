//! End-to-end tests for `impctl config check` output and exit status.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

fn config_check(path: &Path) -> Result<(Output, String), Box<dyn Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_impctl"))
        .args(["config", "check"])
        .arg(path)
        .output()?;
    let stdout = String::from_utf8(output.stdout.clone())?;
    Ok((output, stdout))
}

#[test]
fn fixture_system_passes() -> TestResult {
    let (output, stdout) = config_check(&fixture_root())?;
    assert_eq!(output.status.code(), Some(0), "{stdout}");
    assert!(stdout.contains("Menus           9 with"), "{stdout}");
    assert!(
        stdout.contains("ignored: obsolete keyword ignored: Video"),
        "{stdout}"
    );
    assert!(stdout.contains("OK: 0 error(s), 0 warning(s)"), "{stdout}");
    assert!(stdout.contains("ignored Maximus feature(s)"), "{stdout}");
    assert!(!stdout.contains("ignored v3 feature(s)"), "{stdout}");
    Ok(())
}

#[test]
fn config_check_uses_default_or_selected_system() -> TestResult {
    let directory = tempfile::tempdir()?;
    for (name, contents) in [
        ("data", "System Section\nEnd System Section\n"),
        (
            "other",
            "System Section\n Frobnicate yes\nEnd System Section\n",
        ),
    ] {
        std::fs::create_dir(directory.path().join(name))?;
        std::fs::write(directory.path().join(name).join("max.ctl"), contents)?;
    }
    let default = Command::new(env!("CARGO_BIN_EXE_impctl"))
        .current_dir(directory.path())
        .args(["config", "check"])
        .output()?;
    assert!(default.status.success(), "{default:?}");
    assert!(String::from_utf8_lossy(&default.stdout).contains("0 warning(s)"));

    let selected = Command::new(env!("CARGO_BIN_EXE_impctl"))
        .current_dir(directory.path())
        .args(["--system", "other", "config", "check"])
        .output()?;
    assert!(selected.status.success(), "{selected:?}");
    assert!(String::from_utf8_lossy(&selected.stdout).contains("1 warning(s)"));
    Ok(())
}

#[test]
fn warnings_alone_exit_zero() -> TestResult {
    let directory = tempfile::tempdir()?;
    let entry = directory.path().join("max.ctl");
    std::fs::write(
        &entry,
        "System Section\n  Frobnicate yes\nEnd System Section\n",
    )?;
    let (output, stdout) = config_check(&entry)?;
    assert_eq!(output.status.code(), Some(0), "{stdout}");
    assert!(stdout.contains("warning: unknown keyword"), "{stdout}");
    assert!(stdout.contains("OK: 0 error(s), 1 warning(s)"), "{stdout}");
    Ok(())
}

#[test]
fn errors_exit_non_zero() -> TestResult {
    let directory = tempfile::tempdir()?;
    std::fs::write(
        directory.path().join("max.ctl"),
        "Include Missing.Ctl\nSystem Section\nEnd System Section\n",
    )?;
    let (output, stdout) = config_check(directory.path())?;
    assert_eq!(output.status.code(), Some(1), "{stdout}");
    assert!(stdout.contains("FAILED: 1 error(s)"), "{stdout}");
    Ok(())
}
