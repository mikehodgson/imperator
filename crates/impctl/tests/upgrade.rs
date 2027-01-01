//! Guided upgrades preserve the Maximus lab files and start a runnable Imperator system.
#![allow(clippy::unwrap_used)]

#[path = "../../imp-import/tests/common/mod.rs"]
mod common;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use imp_config::Transport;
use impd::Daemon;
use tokio::io::AsyncReadExt as _;
use tokio::net::TcpStream;

fn impctl() -> Command {
    Command::new(env!("CARGO_BIN_EXE_impctl"))
}

fn upgrade(system: &Path) -> Command {
    let mut command = impctl();
    command.args(["init", "--upgrade"]).arg(system).args([
        "--telnet",
        "127.0.0.1:0",
        "--rlogin",
        "off",
        "--ssh",
        "off",
    ]);
    command
}

fn success(output: &Output) -> String {
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    text.into_owned()
}

#[tokio::test]
async fn upgrade_dry_run_and_publish_preserve_the_dosbox_lab() {
    let (_temp, system) = common::lab_system();
    let entry = system.join("MAX.CTL");
    let intermediate = system.join("case-change.ctl");
    fs::rename(system.join("max.ctl"), &intermediate).unwrap();
    fs::rename(&intermediate, &entry).unwrap();
    let areas = system.join("msgarea.ctl");
    let text = fs::read_to_string(&areas).unwrap();
    fs::write(&areas, text.replace(r"Msg\Sdm", r"D:\Mail\Sdm")).unwrap();
    let before = common::tree_hashes(&system);
    let original = fs::read(&entry).unwrap();

    let implicit = impctl().arg("init").arg(&system).output().unwrap();
    assert!(!implicit.status.success());
    let error = String::from_utf8_lossy(&implicit.stderr);
    assert!(error.contains("new or empty directory"), "{error}");
    assert!(error.contains("--upgrade"), "{error}");
    assert_eq!(common::tree_hashes(&system), before);

    let run = |dry_run| {
        let mut command = upgrade(&system);
        command.args(["--path-remap", r"D:\Mail", "Msg"]);
        if dry_run {
            command.arg("--dry-run");
        }
        success(&command.output().unwrap())
    };
    let dry = run(true);
    assert!(dry.contains("Would back up"), "{dry}");
    assert!(dry.contains(r#"Path Remap "C:\Max\" ".""#), "{dry}");
    assert!(dry.contains(r#"Path Remap "D:\Mail" "Msg""#), "{dry}");
    assert!(dry.contains("Users: 2 read, 2 imported"), "{dry}");
    assert_eq!(common::tree_hashes(&system), before);

    let real = run(false);
    assert!(real.contains("Callers: 4 read, 4 imported"), "{real}");
    assert!(
        real.lines()
            .any(|line| line.contains("SDM") && line.contains("2/2 messages")),
        "{real}"
    );
    assert_eq!(fs::read(system.join("max.ctl.v3.bak")).unwrap(), original);
    assert!(fs::read(&entry).unwrap().starts_with(&original));
    let after = common::tree_hashes(&system);
    for (path, hash) in &before {
        if path != Path::new("MAX.CTL") {
            assert_eq!(after.get(path), Some(hash), "changed {}", path.display());
        }
    }
    assert_eq!(after.len(), before.len() + 2);
    success(
        &impctl()
            .args(["config", "check"])
            .arg(&system)
            .output()
            .unwrap(),
    );
    let again = upgrade(&system).output().unwrap();
    assert!(!again.status.success());
    assert_eq!(common::tree_hashes(&system), after);
    let daemon = Daemon::start(&system).await.unwrap();
    let mut caller = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut output = Vec::new();
        let mut chunk = [0; 512];
        while !String::from_utf8_lossy(&output).contains("What is your name") {
            let count = caller.read(&mut chunk).await.unwrap();
            assert_ne!(count, 0);
            output.extend_from_slice(&chunk[..count]);
        }
    })
    .await
    .unwrap();
    drop(caller);
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[test]
fn compiled_only_or_invalid_configs_are_not_modified() {
    let system = tempfile::tempdir().unwrap();
    fs::write(system.path().join("MAX.PRM"), b"compiled configuration").unwrap();
    let before = common::tree_hashes(system.path());
    let missing = upgrade(system.path()).output().unwrap();
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("restore the Maximus control sources")
    );
    assert_eq!(common::tree_hashes(system.path()), before);

    fs::write(
        system.path().join("max.ctl"),
        b"Access Sysop\n    Level bogus\nEnd Access\n",
    )
    .unwrap();
    let before = common::tree_hashes(system.path());
    let invalid = upgrade(system.path()).output().unwrap();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stdout).contains("FAILED: 1 error(s)"));
    assert_eq!(common::tree_hashes(system.path()), before);
}
