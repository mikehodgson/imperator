//! Exercise real console devices and descendant cleanup on both targets.
#![cfg(feature = "test-driver")]

use std::fs::{File, OpenOptions};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use jiff::{Timestamp, tz::TimeZone};
use max_door::dropfile::{
    Board, Caller, Disclosure, DoorIo, DropFile, Format, Preferences, Role, Session, Terminal,
    Transport,
};
use max_door::runner::{Console, Limits, Outcome, terminal};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::{self, Instant};

type TestResult = Result<(), Box<dyn std::error::Error>>;
const DRIVER: &str = env!("CARGO_BIN_EXE_max-door-testdriver");

fn console() -> Console<'static> {
    Console {
        size: (80, 24),
        windows_host: Path::new(DRIVER),
    }
}

fn file(dir: &Path, mode: DoorIo) -> Result<DropFile, max_door::dropfile::Error> {
    let session = Session {
        board: Board {
            software: "Maximus 4",
            name: "Test",
            sysop: "Operator",
            nodes: Some(1),
            qwk_id: None,
            door_code: None,
            door_name: None,
        },
        caller: Caller {
            alias: "Tester",
            number: 1,
            key: "u-1",
            access: 10,
            role: Role::User,
            language: None,
            calls: 1,
            last_call: None,
            expires: None,
            disclosure: Disclosure::default(),
            preferences: Preferences::default(),
        },
        terminal: Terminal::default(),
        node: 1,
        transport: (mode != DoorIo::Local).then_some(Transport::Telnet),
        now: Timestamp::now(),
        zone: TimeZone::UTC,
        deadline: None,
        idle_limit: None,
        local_display: false,
    };
    DropFile::create(dir, Format::Bbsdev, mode, &session)
}

#[tokio::test]
async fn interactive_console_local_and_stdio() -> TestResult {
    let directory = tempfile::tempdir()?;
    for (mode, expected) in [
        (DoorIo::Stdio, b"ready stdio".as_slice()),
        (DoorIo::Local, b"ready local"),
    ] {
        let dropfile = file(&directory.path().join("node with spaces"), mode)?;
        let mut command = Command::new(DRIVER);
        command
            .arg("terminal")
            .arg(dropfile.path())
            .arg("quote \" and slash\\");
        dropfile.configure(&mut command);
        let (client, host) = tokio::io::duplex(16_384);
        let (mut from, mut to) = tokio::io::split(host);
        let drive = async {
            let (mut read, mut write) = tokio::io::split(client);
            let mut text = Vec::new();
            loop {
                text.push(read.read_u8().await?);
                if text.windows(expected.len()).any(|line| line == expected) {
                    break;
                }
            }
            write.write_all(b"Q").await?;
            read.read_to_end(&mut text).await?;
            Ok::<_, std::io::Error>(text)
        };
        let relay = async {
            let status = terminal(
                command,
                console(),
                &mut from,
                &mut to,
                Limits {
                    deadline: Instant::now() + Duration::from_secs(8),
                    idle: None,
                },
            )
            .await?;
            to.shutdown().await?;
            Ok::<_, std::io::Error>(status)
        };
        let (output, status) = time::timeout(Duration::from_secs(10), async {
            tokio::try_join!(drive, relay)
        })
        .await??;
        assert!(
            matches!(status, Outcome::Exit(exit) if exit.success()),
            "{status:?}: {output:?}"
        );
        let output = String::from_utf8_lossy(&output);
        assert!(output.contains("read 81"), "{output:?}");
        assert!(!output.contains("PRIVATE"), "{output:?}");
    }
    Ok(())
}

async fn await_lock_file(path: &Path) -> std::io::Result<File> {
    loop {
        if path.metadata().is_ok_and(|m| m.len() == 6) {
            return OpenOptions::new().read(true).write(true).open(path);
        }
        time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn carrier_loss_terminates_the_door_and_its_descendant() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("descendant.lock");
    let mut command = Command::new(DRIVER);
    command.arg("tree").arg(&path);
    let (client, host) = tokio::io::duplex(4096);
    let (mut from, mut to) = tokio::io::split(host);
    let limits = Limits {
        deadline: Instant::now() + Duration::from_secs(8),
        idle: None,
    };
    let drive = async {
        let file = time::timeout(Duration::from_secs(5), await_lock_file(&path)).await??;
        assert!(
            file.try_lock().is_err(),
            "descendant must hold the lock before hangup"
        );
        drop(client);
        Ok::<_, Box<dyn std::error::Error>>(file)
    };
    let (lock, outcome) = tokio::join!(
        drive,
        terminal(command, console(), &mut from, &mut to, limits)
    );
    let lock = lock?;
    let outcome = outcome?;
    assert!(matches!(outcome, Outcome::Hangup), "{outcome:?}");
    time::timeout(Duration::from_secs(2), async {
        loop {
            if lock.try_lock().is_ok() {
                break;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn deadline_does_not_wait_for_caller_or_door_activity() -> TestResult {
    let directory = tempfile::tempdir()?;
    let mut command = Command::new(DRIVER);
    command
        .arg("tree")
        .arg(directory.path().join("descendant.lock"));
    let (_client, host) = tokio::io::duplex(4096);
    let (mut from, mut to) = tokio::io::split(host);
    let limits = Limits {
        deadline: Instant::now() + Duration::from_millis(300),
        idle: None,
    };
    let outcome = time::timeout(
        Duration::from_secs(4),
        terminal(command, console(), &mut from, &mut to, limits),
    )
    .await??;
    assert!(matches!(outcome, Outcome::Deadline), "{outcome:?}");
    assert!(Instant::now() >= limits.deadline);
    Ok(())
}
