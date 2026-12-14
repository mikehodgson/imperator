//! Loopback interoperability with independent lrzsz programs.

use std::{
    io,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant, UNIX_EPOCH},
};

use max_paths::SysPath;
use max_xfer::zmodem::{
    Error, ReceivedFile, SendFile, receive, receive_batch, receive_to_area, safe_name, send,
    send_bytes_with_receipt, send_with_receipts, stage_received_to_area,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, copy_bidirectional, join},
    net::{TcpListener, TcpStream},
    process::Command,
};

fn peer(name: &str) -> Command {
    let path = std::env::var_os("MAXIMUS_LRZSZ_DIR")
        .map_or_else(|| PathBuf::from(name), |dir| PathBuf::from(dir).join(name));
    let mut command = Command::new(path);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    command
}

#[tokio::test]
#[ignore = "requires independent lrzsz sz; see docs/v3-reference/zmodem.md"]
async fn zmodem_receives_from_lrzsz_with_resume_and_rejects_paths() {
    let directory = tempfile::tempdir().unwrap();
    let data: Vec<_> = (0..=255).cycle().take(32_768).collect();
    std::fs::write(directory.path().join("data.bin"), &data).unwrap();
    let nested = directory.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let upload = directory.path().join("upload");
    std::fs::create_dir(&upload).unwrap();
    let existing = upload.join("data.bin");
    std::fs::write(&existing, b"keep this").unwrap();
    let paths = SysPath::new(directory.path()).unwrap();

    for (cwd, name, valid) in [
        (directory.path(), "data.bin", true),
        (nested.as_path(), "../data.bin", false),
    ] {
        let mut child = peer("sz")
            .args(["-b", "-q", "-f", name])
            .current_dir(cwd)
            .spawn()
            .unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut writer = child.stdin.take().unwrap();
        let result = receive_to_area(
            &mut reader,
            &mut writer,
            &paths,
            "UPLOAD",
            data.len(),
            Duration::from_secs(10),
            Some(("data.bin", &data[..4096])),
        )
        .await;
        if valid {
            let file = result.unwrap();
            assert_eq!(file.name, "data.bin");
            assert_eq!(file.size, data.len() as u64);
            assert!(file.path().starts_with(upload.canonicalize().unwrap()));
            assert_eq!(std::fs::read(file.path()).unwrap(), data);
            let modified = std::fs::metadata(file.path())
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            assert_eq!(modified, u64::from(file.modified.unwrap()));
            assert!(child.wait().await.unwrap().success());
        } else {
            assert!(matches!(result, Err(Error::Metadata)), "{result:?}");
        }
        assert_eq!(std::fs::read(&existing).unwrap(), b"keep this");
        assert_eq!(std::fs::read_dir(&upload).unwrap().count(), 1);
    }
}

#[test]
fn zmodem_accepts_only_portable_upload_basenames() {
    for name in [
        "",
        "..",
        "../notes.txt",
        r"other\notes.txt",
        r"C:notes.txt",
        "/notes.txt",
        "notes.txt:stream",
        "notes.txt ",
        "notes.",
        "NUL.txt",
        "com1",
        "LPT\u{00b2}.txt",
        ".hidden",
        "two\rnames",
    ] {
        assert!(!safe_name(name), "accepted {name:?}");
    }
    assert!(safe_name("News 2026.zip"));
}

#[tokio::test]
#[allow(clippy::unwrap_used)]
async fn staged_upload_can_be_kept_for_quarantine() {
    let directory = tempfile::tempdir().unwrap();
    let upload = directory.path().join("uploads");
    std::fs::create_dir(&upload).unwrap();
    let paths = SysPath::new(directory.path()).unwrap();
    let staged = stage_received_to_area(
        ReceivedFile {
            name: "blocked.zip".into(),
            bytes: b"blocked payload".to_vec(),
            modified: None,
        },
        &paths,
        "uploads",
    )
    .await
    .unwrap();

    let quarantine = staged.quarantine();
    assert!(quarantine.starts_with(upload.canonicalize().unwrap()));
    assert_eq!(
        std::fs::read(quarantine.join("payload")).unwrap(),
        b"blocked payload"
    );
}

