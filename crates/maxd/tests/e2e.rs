//! `maxd` end to end: a real system directory served over Telnet, RLogin,
//! and SSH, and a graceful shutdown.
#![allow(clippy::unwrap_used, clippy::unused_async_trait_impl)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use max_config::Transport;
use maxd::Daemon;
use russh::{ChannelMsg, client};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_CTL: &str = r"System Section
    Name Test BBS
    Listen Telnet 127.0.0.1:0
    Listen RLogin 127.0.0.1:0
    Listen SSH 127.0.0.1:0
    SSH HostKey keys\ssh_host_ed25519_key
    Path Database data\max.db
End System Section
";

fn system() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("max.ctl"), MAX_CTL).unwrap();
    dir
}

async fn read_until<R: AsyncRead + Unpin>(reader: &mut R, needle: &str) -> String {
    let mut text = Vec::new();
    let mut buffer = [0u8; 1024];
    let read = async {
        while !String::from_utf8_lossy(&text).contains(needle) {
            let n = reader.read(&mut buffer).await.unwrap();
            assert_ne!(
                n,
                0,
                "closed before {needle:?}: {}",
                String::from_utf8_lossy(&text)
            );
            text.extend_from_slice(&buffer[..n]);
        }
    };
    tokio::time::timeout(Duration::from_secs(15), read)
        .await
        .unwrap_or_else(|_| {
            panic!(
                "timed out waiting for {needle:?}: {}",
                String::from_utf8_lossy(&text)
            )
        });
    String::from_utf8_lossy(&text).into_owned()
}

struct Client;

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

