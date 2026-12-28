//! Exercise the actual binkp listener and poll command over loopback.
#![allow(clippy::unwrap_used)]

#[cfg(target_os = "linux")]
use std::net::SocketAddr;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Output,
    time::Duration,
};

use imp_core::ftn_address::FtnAddress;
use imp_ftn::bso::{AfterSend, Destination, Flavour, FlowEntry};
use imp_paths::SysPath;
use imp_store::{
    Database,
    ftn::{self, ExportKind},
    messages::{self, MessageData},
};
use impd::Daemon;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpStream,
    process::Command,
    time::timeout,
};

const A: &str = "2:244/1@fidonet";
const B: &str = "2:244/2@fidonet";
const SECRET: &str = "SessionKey42";
const CLI: &str = env!("CARGO_BIN_EXE_imp-tools");

struct Site(tempfile::TempDir);

impl Site {
    fn new(address: &str, settings: &str) -> Self {
        let site = Self(tempfile::tempdir().unwrap());
        fs::write(site.path().join("max.ctl"), format!(
            "System Section\n Name Test system\n Listen Telnet off\n Path Database mail.db\n{settings}\nEnd System Section\n"
        )).unwrap();
        fs::write(
            site.path().join("squish.cfg"),
            format!("Address {address}\nOutbound out\nNetFile in\n"),
        )
        .unwrap();
        for dir in ["in", "out"] {
            fs::create_dir(site.path().join(dir)).unwrap();
        }
        site
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn packet(&self, peer: &str, flavour: Flavour, tag: u8) -> PathBuf {
        let paths = SysPath::new(self.path()).unwrap();
        let address: FtnAddress = peer.parse().unwrap();
        let destination = Destination::new(&paths, "out", 2, &address).unwrap();
        let path = destination.packet(flavour).unwrap();
        // Treat BSO payloads as opaque bytes; transfer enough to use many frames.
        fs::write(&path, vec![tag; 1024 * 1024 + usize::from(tag)]).unwrap();
        path
    }

    fn flow(&self, peer: &str, file: &str, action: AfterSend, bytes: &[u8]) -> PathBuf {
        fs::write(self.path().join(file), bytes).unwrap();
        let paths = SysPath::new(self.path()).unwrap();
        let address: FtnAddress = peer.parse().unwrap();
        let destination = Destination::new(&paths, "out", 2, &address).unwrap();
        let lock = destination.lock().unwrap();
        lock.append_flow(
            Flavour::Normal,
            &FlowEntry {
                path: file.into(),
                after_send: action,
            },
        )
        .unwrap();
        lock.release().unwrap();
        destination.flow(Flavour::Normal).unwrap()
    }

    fn received(&self) -> Vec<Vec<u8>> {
        fs::read_dir(self.path().join("in"))
            .unwrap()
            .map(|entry| fs::read(entry.unwrap().path()).unwrap())
            .collect()
    }

    async fn poll(&self, peer: &str) -> Output {
        run(Command::new(CLI)
            .args(["binkp", peer, "--system"])
            .arg(self.path()))
        .await
    }

    fn configure_mail(&self, local: &str, peer: &str) {
        let control = self.path().join("max.ctl");
        let mut text = fs::read_to_string(&control).unwrap();
        text.push_str("MsgArea discussion\n Style EchoMail\n Tag TEST\nEnd MsgArea\n");
        fs::write(control, text).unwrap();
        fs::write(
            self.path().join("mail.cfg"),
            format!("Address {local}\nOutbound out\nNetFile in\nEchoArea TEST echo {peer}\nNetArea NETMAIL netmail\nSend Direct NoArc {peer}\n"),
        ).unwrap();
    }

    fn db(&self) -> Database {
        Database::open(self.path().join("mail.db")).unwrap()
    }

    fn post_mail(&self, local: &str, peer: &str) {
        self.db()
            .write(|tx| {
                for (area, tag, kind, dest) in [
                    ("discussion", "TEST", ExportKind::Echo, None),
                    (
                        "NETMAIL",
                        "NETMAIL",
                        ExportKind::Netmail,
                        Some(peer.parse().unwrap()),
                    ),
                ] {
                    let area = messages::ensure_area(tx, area)?;
                    let message = messages::append(
                        tx,
                        area,
                        &MessageData {
                            from_name: "Sysop".into(),
                            to_name: "All".into(),
                            subject: format!("From {local}"),
                            body: "Test mail".into(),
                            orig: Some(local.parse().unwrap()),
                            dest,
                            ..MessageData::default()
                        },
                    )?;
                    ftn::queue_local_export(tx, message.id, tag, kind)?;
                }
                Ok(())
            })
            .unwrap();
    }

    fn received_mail(db: &Database, peer: &str) -> bool {
        db.read(|conn| {
            for area in ["discussion", "NETMAIL"] {
                let area = messages::area_by_tag(conn, area)?.unwrap();
                if messages::by_uid(conn, area.id, 2)?
                    .is_none_or(|message| message.data.subject != format!("From {peer}"))
                {
                    return Ok(false);
                }
            }
            Ok(true)
        })
        .unwrap()
    }

    async fn toss(&self, direction: &str) {
        assert_ok(
            &run(Command::new(CLI)
                .args(["imptoss", direction, "--squish", "mail.cfg", "--system"])
                .arg(self.path()))
            .await,
        );
    }
}

async fn run(command: &mut Command) -> Output {
    timeout(Duration::from_secs(25), command.kill_on_drop(true).output())
        .await
        .unwrap()
        .unwrap()
}

fn assert_ok(output: &Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn daemon_poll_and_pickup_consume_only_acknowledged_spool_entries() {
    let receiver = Site::new(
        B,
        &format!(
            "Log File max.log\nBinkp Auto-Toss Off\nBinkp Listen 127.0.0.1:0\nBinkp Peer {A} - {SECRET}"
        ),
    );
    let daemon = Daemon::start(receiver.path()).await.unwrap();
    let endpoint = daemon.binkp_address().unwrap();
    let wrong = Site::new(
        A,
        &format!("Log File max.log\nBinkp Auto-Toss Off\nBinkp Peer {B} {endpoint} Wrong"),
    );
    let queued = wrong.packet(B, Flavour::Normal, 32);
    assert!(!wrong.poll(B).await.status.success());
    assert!(queued.exists() && receiver.received().is_empty());

    let sender = Site::new(
        A,
        &format!("Log File max.log\nBinkp Auto-Toss Off\nBinkp Peer {B} {endpoint} {SECRET}"),
    );
    let loose = sender.packet(B, Flavour::Crash, 17);
    let retained = sender.packet(B, Flavour::Hold, 23);
    let pickup = receiver.packet(A, Flavour::Hold, 31);
    let flow = sender.flow(B, "echo.mo0", AfterSend::Delete, b"echo bundle");
    sender.flow(B, "keep me.bin", AfterSend::Keep, b"keep");
    sender.flow(B, "truncate.bin", AfterSend::Truncate, b"truncate");
    sender.flow(B, "collision.bin", AfterSend::Delete, b"new content");
    fs::write(receiver.path().join("in/collision.bin"), b"old content").unwrap();
    let from_sender = fs::read(&loose).unwrap();
    let from_receiver = fs::read(&pickup).unwrap();
    let paths = SysPath::new(receiver.path()).unwrap();
    let peer = A.parse().unwrap();
    let destination = Destination::new(&paths, "out", 2, &peer).unwrap();
    let lock = destination.lock().unwrap();
    assert!(!sender.poll(B).await.status.success());
    assert!(loose.exists() && pickup.exists());
    lock.release().unwrap();
    assert_ok(&sender.poll(B).await);

    assert_eq!(sender.received(), [from_receiver]);
    assert!(receiver.received().contains(&from_sender));
    assert_eq!(
        fs::read(receiver.path().join("in/echo.mo0")).unwrap(),
        b"echo bundle"
    );
    assert_eq!(
        fs::read(receiver.path().join("in/keep me.bin")).unwrap(),
        b"keep"
    );
    assert_eq!(
        fs::read(receiver.path().join("in/truncate.bin")).unwrap(),
        b"truncate"
    );
    assert_eq!(
        fs::read(receiver.path().join("in/collision.bin")).unwrap(),
        b"old content"
    );
    assert_eq!(fs::read_to_string(flow).unwrap().trim(), "^collision.bin");
    assert!(!loose.exists() && !pickup.exists() && !sender.path().join("echo.mo0").exists());
    assert!(retained.exists() && sender.path().join("collision.bin").exists());
    assert!(!sender.path().join("mail.db").exists());
    assert_eq!(
        fs::read(sender.path().join("keep me.bin")).unwrap(),
        b"keep"
    );
    assert_eq!(
        fs::metadata(sender.path().join("truncate.bin"))
            .unwrap()
            .len(),
        0
    );
    verify_session_logs(&receiver, &sender, &wrong).await;
    daemon.shutdown("done", Duration::ZERO).await;
    assert!(TcpStream::connect(endpoint).await.is_err());
}

async fn verify_session_logs(receiver: &Site, sender: &Site, wrong: &Site) {
    let receiver_log = timeout(Duration::from_secs(5), async {
        loop {
            let log = fs::read_to_string(receiver.path().join("max.log")).unwrap();
            if log.contains("BinkP incoming completed") {
                break log;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let completed = receiver_log
        .lines()
        .find(|line| line.contains("BinkP incoming completed"))
        .unwrap();
    assert!(
        completed.contains(&format!(
            "ip=127.0.0.1 ftn={A} system=\"Test system\" authenticated=true"
        )),
        "{completed}"
    );
    assert!(
        completed.contains("sent=1 files/1048607 bytes received=4 files/1048616 bytes"),
        "{completed}"
    );
    assert!(completed.contains("security=secure"), "{completed}");
    assert!(
        receiver_log
            .lines()
            .any(|line| line.contains("BinkP incoming failed")
                && line.contains("authenticated=false")),
        "{receiver_log}"
    );
    let sender_log = fs::read_to_string(sender.path().join("max.log")).unwrap();
    assert!(
        sender_log
            .lines()
            .any(|line| line.contains("BinkP outgoing completed")
                && line.contains(&format!(
                    "ip=127.0.0.1 ftn={B} system=\"Test system\" authenticated=true"
                ))
                && line.contains("sent=4 files/1048616 bytes received=1 files/1048607 bytes")),
        "{sender_log}"
    );
    let wrong_log = fs::read_to_string(wrong.path().join("max.log")).unwrap();
    assert!(wrong_log.contains("BinkP outgoing failed"), "{wrong_log}");
    assert!(
        !receiver_log.contains(SECRET)
            && !sender_log.contains(SECRET)
            && !wrong_log.contains("Wrong")
    );
}

#[tokio::test]
async fn failed_handshake_logs_untrusted_identity_safely() {
    let receiver = Site::new(
        B,
        &format!(
            "Log File max.log\nBinkp Auto-Toss Off\nBinkp Listen 127.0.0.1:0\nBinkp Peer {A} - -"
        ),
    );
    let daemon = Daemon::start(receiver.path()).await.unwrap();
    let mut stream = TcpStream::connect(daemon.binkp_address().unwrap())
        .await
        .unwrap();
    for (opcode, value) in [(0u8, "SYS fake\nforged"), (1, A)] {
        let length = u16::try_from(value.len() + 1).unwrap() | 0x8000;
        stream.write_all(&length.to_be_bytes()).await.unwrap();
        stream.write_all(&[opcode]).await.unwrap();
        stream.write_all(value.as_bytes()).await.unwrap();
    }
    stream.shutdown().await.unwrap();
    let log = timeout(Duration::from_secs(5), async {
        loop {
            let log = fs::read_to_string(receiver.path().join("max.log")).unwrap();
            if log.contains("BinkP incoming failed") {
                break log;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let line = log
        .lines()
        .find(|line| line.contains("BinkP incoming failed"))
        .unwrap();
    assert!(
        line.contains(&format!(
            "ip=127.0.0.1 ftn={A} system=\"fakeforged\" authenticated=false"
        )),
        "{log}"
    );
    assert!(
        line.contains("sent=0 files/0 bytes received=0 files/0 bytes"),
        "{log}"
    );
    assert_eq!(log.lines().count(), 2, "{log}");
    daemon.shutdown("done", Duration::ZERO).await;
}

#[tokio::test]
async fn trusted_proxy_address_is_logged_for_binkp() {
    let receiver = Site::new(
        B,
        &format!(
            "Log File max.log\nProxy Allow 127.0.0.1\nBinkp Auto-Toss Off\nBinkp Listen 127.0.0.1:0\nBinkp Peer {A} - -"
        ),
    );
    let daemon = Daemon::start(receiver.path()).await.unwrap();
    let mut stream = TcpStream::connect(daemon.binkp_address().unwrap())
        .await
        .unwrap();
    let mut header = b"\r\n\r\n\0\r\nQUIT\n\x21\x11\0\x0c".to_vec();
    header.extend_from_slice(&[192, 0, 2, 11, 198, 51, 100, 1, 0x04, 0xd2, 0x5f, 0xe6]);
    stream.write_all(&header).await.unwrap();
    for (opcode, value) in [(0u8, "SYS Proxy Test"), (1, A)] {
        write_frame(&mut stream, Some(opcode), value.as_bytes()).await;
    }
    stream.shutdown().await.unwrap();
    let log = timeout(Duration::from_secs(5), async {
        loop {
            let log = fs::read_to_string(receiver.path().join("max.log")).unwrap();
            if log.contains("BinkP incoming failed") {
                break log;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        log.contains("BinkP incoming connection ip=192.0.2.11"),
        "{log}"
    );
    assert!(
        log.lines()
            .any(|line| line.contains("BinkP incoming failed") && line.contains("ip=192.0.2.11")),
        "{log}"
    );
    daemon.shutdown("done", Duration::ZERO).await;
}

#[tokio::test]
async fn interrupted_exchange_logs_completed_files() {
    let receiver = Site::new(
        B,
        &format!(
            "Log File max.log\nBinkp Auto-Toss Off\nBinkp Listen 127.0.0.1:0\nBinkp Peer {A} - -"
        ),
    );
    let daemon = Daemon::start(receiver.path()).await.unwrap();
    let mut stream = TcpStream::connect(daemon.binkp_address().unwrap())
        .await
        .unwrap();
    for (opcode, value) in [(0, "SYS Partial Sender"), (1, A), (2, "-")] {
        write_frame(&mut stream, Some(opcode), value.as_bytes()).await;
    }
    read_command(&mut stream, 4).await;
    write_frame(&mut stream, Some(3), b"partial.pkt 3 0 0").await;
    write_frame(&mut stream, None, b"abc").await;
    read_command(&mut stream, 6).await;
    stream.shutdown().await.unwrap();
    let log = timeout(Duration::from_secs(5), async {
        loop {
            let log = fs::read_to_string(receiver.path().join("max.log")).unwrap();
            if log.contains("BinkP incoming failed") {
                break log;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let line = log
        .lines()
        .find(|line| line.contains("BinkP incoming failed"))
        .unwrap();
    assert!(
        line.contains("system=\"Partial Sender\" authenticated=true"),
        "{line}"
    );
    assert!(
        line.contains("sent=0 files/0 bytes received=1 files/3 bytes"),
        "{line}"
    );
    assert!(line.contains("security=unsecured"), "{line}");
    assert_eq!(
        fs::read(receiver.path().join("in").join("partial.pkt")).unwrap(),
        b"abc"
    );
    daemon.shutdown("done", Duration::ZERO).await;
}

async fn write_frame(stream: &mut TcpStream, opcode: Option<u8>, value: &[u8]) {
    let length = u16::try_from(value.len() + usize::from(opcode.is_some())).unwrap();
    let header = length | if opcode.is_some() { 0x8000 } else { 0 };
    stream.write_all(&header.to_be_bytes()).await.unwrap();
    if let Some(opcode) = opcode {
        stream.write_all(&[opcode]).await.unwrap();
    }
    stream.write_all(value).await.unwrap();
}

async fn read_command(stream: &mut TcpStream, expected: u8) {
    timeout(Duration::from_secs(5), async {
        loop {
            let header = stream.read_u16().await.unwrap();
            let mut payload = vec![0; usize::from(header & 0x7fff)];
            stream.read_exact(&mut payload).await.unwrap();
            if header & 0x8000 != 0 && payload.first() == Some(&expected) {
                break;
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn default_mail_passes_exchange_posted_mail_and_retain_failed_inputs() {
    let receiver = Site::new(
        B,
        &format!("Binkp Squish mail.cfg\nBinkp Listen 127.0.0.1:0\nBinkp Peer {A} - {SECRET}"),
    );
    receiver.configure_mail(B, A);
    receiver.post_mail(B, A);
    fs::write(receiver.path().join("in/broken.pkt"), b"broken packet").unwrap();
    let daemon = Daemon::start(receiver.path()).await.unwrap();
    let endpoint = daemon.binkp_address().unwrap();
    let sender = Site::new(
        A,
        &format!("Binkp Squish mail.cfg\nBinkp Peer {B} {endpoint} {SECRET}"),
    );
    sender.configure_mail(A, B);
    sender.post_mail(A, B);

    assert_ok(&sender.poll(B).await);
    assert!(Site::received_mail(&sender.db(), B));
    assert_eq!(sender.received(), Vec::<Vec<u8>>::new());
    let db = receiver.db();
    timeout(Duration::from_secs(5), async {
        while !Site::received_mail(&db, A)
            || fs::read_dir(receiver.path().join("in")).unwrap().count() != 1
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(receiver.received(), [b"broken packet".to_vec()]);
    daemon.shutdown("done", Duration::ZERO).await;
}

#[tokio::test]
async fn disabling_mail_passes_leaves_processing_to_imptoss() {
    let receiver = Site::new(
        B,
        &format!(
            "Binkp Auto-Toss Off\nBinkp Squish mail.cfg\nBinkp Listen 127.0.0.1:0\nBinkp Peer {A} - {SECRET}"
        ),
    );
    receiver.configure_mail(B, A);
    receiver.post_mail(B, A);
    let daemon = Daemon::start(receiver.path()).await.unwrap();
    let endpoint = daemon.binkp_address().unwrap();
    let sender = Site::new(
        A,
        &format!("Binkp Auto-Toss Off\nBinkp Squish mail.cfg\nBinkp Peer {B} {endpoint} {SECRET}"),
    );
    sender.configure_mail(A, B);
    sender.post_mail(A, B);

    assert_ok(&sender.poll(B).await);
    assert!(sender.received().is_empty() && receiver.received().is_empty());
    sender.toss("out").await;
    receiver.toss("out").await;
    assert_ok(&sender.poll(B).await);
    assert!(!sender.received().is_empty() && !receiver.received().is_empty());
    assert!(!Site::received_mail(&sender.db(), B));
    assert!(!Site::received_mail(&receiver.db(), A));
    sender.toss("in").await;
    receiver.toss("in").await;
    assert!(Site::received_mail(&sender.db(), B));
    assert!(Site::received_mail(&receiver.db(), A));
    daemon.shutdown("done", Duration::ZERO).await;
}

#[tokio::test]
async fn unsecured_peers_exchange_only_with_matching_unsecured_configuration() {
    let receiver = Site::new(
        B,
        &format!("Binkp Auto-Toss Off\nBinkp Listen 127.0.0.1:0\nBinkp Peer {A} - -"),
    );
    let daemon = Daemon::start(receiver.path()).await.unwrap();
    let endpoint = daemon.binkp_address().unwrap();

    let secured = Site::new(
        A,
        &format!("Binkp Auto-Toss Off\nBinkp Peer {B} {endpoint} {SECRET}"),
    );
    let refused = secured.packet(B, Flavour::Normal, 41);
    assert!(!secured.poll(B).await.status.success());
    assert!(refused.exists() && receiver.received().is_empty());

    let sender = Site::new(
        A,
        &format!("Binkp Auto-Toss Off\nBinkp Peer {B} {endpoint} -"),
    );
    let outgoing = sender.packet(B, Flavour::Normal, 43);
    let pickup = receiver.packet(A, Flavour::Hold, 47);
    let (sent, picked) = (fs::read(&outgoing).unwrap(), fs::read(&pickup).unwrap());
    assert_ok(&sender.poll(B).await);
    assert!(receiver.received().contains(&sent));
    assert_eq!(sender.received(), [picked]);
    daemon.shutdown("done", Duration::ZERO).await;

    let receiver = Site::new(
        B,
        &format!("Binkp Auto-Toss Off\nBinkp Listen 127.0.0.1:0\nBinkp Peer {A} - {SECRET}"),
    );
    let daemon = Daemon::start(receiver.path()).await.unwrap();
    let endpoint = daemon.binkp_address().unwrap();
    let unsecured = Site::new(
        A,
        &format!("Binkp Auto-Toss Off\nBinkp Peer {B} {endpoint} -"),
    );
    let refused = unsecured.packet(B, Flavour::Normal, 53);
    assert!(!unsecured.poll(B).await.status.success());
    assert!(refused.exists() && receiver.received().is_empty());
    daemon.shutdown("done", Duration::ZERO).await;
}

#[cfg(target_os = "linux")]
fn peer_config(site: &Site, endpoint: SocketAddr) -> PathBuf {
    let cfg = site.path().join("binkd.cfg");
    let root = site.path().display();
    fs::write(
        &cfg,
        format!(
            "domain fidonet {root}/out 2\naddress {B}\nsysname Test\nlocation Local\nsysop Test\nnodeinfo 115200,TCP,BINKP\n\
         conlog 6\ninbound {root}/in\ninbound-nonsecure {root}/in\nminfree 0\n\
         listen 127.0.0.1\niport {port}\ntimeout 5\nconnect-timeout 2\n\
         node {A} -md 127.0.0.1:{port} {SECRET}\n",
            port = endpoint.port()
        ),
    )
    .unwrap();
    cfg
}

#[cfg(target_os = "linux")]
fn binkd() -> Command {
    Command::new(std::env::var_os("BINKD").unwrap_or_else(|| "binkd".into()))
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires the external Linux binkd binary"]
async fn binkd_interoperability() {
    let v4 = Site::new(
        A,
        &format!("Binkp Auto-Toss Off\nBinkp Listen 127.0.0.1:0\nBinkp Peer {B} - {SECRET}"),
    );
    let independent = Site::new(B, "");
    let daemon = Daemon::start(v4.path()).await.unwrap();
    let config = peer_config(&independent, daemon.binkp_address().unwrap());
    verify_bso_exchange(&v4, &independent, true, async {
        let output = run(binkd().args(["-r", "-p"]).arg(&config)).await;
        assert_ok(&output);
        output
    })
    .await;
    daemon.shutdown("done", Duration::ZERO).await;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = listener.local_addr().unwrap();
    drop(listener);
    let caller = Site::new(
        A,
        &format!("Binkp Auto-Toss Off\nBinkp Peer {B} {endpoint} {SECRET}"),
    );
    let independent = Site::new(B, "");
    let config = peer_config(&independent, endpoint);
    let mut server = binkd()
        .kill_on_drop(true)
        .args(["-r", "-s"])
        .arg(&config)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    timeout(Duration::from_secs(5), async {
        while TcpStream::connect(endpoint).await.is_err() {
            assert!(
                server.try_wait().unwrap().is_none(),
                "binkd failed to start"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    verify_bso_exchange(&caller, &independent, false, async {
        let output = caller.poll(B).await;
        assert_ok(&output);
        output
    })
    .await;
    server.kill().await.unwrap();
}

#[cfg(target_os = "linux")]
async fn verify_bso_exchange(
    v4: &Site,
    peer: &Site,
    pickup: bool,
    exchange: impl Future<Output = Output>,
) {
    let peer_packet = peer.packet(
        A,
        if pickup {
            Flavour::Normal
        } else {
            Flavour::Hold
        },
        73,
    );
    let max_packet = v4.packet(B, Flavour::Crash, 69);
    let flow = v4.flow(
        B,
        "6fa00001.mo0",
        AfterSend::Delete,
        b"ARCmail delivery from Imperator",
    );
    let expected = (
        fs::read(&max_packet).unwrap(),
        fs::read(&peer_packet).unwrap(),
    );
    let log = exchange.await;
    assert!(
        peer.received().contains(&expected.0) && v4.received().contains(&expected.1),
        "peer logs: {}\n{}",
        String::from_utf8_lossy(&log.stdout),
        String::from_utf8_lossy(&log.stderr)
    );
    assert_eq!(
        fs::read(peer.path().join("in/6fa00001.mo0")).unwrap(),
        b"ARCmail delivery from Imperator"
    );
    assert!(!peer_packet.exists() && !max_packet.exists() && !flow.exists());
}
