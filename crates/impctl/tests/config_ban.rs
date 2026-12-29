//! End-to-end tests for offline IP-ban configuration edits.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::{Command, Output};

fn run(system: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_impctl"))
        .arg("--system")
        .arg(system)
        .args(["config", "ban"])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn edits_ban_values_and_address_lists() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let entry = directory.path().join("max.ctl");
    let original = b"System Section\r\n    Ban Attempts 4 ; preserve this\r\nEnd System Section\r\nBan deny 10.0.0.0/8\r\n";
    std::fs::write(&entry, original)?;

    for (setting, value) in [
        ("rate", "20"),
        ("rate-window", "45s"),
        ("attempts", "8"),
        ("window", "30m"),
        ("duration", "2h"),
    ] {
        let output = run(directory.path(), &["set", setting, value]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let output = run(directory.path(), &["add", "deny", "192.0.2.0/24"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = run(directory.path(), &["add", "allow", "198.51.100.0/24"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = run(directory.path(), &["remove", "deny", "10.0.0.0/8"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let updated = std::fs::read(&entry)?;
    assert!(
        updated
            .windows(b"Ban Attempts 8 ; preserve this".len())
            .any(|line| line == b"Ban Attempts 8 ; preserve this")
    );
    assert!(
        !updated
            .windows(b"Ban deny 10.0.0.0/8".len())
            .any(|line| line == b"Ban deny 10.0.0.0/8")
    );
    assert!(
        updated
            .windows(b"Ban Deny 192.0.2.0/24".len())
            .any(|line| line == b"Ban Deny 192.0.2.0/24")
    );
    assert!(
        updated
            .windows(b"Ban Allow 198.51.100.0/24".len())
            .any(|line| line == b"Ban Allow 198.51.100.0/24")
    );

    let (config, _) = imp_config::SystemConfig::load(&entry)?;
    let settings = imp_config::MaxCtlSettings::parse(&config)?;
    assert_eq!(settings.v4.ban_rate, 20);
    assert_eq!(
        settings.v4.ban_rate_window,
        std::time::Duration::from_secs(45)
    );
    assert_eq!(settings.v4.ban_attempts, 8);
    assert_eq!(settings.v4.ban_window, std::time::Duration::from_mins(30));
    assert_eq!(settings.v4.ban_duration, std::time::Duration::from_hours(2));
    assert_eq!(settings.v4.ban_deny, ["192.0.2.0/24"]);
    assert_eq!(settings.v4.ban_allow, ["198.51.100.0/24"]);
    Ok(())
}

#[test]
fn invalid_values_do_not_modify_the_control_file() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let entry = directory.path().join("max.ctl");
    let original = b"System Section\nEnd System Section\n";
    std::fs::write(&entry, original)?;

    for args in [
        ["set", "attempts", "0"],
        ["set", "duration", "not-a-duration"],
        ["add", "deny", "not-an-address"],
    ] {
        let output = run(directory.path(), &args);
        assert!(!output.status.success());
        assert_eq!(std::fs::read(&entry)?, original);
    }
    Ok(())
}

#[test]
fn edits_settings_in_included_control_files() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let entry = directory.path().join("max.ctl");
    let included = directory.path().join("security.ctl");
    std::fs::write(
        &entry,
        b"Include security.ctl\nSystem Section\nEnd System Section\n",
    )?;
    std::fs::write(
        &included,
        b"; security settings\r\nBan Attempts 3 ; keep comment\r\nBan Deny 203.0.113.0/24 ; remove this\r\n",
    )?;

    let output = run(directory.path(), &["set", "attempts", "9"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = run(directory.path(), &["remove", "deny", "203.0.113.0/24"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read(&included)?,
        b"; security settings\r\nBan Attempts 9 ; keep comment\r\n; remove this\r\n"
    );
    assert_eq!(
        std::fs::read(&entry)?,
        b"Include security.ctl\nSystem Section\nEnd System Section\n"
    );
    Ok(())
}

#[test]
fn does_not_edit_ignored_sections_or_partially_remove_across_files()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let entry = directory.path().join("max.ctl");
    let first = directory.path().join("first.ctl");
    let second = directory.path().join("second.ctl");
    std::fs::write(
        &entry,
        b"Include first.ctl\nInclude second.ctl\nSystem Section\nEnd System Section\nSection ignored\n    Ban Attempts 99\nEnd Section\n",
    )?;
    let deny = b"Ban Deny 203.0.113.0/24\n";
    std::fs::write(&first, deny)?;
    std::fs::write(&second, deny)?;

    let output = run(directory.path(), &["set", "attempts", "7"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = run(directory.path(), &["remove", "deny", "203.0.113.0/24"]);
    assert!(!output.status.success());
    assert_eq!(std::fs::read(&first)?, deny);
    assert_eq!(std::fs::read(&second)?, deny);

    let (config, _) = imp_config::SystemConfig::load(&entry)?;
    let settings = imp_config::MaxCtlSettings::parse(&config)?;
    assert_eq!(settings.v4.ban_attempts, 7);
    assert!(
        std::fs::read(&entry)?
            .windows(b"Ban Attempts 99".len())
            .any(|line| line == b"Ban Attempts 99")
    );
    Ok(())
}
