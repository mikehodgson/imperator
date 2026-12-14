//! Loopback interoperability with independent lrzsz programs.

use std::{
    io,
    path::PathBuf,
    process::Stdio,
    time::{Duration, Instant},
};

use max_xfer::zmodem::{SendFile, send};
use tokio::{
    io::{BufReader, copy_bidirectional, join},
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