#[tokio::test]
async fn zmodem_cancel_discards_staging_and_keeps_following_session_bytes() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir(directory.path().join("uploads")).unwrap();
    let paths = SysPath::new(directory.path()).unwrap();
    let (mut client, server) = tokio::io::duplex(128);
    let (input, mut output) = tokio::io::split(server);
    let mut input = BufReader::new(input);
    let cancellation = async {
        client.write_all(&[0x18; 10]).await.unwrap();
        client.write_all(&[0x08; 10]).await.unwrap();
        client.write_all(b"menu").await.unwrap();
    };
    let (result, ()) = tokio::join!(
        receive_to_area(
            &mut input,
            &mut output,
            &paths,
            "uploads",
            4096,
            Duration::from_secs(5),
            None
        ),
        cancellation
    );
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(
        std::fs::read_dir(directory.path().join("uploads"))
            .unwrap()
            .count(),
        0
    );
    // At most the rest of the peer's cancellation sequence precedes the next command.
    while matches!(input.fill_buf().await.unwrap().first(), Some(0x18 | 0x08)) {
        input.consume(1);
    }
    let mut next = [0; 4];
    input.read_exact(&mut next).await.unwrap();
    assert_eq!(&next, b"menu");
}

#[tokio::test]
async fn zmodem_finishes_at_the_boundary_of_the_next_command() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("data.bin");
    let bytes: Vec<_> = (0..=255).collect();
    std::fs::write(&path, &bytes).unwrap();
    let (sender, receiver) = tokio::io::duplex(4096);
    let (reader, mut writer) = tokio::io::split(sender);
    let (rx, mut tx) = tokio::io::split(receiver);
    let limit = Duration::from_secs(5);
    let sending = async {
        send(
            &mut BufReader::new(reader),
            &mut writer,
            &[SendFile {
                path: &path,
                name: "data.bin",
            }],
            limit,
        )
        .await
        .unwrap();
        writer.write_all(b"next").await.unwrap();
    };
    let receiving = async {
        let mut rx = BufReader::new(rx);
        let file = receive(&mut rx, &mut tx, 256, limit, None).await.unwrap();
        assert_eq!(file.bytes, bytes);
        let mut next = [0; 4];
        rx.read_exact(&mut next).await.unwrap();
        assert_eq!(&next, b"next");
    };
    tokio::join!(sending, receiving);
}

#[tokio::test]
async fn zmodem_receipt_requires_all_bytes_of_a_single_file() {
    let bytes = b"offline packet data";
    let limit = Duration::from_secs(5);
    for resume in [None, Some(("TEST.QWK", &bytes[..8]))] {
        let (sender, receiver) = tokio::io::duplex(4096);
        let (reader, mut writer) = tokio::io::split(sender);
        let (rx, mut tx) = tokio::io::split(receiver);
        let mut reader = BufReader::new(reader);
        let mut rx = BufReader::new(rx);
        let (receipt, file) = tokio::join!(
            send_bytes_with_receipt(&mut reader, &mut writer, "TEST.QWK", bytes, limit),
            receive(&mut rx, &mut tx, bytes.len(), limit, resume),
        );
        assert_eq!(receipt.unwrap(), resume.is_none());
        assert_eq!(file.unwrap().bytes, bytes);
    }
}

#[tokio::test]
async fn zmodem_receive_batch_rejects_excess_files_or_total_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("payload.bin");
    std::fs::write(&path, b"data").unwrap();
    let files = ["one.bin", "two.bin"].map(|name| SendFile { path: &path, name });
    let limit = Duration::from_secs(5);
    for (max_files, max_bytes, expected) in [(1, 8, Error::FileCount), (2, 7, Error::Metadata)] {
        let (sender, receiver) = tokio::io::duplex(4096);
        let (input, mut output) = tokio::io::split(sender);
        let (read, mut write) = tokio::io::split(receiver);
        let mut input = BufReader::new(input);
        let mut read = BufReader::new(read);
        let (sent, result) = tokio::join!(
            send(&mut input, &mut output, &files, limit),
            receive_batch(&mut read, &mut write, max_files, max_bytes, limit),
        );
        assert!(matches!(sent, Err(Error::Cancelled)), "{sent:?}");
        assert_eq!(
            std::mem::discriminant(&result.unwrap_err()),
            std::mem::discriminant(&expected)
        );
    }
}

