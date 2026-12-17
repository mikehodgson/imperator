//! CLI-to-CLI transfers over redirected local binary streams.
#![allow(clippy::unwrap_used)]

use std::{fs, path::Path, process::Stdio, time::Duration};

use tokio::{
    io::{AsyncWriteExt as _, copy},
    process::Command,
    time::timeout,
};

#[tokio::test]
async fn local_console_transfers_binary_files_without_putting_logs_on_the_wire() {
    let root = tempfile::tempdir().unwrap();
    let data: Vec<_> = (0..=255).cycle().take(2048).collect();
    let payload = root.path().join("payload.bin");
    fs::write(&payload, &data).unwrap();
    for mode in ["xmodem-1k", "ymodem-g", "zmodem"] {
        let destination = root.path().join(mode);
        fs::create_dir(&destination).unwrap();
        exchange(mode, &payload, &destination).await;
        assert_eq!(fs::read(destination.join("payload.bin")).unwrap(), data);
    }
}

#[tokio::test]
async fn closed_local_peer_fails_without_publishing_a_file() {
    let target = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_imp-tools"))
        .args(["transfer", "--protocol", "zmodem", "receive"])
        .arg(target.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    drop(child.stdin.take().unwrap());
    let output = timeout(Duration::from_secs(5), child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Zmodem I/O: unexpected end of file"),
        "{stderr}"
    );
    assert_eq!(fs::read_dir(target.path()).unwrap().count(), 0);
}

async fn exchange(mode: &str, payload: &Path, destination: &Path) {
    let command = || {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_imp-tools"));
        cli.args(["transfer", "--protocol", mode])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        cli
    };
    let mut sender = command().arg("send").arg(payload).spawn().unwrap();
    let mut receiving = command();
    receiving.arg("receive").arg(destination);
    if mode.starts_with("xmodem") {
        receiving.args(["--name", "payload.bin"]);
    }
    let mut receiver = receiving.spawn().unwrap();
    let mut replies = receiver.stdout.take().unwrap();
    let mut request = sender.stdout.take().unwrap();
    let mut send_to = receiver.stdin.take().unwrap();
    let mut reply_to = sender.stdin.take().unwrap();
    let finished = async {
        let stream = async {
            copy(&mut request, &mut send_to).await?;
            send_to.shutdown().await
        };
        let feedback = async {
            copy(&mut replies, &mut reply_to).await?;
            reply_to.shutdown().await
        };
        tokio::join!(
            sender.wait_with_output(),
            receiver.wait_with_output(),
            stream,
            feedback
        )
    };
    let (source_status, destination_status, _, _) =
        timeout(Duration::from_secs(12), finished).await.unwrap();
    for child in [source_status.unwrap(), destination_status.unwrap()] {
        assert!(
            child.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&child.stderr)
        );
        assert!(String::from_utf8_lossy(&child.stderr).contains("local wire transfer ended"));
    }
}