async fn ssh_logo(address: SocketAddr) -> String {
    let mut client = client::connect(Arc::new(client::Config::default()), address, Client)
        .await
        .unwrap();
    assert!(client.authenticate_none("guest").await.unwrap().success());
    let mut channel = client.channel_open_session().await.unwrap();
    channel
        .request_pty(true, "xterm-256color", 80, 24, 0, 0, &[])
        .await
        .unwrap();
    channel.request_shell(true).await.unwrap();
    let mut text = Vec::new();
    let read = async {
        while !String::from_utf8_lossy(&text).contains("Press any key") {
            match channel.wait().await {
                Some(ChannelMsg::Data { data }) => text.extend_from_slice(&data),
                Some(_) => {}
                None => break,
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(15), read)
        .await
        .unwrap();
    String::from_utf8_lossy(&text).into_owned()
}

async fn telnet_logo(address: SocketAddr) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let text = read_until(&mut stream, "Press any key").await;
    (stream, text)
}

#[tokio::test]
async fn login_offers_rip_only_after_detection_and_resets_at_logoff() {
    let system = system();
    let root = system.path();
    std::fs::write(
        root.join("max.ctl"),
        format!(
            "{MAX_CTL}\nSession Section\n Check RIP\n Uses Logo logo\nEnd Session Section\n\
            Language Section\n Language english\nEnd Language Section\n"
        ),
    )
    .unwrap();
    std::fs::create_dir(root.join("Lang")).unwrap();
    std::fs::write(
        root.join("Lang").join("english.mad"),
        b":global\r\npress_enter_s=\"Text prompt\";\r\n@RIP press_enter_s=\"!|T0010RIP prompt\\n\";\r\n",
    ).unwrap();
    std::fs::write(
        root.join("logo.rbs"),
        b"!|T0000RIP logo\r\n\x0fRYN \x0fUYButton accepted\r\n",
    )
    .unwrap();
    std::fs::write(
        root.join("logo.bbs"),
        b"Text logo\r\n!|Tc0DO NOT SEND\r\n\x01|*NOT THIS EITHER\r\n",
    )
    .unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    let address = daemon.address(Transport::Telnet).unwrap();

    let mut rip = TcpStream::connect(address).await.unwrap();
    let probes = read_until(&mut rip, "\x1b[c").await;
    assert!(probes.contains("\x1b[!"));
    rip.write_all(b"RIPSCRIP015400\x1b[?1;2cy").await.unwrap();
    let text = read_until(&mut rip, "RIP logo").await;
    assert!(text.contains("Enable RIP graphics?"));
    assert!(text.contains("!|T0000RIP logo"));
    assert!(!text.contains("Text logo"));
    // The host string sent by a RIP mouse button is ordinary menu input.
    rip.write_all(b"y").await.unwrap();
    let text = read_until(&mut rip, "RIP prompt").await;
    assert!(text.contains("Button accepted"));
    assert!(text.contains("!|T0010RIP prompt"));
    rip.write_all(b"\r").await.unwrap();
    let text = read_until(&mut rip, "Goodbye!").await;
    assert!(text.contains(max_term::rip::RIP_RESET));

    for reply in [b"\x1b[?1;2c".as_slice(), b"RIPSCRIP015400\x1b[?1;2cn"] {
        let mut plain = TcpStream::connect(address).await.unwrap();
        read_until(&mut plain, "\x1b[c").await;
        plain.write_all(reply).await.unwrap();
        let text = read_until(&mut plain, "Text prompt").await;
        assert!(text.contains("Text logo"));
        assert!(!text.contains("!|") && !text.contains("\x01|"));
        plain.write_all(b"x").await.unwrap();
        assert!(!read_until(&mut plain, "Goodbye!").await.contains("!|"));
    }

    daemon
        .shutdown("test complete", Duration::from_secs(2))
        .await;
}

async fn rlogin_logo(address: SocketAddr) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"\0local\0remote\0ansi/38400\0")
        .await
        .unwrap();
    read_until(&mut stream, "Press any key").await
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts the binary and returns the listener addresses it logs.
fn spawn(system: &Path) -> (Process, HashMap<String, SocketAddr>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_maxd"))
        .arg("--system")
        .arg(system)
        .env("MAX_LOG", "info")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let process = Process(child);
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            eprintln!("maxd: {line}");
            let _ = sender.send(line);
        }
    });
    let mut addresses = HashMap::new();
    let mut log = Vec::new();
    loop {
        let line = receiver
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("maxd did not become ready:\n{}", log.join("\n")));
        if line.contains("ready") {
            break;
        }
        if line.contains("listening") {
            let field = |name: &str| {
                line.split_whitespace()
                    .find_map(|word| word.strip_prefix(name))
                    .unwrap_or_else(|| panic!("no {name} in {line:?}"))
                    .to_owned()
            };
            addresses.insert(field("transport="), field("address=").parse().unwrap());
        }
        log.push(line);
    }
    (process, addresses)
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_the_logo_over_every_transport() {
    let system = system();
    let (_process, addresses) = spawn(system.path());
    assert_eq!(addresses.len(), 3, "{addresses:?}");

    let (telnet, rlogin, ssh) = tokio::join!(
        telnet_logo(addresses["Telnet"]),
        rlogin_logo(addresses["RLogin"]),
        ssh_logo(addresses["SSH"]),
    );
    let (mut telnet, telnet_text) = telnet;
    for (text, transport) in [(&telnet_text, "Telnet"), (&rlogin, "RLogin"), (&ssh, "SSH")] {
        assert!(text.contains("Maximus v4"), "{text}");
        assert!(text.contains("Test BBS"), "{text}");
        assert!(!text.contains("\x1b[!"), "RIP was not enabled in max.ctl");
        assert!(
            text.contains(&format!("connected by {transport}")),
            "{text}"
        );
    }
    let mut nodes: Vec<&str> = [&telnet_text, &rlogin, &ssh]
        .iter()
        .map(|text| {
            let start = text.find("node ").unwrap() + 5;
            &text[start..=start]
        })
        .collect();
    nodes.sort_unstable();
    assert_eq!(nodes, ["1", "2", "3"]);

    telnet.write_all(b"x").await.unwrap();
    assert!(
        read_until(&mut telnet, "Goodbye!")
            .await
            .contains("Goodbye!")
    );

    assert!(system.path().join("data").join("max.db").exists());
    assert!(
        system
            .path()
            .join("keys")
            .join("ssh_host_ed25519_key")
            .exists()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_warns_callers_and_closes_listeners() {
    let system = system();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let address = daemon.address(Transport::Telnet).unwrap();
    let (mut telnet, _) = telnet_logo(address).await;

    let closed = daemon
        .shutdown("Going down for maintenance", Duration::from_secs(10))
        .await;
    assert_eq!(closed, 0);
    let text = read_until(&mut telnet, "maintenance").await;
    assert!(text.contains("Going down for maintenance"));
    assert!(TcpStream::connect(address).await.is_err());
}

#[tokio::test]
async fn refuses_a_system_without_listeners() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("max.ctl"),
        "System Section\n    Listen Telnet off\nEnd System Section\n",
    )
    .unwrap();
    let error = Daemon::start(dir.path()).await.unwrap_err();
    assert!(error.to_string().contains("no listeners"), "{error:#}");
}
