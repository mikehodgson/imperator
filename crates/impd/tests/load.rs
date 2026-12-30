//! Opt-in 64-caller load test: `cargo test -p impd --test load -- --ignored --nocapture`.
#![allow(clippy::unwrap_used, clippy::unused_async_trait_impl)]

use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use imp_config::Transport;
use imp_store::files::{self, EntryData, FileData};
use imp_store::messages::{self, MessageData};
use imp_store::password::PasswordHash;
use imp_store::users::{self, User};
use impd::Daemon;
use russh::{ChannelMsg, client};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinSet;

const CALLERS: usize = 64;
const PASSWORD: &str = "load-test-password";

const MAX_CTL: &str = r#"System Section
    Name Load Test BBS
    Nodes 64
    Ban Rate 128
    Listen Telnet 127.0.0.1:0
    Listen SSH 127.0.0.1:0
    SSH HostKey keys\ssh_host_ed25519_key
    SSH Guest guest
    Path Database data\max.db
End System Section
MsgArea LOAD
End MsgArea
FileArea LOAD
    Download Files
End FileArea
Menu MAIN
    Read_Next "" "N Read message"
    File_Titles "" "T List files"
    Chat_CB "" "C Chat channel"
End Menu
"#;

struct SshClient;

impl client::Handler for SshClient {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

enum Caller {
    Telnet(TcpStream),
    Ssh {
        _connection: client::Handle<SshClient>,
        channel: russh::Channel<client::Msg>,
    },
}

impl Caller {
    async fn send_line(&mut self, value: &str) {
        let bytes = format!("{value}\r");
        match self {
            Self::Telnet(stream) => stream.write_all(bytes.as_bytes()).await.unwrap(),
            Self::Ssh { channel, .. } => channel.data(bytes.as_bytes()).await.unwrap(),
        }
    }

    async fn read_until(&mut self, needle: &str) -> String {
        let mut text = Vec::new();
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let chunk = match self {
                    Self::Telnet(stream) => {
                        let mut buffer = [0; 1024];
                        let count = stream.read(&mut buffer).await.unwrap();
                        assert_ne!(count, 0, "Telnet closed before {needle:?}");
                        buffer[..count].to_vec()
                    }
                    Self::Ssh { channel, .. } => match channel.wait().await {
                        Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                            data.to_vec()
                        }
                        Some(_) => continue,
                        None => panic!("SSH closed before {needle:?}"),
                    },
                };
                text.extend_from_slice(&chunk);
                if String::from_utf8_lossy(&text).contains(needle) {
                    break;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {needle:?}"));
        String::from_utf8_lossy(&text).into_owned()
    }

    async fn command(&mut self, key: &str) -> (String, Duration) {
        let start = Instant::now();
        self.send_line(key).await;
        let output = self.read_until("Select an option: ").await;
        (output, start.elapsed())
    }

