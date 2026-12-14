//! Loopback interoperability with independent lrzsz programs.

use std::{
    io,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

use max_xfer::zmodem::{Error, SendFile, receive, send};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader, copy_bidirectional, join},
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
        let result = receive(
            &mut reader,
            &mut writer,
            data.len(),
            Duration::from_secs(10),
            Some(("data.bin", &data[..4096])),
        )
        .await;
        if valid {
            let file = result.unwrap();
            assert_eq!(file.name, "data.bin");
            assert_eq!(file.bytes, data);
            assert!(file.modified.is_some());
            assert!(child.wait().await.unwrap().success());
        } else {
            assert!(matches!(result, Err(Error::Metadata)), "{result:?}");
        }
    }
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
