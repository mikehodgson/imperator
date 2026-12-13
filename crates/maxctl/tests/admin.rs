//! The `maxctl` commands use the live maxd admin endpoint.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::{Command, Output};

use maxd::Daemon;

fn run(system: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_maxctl"))
        .arg("--system")
        .arg(system)
        .args(args)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn status_nodes_broadcast_kick_reload_and_shutdown_work() {
    let system = tempfile::tempdir().unwrap();
    std::fs::write(
        system.path().join("max.ctl"),
        "System Section\n    Listen Telnet 127.0.0.1:0\nEnd System Section\n",
    )
    .unwrap();
    let mut daemon = Daemon::start(system.path()).await.unwrap();

    let status = run(system.path(), &["status"]);
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert!(stdout(&status).contains("0 of 32 nodes in use"));

    let nodes = run(system.path(), &["nodes"]);
    assert!(
        nodes.status.success(),
        "{}",
        String::from_utf8_lossy(&nodes.stderr)
    );
    assert!(stdout(&nodes).contains("No nodes are in use"));

    let broadcast = run(system.path(), &["broadcast", "Scheduled maintenance"]);
    assert!(
        broadcast.status.success(),
        "{}",
        String::from_utf8_lossy(&broadcast.stderr)
    );
    assert!(stdout(&broadcast).contains("broadcast sent to 0 session(s)"));

    let kick = run(system.path(), &["kick", "1"]);
    assert!(!kick.status.success());
    assert!(String::from_utf8_lossy(&kick.stderr).contains("node 1 is not active"));

    let reload = run(system.path(), &["reload"]);
    assert!(
        reload.status.success(),
        "{}",
        String::from_utf8_lossy(&reload.stderr)
    );
    assert!(stdout(&reload).contains("restart maxd"));

    let shutdown = run(
        system.path(),
        &["shutdown", "--message", "Maintenance", "--grace", "2"],
    );
    assert!(
        shutdown.status.success(),
        "{}",
        String::from_utf8_lossy(&shutdown.stderr)
    );
    assert!(stdout(&shutdown).contains("shutdown requested"));
    let request = daemon.wait_for_admin_shutdown().await.unwrap();
    assert_eq!(request.message, "Maintenance");
    assert_eq!(request.grace.as_secs(), 2);
    daemon.shutdown(&request.message, request.grace).await;
}
