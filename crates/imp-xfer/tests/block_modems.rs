//! Block protocol loopback and independent lrzsz interoperability.
#![allow(clippy::unwrap_used)]

use std::{path::PathBuf, process::Stdio, time::Duration};

use imp_xfer::{
    xmodem::{self, Error, Mode},
    ymodem,
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _, duplex, split},
    process::Command,
    time::timeout,
};

const LIMIT: Duration = Duration::from_secs(10);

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
async fn xmodem_loopback_wraps_block_numbers_and_keeps_padding() {
    let data: Vec<_> = (0..=255).cycle().take(33_001).collect();
    for mode in [Mode::Checksum, Mode::Crc, Mode::OneK] {
        let (sender, receiver) = duplex(147);
        let (mut sx, mut send) = split(sender);
        let (mut rx, mut receive) = split(receiver);
        let mut source = data.as_slice();
        let mut sink = Vec::new();
        let padding = if mode == Mode::OneK { 1024 } else { 128 };
        let padded = data.len().next_multiple_of(padding);
        let (written, stored) = tokio::join!(
            xmodem::send(&mut sx, &mut send, &mut source, mode, LIMIT),
            xmodem::receive(&mut rx, &mut receive, &mut sink, mode, padded as u64, LIMIT),
        );
        assert_eq!(written.unwrap(), data.len() as u64);
        assert_eq!(stored.unwrap(), padded as u64);
        assert_eq!(&sink[..data.len()], data);
        assert!(sink[data.len()..].iter().all(|&byte| byte == 0x1a));
    }
}

#[tokio::test]
async fn xmodem_receiver_retries_a_bad_packet_and_deduplicates_before_abort() {
    let (mut peer, receiver) = duplex(256);
    let (mut rx, mut tx) = split(receiver);
    let mut sink = Vec::new();
    let exchange = async {
        assert_eq!(peer.read_u8().await.unwrap(), 0x15);
        let mut frame = vec![0; 132];
        frame[..4].copy_from_slice(&[1, 1, 254, 42]);
        peer.write_all(&frame).await.unwrap();
        assert_eq!(peer.read_u8().await.unwrap(), 0x15);
        frame[131] = 42;
        for _ in 0..2 {
            peer.write_all(&frame).await.unwrap();
            assert_eq!(peer.read_u8().await.unwrap(), 6);
        }
        peer.write_all(&[0x18, 0x18]).await.unwrap();
    };
    let (result, ()) = tokio::join!(
        xmodem::receive(&mut rx, &mut tx, &mut sink, Mode::Checksum, 256, LIMIT),
        exchange
    );
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(sink.len(), 128);
    assert_eq!(sink[0], 42);
}

#[tokio::test]
async fn xmodem_sender_times_out_and_notifies_the_waiting_peer() {
    let (sender, mut peer) = duplex(32);
    let (mut rx, mut tx) = split(sender);
    let result = xmodem::send(
        &mut rx,
        &mut tx,
        &mut &b"bytes"[..],
        Mode::OneK,
        Duration::from_millis(20),
    )
    .await;
    assert!(matches!(result, Err(Error::Timeout)));
    assert_eq!(peer.read_u8().await.unwrap(), 0x18);
    assert_eq!(peer.read_u8().await.unwrap(), 0x18);
}