    async fn join_chat(&mut self) -> Duration {
        let start = Instant::now();
        self.send_line("c").await;
        self.read_until("CB channel (1-255").await;
        self.send_line("1").await;
        self.read_until("Joined CB channel 1.").await;
        start.elapsed()
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "manual performance check on reference hardware"]
async fn sixty_four_mixed_telnet_ssh_callers_measure_latency_and_memory() {
    let system = tempfile::tempdir().unwrap();
    std::fs::write(system.path().join("max.ctl"), MAX_CTL).unwrap();
    std::fs::create_dir(system.path().join("Files")).unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    seed_system(&daemon, system.path()).await;

    let telnet = daemon.address(Transport::Telnet).unwrap();
    let ssh = daemon.address(Transport::Ssh).unwrap();
    let baseline_memory = resident_memory_bytes();
    let mut callers = connect_callers(telnet, ssh).await;
    let mut peak_memory = resident_memory_bytes();

    let idle_callers = callers.split_off(CALLERS / 2);
    let (active_callers, message_latencies, file_latencies) = run_mixed_workload(callers).await;
    callers = active_callers.into_iter().chain(idle_callers).collect();
    peak_memory = peak_memory.max(resident_memory_bytes());

    let chat_join_latencies = run_all(callers, |mut caller| async move {
        let latency = caller.join_chat().await;
        (caller, latency)
    })
    .await;
    let (mut callers, chat_join_latencies): (Vec<_>, Vec<_>) =
        chat_join_latencies.into_iter().unzip();

    let chat_start = Instant::now();
    callers[0].send_line("load-test-chat").await;
    let chat_output = callers[1].read_until("Load User 00: load-test-chat").await;
    assert!(chat_output.contains("load-test-chat"), "{chat_output}");
    let chat_latency = chat_start.elapsed();
    peak_memory = peak_memory.max(resident_memory_bytes());
    callers = run_all(callers, |mut caller| async move {
        caller.send_line("/q").await;
        caller.read_until("Select an option: ").await;
        caller
    })
    .await;

    let read_p99 = p99(&message_latencies);
    let file_p99 = p99(&file_latencies);
    let chat_join_p99 = p99(&chat_join_latencies);
    let mut latencies = message_latencies;
    latencies.extend(file_latencies);
    latencies.extend(chat_join_latencies);
    let prompt_p99 = p99(&latencies);

    println!(
        "{CALLERS} callers (32 Telnet, 32 SSH): {} prompt samples, overall p99 {:?} (message {:?}, files {:?}, chat join {:?}); chat round-trip {:?}; RSS baseline {} MiB, peak {} MiB, delta {} MiB",
        latencies.len(),
        prompt_p99,
        read_p99,
        file_p99,
        chat_join_p99,
        chat_latency,
        baseline_memory / 1_048_576,
        peak_memory / 1_048_576,
        peak_memory.saturating_sub(baseline_memory) / 1_048_576,
    );
    assert!(
        prompt_p99 < Duration::from_millis(100),
        "p99 prompt latency exceeded 100 ms: {prompt_p99:?}"
    );
    drop(callers);
    daemon
        .shutdown("load test complete", Duration::from_secs(2))
        .await;
}

fn p99(samples: &[Duration]) -> Duration {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    sorted[(sorted.len() * 99).div_ceil(100).saturating_sub(1)]
}

async fn seed_system(daemon: &Daemon, root: &Path) {
    let password = PasswordHash::hash(PASSWORD).unwrap();
    let now = "2026-01-01T00:00:00".parse().unwrap();
    daemon
        .database()
        .write_async(move |db| {
            let message_area = messages::ensure_area(db, "LOAD")?;
            let file_area = files::ensure_area(db, "LOAD")?;
            messages::append(
                db,
                message_area,
                &MessageData {
                    from_name: "Load Generator".into(),
                    subject: "Load test subject".into(),
                    body: "M12 load-test message".into(),
                    ..MessageData::default()
                },
            )?;
            files::append(
                db,
                file_area,
                &EntryData::File(FileData {
                    name: "load-test.txt".into(),
                    size: Some(12),
                    description: vec!["Load-test catalogue entry".into()],
                    ..FileData::default()
                }),
            )?;
            for index in 0..CALLERS {
                let mut user = User::new(format!("Load User {index:02}"), password.clone(), now);
                user.msg_area = "LOAD".into();
                user.file_area = "LOAD".into();
                users::insert(db, &user)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    std::fs::write(root.join("Files").join("load-test.txt"), b"load test\n").unwrap();
}

async fn connect_callers(telnet: SocketAddr, ssh: SocketAddr) -> Vec<Caller> {
    let mut tasks = JoinSet::new();
    let ssh_auth_limit = Arc::new(tokio::sync::Semaphore::new(4));
    for index in 0..CALLERS {
        let address = if index % 2 == 0 { telnet } else { ssh };
        let ssh_auth_limit = Arc::clone(&ssh_auth_limit);
        tasks.spawn(async move {
            let name = format!("Load User {index:02}");
            let caller = if index % 2 == 0 {
                let mut stream = TcpStream::connect(address).await.unwrap();
                read_telnet_until(&mut stream, "Name: ").await;
                stream
                    .write_all(format!("{name}\r").as_bytes())
                    .await
                    .unwrap();
                read_telnet_until(&mut stream, "Password: ").await;
                stream
                    .write_all(format!("{PASSWORD}\r").as_bytes())
                    .await
                    .unwrap();
                read_telnet_until(&mut stream, "Select an option: ").await;
                Caller::Telnet(stream)
            } else {
                let _permit = ssh_auth_limit.acquire_owned().await.unwrap();
                let mut connection =
                    client::connect(Arc::new(client::Config::default()), address, SshClient)
                        .await
                        .unwrap();
                assert!(
                    connection
                        .authenticate_password(&name, PASSWORD)
                        .await
                        .unwrap()
                        .success(),
                    "SSH authentication rejected {name}"
                );
                let channel = connection.channel_open_session().await.unwrap();
                channel
                    .request_pty(true, "xterm-256color", 80, 24, 0, 0, &[])
                    .await
                    .unwrap();
                channel.request_shell(true).await.unwrap();
                let mut caller = Caller::Ssh {
                    _connection: connection,
                    channel,
                };
                caller.read_until("Select an option: ").await;
                caller
            };
            (index, caller)
        });
    }
    let mut callers = Vec::with_capacity(CALLERS);
    while let Some(result) = tasks.join_next().await {
        let (index, caller) = result.unwrap();
        callers.push((index, caller));
    }
    callers.sort_by_key(|(index, _)| *index);
    callers.into_iter().map(|(_, caller)| caller).collect()
}

async fn read_telnet_until(stream: &mut TcpStream, needle: &str) -> String {
    let mut text = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        while !String::from_utf8_lossy(&text).contains(needle) {
            let mut buffer = [0; 1024];
            let count = stream.read(&mut buffer).await.unwrap();
            assert_ne!(count, 0, "Telnet closed before {needle:?}");
            text.extend_from_slice(&buffer[..count]);
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {needle:?}"));
    String::from_utf8_lossy(&text).into_owned()
}

async fn run_mixed_workload(callers: Vec<Caller>) -> (Vec<Caller>, Vec<Duration>, Vec<Duration>) {
    let mut tasks = JoinSet::new();
    for (index, mut caller) in callers.into_iter().enumerate() {
        tasks.spawn(async move {
            let reading = (index / 2) % 2 == 0;
            let (key, expected) = if reading {
                ("n", "M12 load-test message")
            } else {
                ("t", "load-test.txt")
            };
            let (output, latency) = caller.command(key).await;
            assert!(output.contains(expected), "{output}");
            (index, caller, reading, latency)
        });
    }
    let mut results = Vec::with_capacity(CALLERS);
    while let Some(result) = tasks.join_next().await {
        results.push(result.unwrap());
    }
    results.sort_by_key(|(index, ..)| *index);
    let mut callers = Vec::with_capacity(CALLERS);
    let mut message_latencies = Vec::with_capacity(CALLERS / 2);
    let mut file_latencies = Vec::with_capacity(CALLERS / 2);
    for (_, caller, reading, latency) in results {
        callers.push(caller);
        if reading {
            message_latencies.push(latency);
        } else {
            file_latencies.push(latency);
        }
    }
    (callers, message_latencies, file_latencies)
}

async fn run_all<T, F, Fut>(callers: Vec<Caller>, action: F) -> Vec<T>
where
    F: Fn(Caller) -> Fut + Copy + Send + 'static,
    Fut: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let mut tasks = JoinSet::new();
    for (index, caller) in callers.into_iter().enumerate() {
        tasks.spawn(async move { (index, action(caller).await) });
    }
    let mut results = Vec::with_capacity(CALLERS);
    while let Some(result) = tasks.join_next().await {
        results.push(result.unwrap());
    }
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

fn resident_memory_bytes() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let resident_kib = status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .and_then(|value| value.split_ascii_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap();
        resident_kib * 1024
    }
    #[cfg(windows)]
    {
        let command = format!(
            "(Get-Process -Id {} -ErrorAction Stop).WorkingSet64",
            std::process::id()
        );
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &command])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .unwrap()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        panic!("RSS measurement is implemented for Linux and Windows")
    }
}
