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
use impd::Daemon;
use tokio::{net::TcpStream, process::Command, time::timeout};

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
        &format!("Binkp Listen 127.0.0.1:0\nBinkp Peer {A} - {SECRET}"),
    );
    let daemon = Daemon::start(receiver.path()).await.unwrap();
    let endpoint = daemon.binkp_address().unwrap();
    let wrong = Site::new(A, &format!("Binkp Peer {B} {endpoint} Wrong"));
    let queued = wrong.packet(B, Flavour::Normal, 32);
    assert!(!wrong.poll(B).await.status.success());
    assert!(queued.exists() && receiver.received().is_empty());

    let sender = Site::new(A, &format!("Binkp Peer {B} {endpoint} {SECRET}"));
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
    daemon.shutdown("done", Duration::ZERO).await;
    assert!(TcpStream::connect(endpoint).await.is_err());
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
        &format!("Binkp Listen 127.0.0.1:0\nBinkp Peer {B} - {SECRET}"),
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
    let caller = Site::new(A, &format!("Binkp Peer {B} {endpoint} {SECRET}"));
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