#[tokio::test]
async fn zmodem_batch_receipts_distinguish_skips_from_acknowledged_files() {
    use zmodem2::{Action, Event, Receiver};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("payload.bin");
    std::fs::write(&path, b"payload").unwrap();
    let files = ["skip1.bin", "keep.bin", "skip2.bin"].map(|name| SendFile { path: &path, name });
    let limit = Duration::from_secs(5);
    let (sender, receiver) = tokio::io::duplex(4096);
    let (reader, mut writer) = tokio::io::split(sender);
    let (rx, mut tx) = tokio::io::split(receiver);
    let receive_selectively = async {
        let mut receiver = Receiver::new().unwrap();
        receiver.set_manual_file_accept(true);
        let mut rx = BufReader::new(rx);
        let mut finished = false;
        loop {
            match receiver.poll() {
                Action::WriteWire(bytes) => {
                    let len = bytes.len();
                    tx.write_all(bytes).await.unwrap();
                    receiver.wire_written(len);
                }
                Action::Event(Event::FileStarted(info)) if info.name == b"keep.bin" => {
                    receiver.accept_file_at(0).unwrap();
                }
                Action::Event(Event::FileStarted(_)) => receiver.skip_file().unwrap(),
                Action::WriteFile(bytes) => {
                    let len = bytes.len();
                    receiver.file_written(len).unwrap();
                }
                Action::Event(Event::FileCompleted) => {}
                Action::Event(Event::SessionCompleted) => finished = true,
                Action::Idle if finished => {
                    let mut footer = [0; 4];
                    rx.read_exact(&mut footer).await.unwrap();
                    assert_eq!(&footer[2..], b"OO");
                    break;
                }
                Action::Idle => {
                    let bytes = rx.fill_buf().await.unwrap();
                    let used = receiver.submit_wire(bytes).unwrap();
                    assert_ne!(used, 0, "skip handshake stalled");
                    rx.consume(used);
                }
                action => panic!("unexpected skip action: {action:?}"),
            }
        }
    };
    let mut reader = BufReader::new(reader);
    let (receipts, ()) = tokio::time::timeout(limit, async {
        tokio::join!(
            send_with_receipts(&mut reader, &mut writer, &files, limit),
            receive_selectively,
        )
    })
    .await
    .unwrap();
    assert_eq!(receipts.unwrap(), [false, true, false]);
}

#[tokio::test]
#[ignore = "requires independent lrzsz rz; see docs/v3-reference/zmodem.md"]
async fn zmodem_sends_to_lrzsz_with_resume_and_loopback_throughput() {
    const SIZE: usize = 1024 * 1024;
    const PREFIX: usize = SIZE / 2;
    let input_dir = tempfile::tempdir().unwrap();
    let output_dir = tempfile::tempdir().unwrap();
    let path = input_dir.path().join("data.bin");
    let data = b"abcdefgh0123456789"
        .iter()
        .copied()
        .cycle()
        .take(SIZE)
        .collect::<Vec<_>>();
    std::fs::write(&path, &data).unwrap();
    std::fs::write(output_dir.path().join("data.bin"), &data[..PREFIX]).unwrap();

    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut child = peer("rz")
        .args(["-b", "-q", "-r"])
        .current_dir(output_dir.path())
        .spawn()
        .unwrap();
    let mut pipe = join(child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let sending = async {
        let (stream, _) = listener.accept().await?;
        stream.set_nodelay(true)?;
        let (reader, mut writer) = stream.into_split();
        send(
            &mut BufReader::new(reader),
            &mut writer,
            &[SendFile {
                path: &path,
                name: "data.bin",
            }],
            Duration::from_secs(15),
        )
        .await
        .map_err(io::Error::other)
    };
    let receiving = async {
        let mut stream = TcpStream::connect(address).await?;
        stream.set_nodelay(true)?;
        copy_bidirectional(&mut stream, &mut pipe).await
    };
    let started = Instant::now();
    let ((), (wire, _)) = tokio::time::timeout(Duration::from_secs(20), async {
        tokio::try_join!(sending, receiving)
    })
    .await
    .unwrap()
    .unwrap();
    assert!(child.wait().await.unwrap().success());
    assert_eq!(
        std::fs::read(output_dir.path().join("data.bin")).unwrap(),
        data
    );
    assert!(
        wire >= PREFIX as u64 && wire < SIZE as u64,
        "{wire} wire bytes; receiver did not resume"
    );
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "512 KiB over loopback took {:?}",
        started.elapsed()
    );
}