#[tokio::test]
#[ignore = "requires independent lrzsz sx and rx"]
async fn xmodem_interoperates_with_lrzsz_in_both_directions() {
    let root = tempfile::tempdir().unwrap();
    let data: Vec<_> = (0..=255).cycle().take(4096).collect();
    std::fs::write(root.path().join("source.bin"), &data).unwrap();
    let mut sender = peer("sx")
        .args(["-q", "-k", "source.bin"])
        .current_dir(root.path())
        .spawn()
        .unwrap();
    let mut sink = Vec::new();
    xmodem::receive(
        &mut sender.stdout.take().unwrap(),
        &mut sender.stdin.take().unwrap(),
        &mut sink,
        Mode::Crc,
        4096,
        LIMIT,
    )
    .await
    .unwrap();
    assert!(
        timeout(LIMIT, sender.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    assert_eq!(sink, data);

    let mut receiver = peer("rx")
        .args(["-q", "-c", "destination.bin"])
        .current_dir(root.path())
        .spawn()
        .unwrap();
    xmodem::send(
        &mut receiver.stdout.take().unwrap(),
        &mut receiver.stdin.take().unwrap(),
        &mut data.as_slice(),
        Mode::OneK,
        LIMIT,
    )
    .await
    .unwrap();
    assert!(
        timeout(LIMIT, receiver.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    assert_eq!(
        std::fs::read(root.path().join("destination.bin")).unwrap(),
        data
    );
}

#[tokio::test]
async fn ymodem_batch_and_streaming_preserve_exact_lengths_after_block_wrap() {
    let root = tempfile::tempdir().unwrap();
    let data: Vec<_> = (0..=255).cycle().take(262_301).collect();
    let first = root.path().join("first.bin");
    let second = root.path().join("empty.txt");
    std::fs::write(&first, &data).unwrap();
    std::fs::write(&second, []).unwrap();
    let name = format!("{}.bin", "a".repeat(145));
    let files = [
        ymodem::SendFile {
            path: &first,
            name: &name,
        },
        ymodem::SendFile {
            path: &second,
            name: "empty.txt",
        },
    ];
    for mode in [ymodem::Mode::Batch, ymodem::Mode::Streaming] {
        let (sender, receiver) = duplex(201);
        let (mut sx, mut tx) = split(sender);
        let (mut rx, mut replies) = split(receiver);
        let (sending, receiving) = tokio::join!(
            ymodem::send(&mut sx, &mut tx, &files, LIMIT),
            ymodem::receive(&mut rx, &mut replies, mode, 2, data.len() as u64, LIMIT)
        );
        sending.unwrap();
        let batch = receiving.unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].name, name);
        assert_eq!(batch[0].size, Some(data.len() as u64));
        assert_eq!(batch[0].bytes, data);
        assert!(batch[0].modified.is_some());
        assert_eq!(batch[1].name, "empty.txt");
        assert_eq!(batch[1].bytes, [] as [u8; 0]);
    }
}

#[tokio::test]
#[ignore = "requires independent lrzsz sb and rb"]
async fn ymodem_interoperates_with_lrzsz_batches_and_streaming_sender() {
    let from = tempfile::tempdir().unwrap();
    let into = tempfile::tempdir().unwrap();
    let first = from.path().join("first.bin");
    let second = from.path().join("second.bin");
    let data: Vec<_> = (0..=255).cycle().take(7063).collect();
    std::fs::write(&first, &data).unwrap();
    std::fs::write(&second, [0x1a, 0x0d, 0x00, 0xff]).unwrap();
    for mode in [ymodem::Mode::Batch, ymodem::Mode::Streaming] {
        let mut sb = peer("sb")
            .args(["-qb", "first.bin", "second.bin"])
            .current_dir(from.path())
            .spawn()
            .unwrap();
        let batch = ymodem::receive(
            &mut sb.stdout.take().unwrap(),
            &mut sb.stdin.take().unwrap(),
            mode,
            2,
            8192,
            LIMIT,
        )
        .await
        .unwrap();
        assert!(timeout(LIMIT, sb.wait()).await.unwrap().unwrap().success());
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].name, "first.bin");
        assert_eq!(batch[0].bytes, data);
        assert!(batch[0].modified.is_some());
        assert_eq!(batch[1].bytes, [0x1a, 0x0d, 0x00, 0xff]);
    }

    let mut rb = peer("rb")
        .arg("-qb")
        .current_dir(into.path())
        .spawn()
        .unwrap();
    ymodem::send(
        &mut rb.stdout.take().unwrap(),
        &mut rb.stdin.take().unwrap(),
        &[
            ymodem::SendFile {
                path: &first,
                name: "first.bin",
            },
            ymodem::SendFile {
                path: &second,
                name: "second.bin",
            },
        ],
        LIMIT,
    )
    .await
    .unwrap();
    assert!(timeout(LIMIT, rb.wait()).await.unwrap().unwrap().success());
    assert_eq!(std::fs::read(into.path().join("first.bin")).unwrap(), data);
    assert_eq!(
        std::fs::read(into.path().join("second.bin")).unwrap(),
        [0x1a, 0x0d, 0x00, 0xff]
    );
}
