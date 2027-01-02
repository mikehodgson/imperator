//! `impd` end to end: a real system directory served over Telnet, RLogin,
//! and SSH, and a graceful shutdown.
#![allow(clippy::unwrap_used, clippy::unused_async_trait_impl)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Cursor, Write as _};
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use imp_config::Transport;
use imp_store::callers::{self, CallerFlags};
use imp_store::password::PasswordHash;
use imp_store::users::{self, User};
use impd::Daemon;
use russh::keys::{HashAlg, PrivateKeyWithHashAlg};
use russh::{ChannelMsg, client};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_CTL: &str = r"System Section
    Name Test BBS
    Listen Telnet 127.0.0.1:0
    Listen RLogin 127.0.0.1:0
    Listen SSH 127.0.0.1:0
    SSH HostKey keys\ssh_host_ed25519_key
    SSH Guest guest
    Path Database data\max.db
End System Section
";

fn system() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("max.ctl"), MAX_CTL).unwrap();
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[tokio::test]
async fn configured_proxy_client_address_controls_telnet_admission() {
    let root = system();
    let ctl = MAX_CTL.replace(
        "End System Section",
        "Proxy Allow 127.0.0.1\nBan Deny 192.0.2.9\nEnd System Section",
    );
    std::fs::write(root.path().join("max.ctl"), ctl).unwrap();
    let daemon = Daemon::start(root.path()).await.unwrap();
    let address = daemon.address(Transport::Telnet).unwrap();
    let header = |source| {
        let mut bytes = b"\r\n\r\n\0\r\nQUIT\n\x21\x11\0\x0c".to_vec();
        bytes.extend_from_slice(&[192, 0, 2, source, 198, 51, 100, 1, 0x04, 0xd2, 0, 23]);
        bytes
    };
    let mut denied = TcpStream::connect(address).await.unwrap();
    denied.write_all(&header(9)).await.unwrap();
    let mut byte = [0; 1];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), denied.read(&mut byte))
            .await
            .unwrap()
            .unwrap_or(0),
        0
    );
    let mut accepted = TcpStream::connect(address).await.unwrap();
    accepted.write_all(&header(10)).await.unwrap();
    assert!(
        read_until(&mut accepted, "Imperator")
            .await
            .contains("Imperator")
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[cfg(feature = "test-drivers")]
#[path = "fixtures/native_doors.rs"]
mod native_doors;

#[cfg(feature = "test-drivers")]
#[path = "fixtures/external_transfers.rs"]
mod external_transfers;

#[cfg(feature = "test-drivers")]
#[path = "fixtures/dosbox_doors.rs"]
mod dosbox_doors;

#[tokio::test]
async fn scheduled_command_and_both_toss_directions_dispatch_once_across_restart() {
    let root = system();
    let recorder = format!("event-recorder{}", std::env::consts::EXE_SUFFIX);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("event_recorder.rs");
    let compiled = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg(&fixture)
        .arg("-o")
        .arg(root.path().join(&recorder))
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let entry = root.path().join("max.ctl");
    std::fs::write(
        &entry,
        MAX_CTL.replace(
            "End System Section",
            &format!(
                "Task 10\nEvent Action 10 command shared command {recorder} \"two words\" %u\n\
         Event Action 20 inbound shared maxtoss in {recorder}\n\
         Event Action 30 outbound shared maxtoss out {recorder}\nEnd System Section"
            ),
        ),
    )
    .unwrap();
    let event_file = root.path().join("events0a.bbs");
    let events = "Event All 00:00 24:00 exit=10\nEvent All 00:00 24:00 exit=20\n\
                  Event All 00:00 24:00 exit=30\n";
    std::fs::write(&event_file, events).unwrap();
    let daemon = Daemon::start(&entry).await.unwrap();
    let address = daemon.address(Transport::Telnet).unwrap();
    let mut stream = TcpStream::connect(address).await.unwrap();
    read_until(&mut stream, "Imperator").await;
    drop(stream);
    let expected = format!(
        "two words\t%u\nimptoss\tin\t--system\t{path}\nimptoss\tout\t--system\t{path}\n",
        path = entry.canonicalize().unwrap().display(),
    );
    wait_for_actions(root.path(), &expected).await;
    daemon.shutdown("done", Duration::from_secs(2)).await;

    // The fourth entry proves the second startup scan reached the end of the schedule.
    std::fs::write(
        &event_file,
        format!("{events}Event All 00:00 24:00 exit=10\n"),
    )
    .unwrap();
    let daemon = Daemon::start(&entry).await.unwrap();
    wait_for_actions(root.path(), &format!("{expected}two words\t%u\n")).await;
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

async fn wait_for_actions(root: &Path, expected: &str) {
    let file = root.join("scheduled-actions.log");
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match std::fs::read_to_string(&file) {
                Ok(text) if text == expected => return,
                Ok(text) => assert!(
                    expected.starts_with(&text),
                    "unexpected action log: {text:?}"
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("read action log: {error}"),
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn exclusive_maintenance_closes_logins_and_preserves_surviving_message_uids() {
    use imp_store::messages::{self, Filter};

    let root = system();
    let ctl = MAX_CTL.replace(
        "End System Section",
        "Event Action 30 sweep exclusive maintenance\nEnd System Section",
    );
    std::fs::write(
        root.path().join("max.ctl"),
        format!(
            "{ctl}\nMsgArea NEWS\n Renum Max 3\n Renum Days 7\nEnd MsgArea\n\
             MsgArea KEEP\n Renum Max 0\n Renum Days 0\nEnd MsgArea\n\
             Menu MAIN\n Goodbye \"\" \"G Goodbye\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    std::fs::write(
        root.path().join("events00.bbs"),
        "Event All 00:00 24:00 exit=30\n",
    )
    .unwrap();
    let (news, keep, other, user, surviving_uid) = seed_maintenance_areas(root.path());

    let daemon = Daemon::start(root.path()).await.unwrap();
    let mut caller = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
        .await
        .unwrap();
    read_until(&mut caller, "closed for a scheduled event").await;
    let mut ssh = ssh_connect(daemon.address(Transport::Ssh).unwrap()).await;
    assert!(
        ssh.authenticate_password("Reader", "secret")
            .await
            .unwrap()
            .success()
    );
    let channel = ssh.channel_open_session().await.unwrap();
    channel.request_subsystem(true, "sftp").await.unwrap();
    let files = tokio::time::timeout(
        Duration::from_secs(5),
        russh_sftp::client::SftpSession::new(channel.into_stream()),
    )
    .await
    .unwrap();
    assert!(files.is_err(), "exclusive event admitted an SFTP caller");
    let endpoint = imp_admin::Endpoint::for_system(root.path(), None).unwrap();
    let mut admin = imp_admin::connect(&endpoint).await.unwrap();
    let status = admin_request(&mut admin, 1, imp_admin::Command::Status).await;
    assert!(matches!(status, imp_admin::Reply::Status(_)));

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let packed = daemon
                .database()
                .read_async(move |db| {
                    if messages::count(db, news)? != 2 {
                        return Ok(false);
                    }
                    let filter = Filter::default();
                    let first = messages::next(db, news, 0, &filter)?.unwrap();
                    assert_eq!((first.number, first.uid), (1, surviving_uid));
                    assert_eq!(first.data.reply_to_uid, None);
                    assert_eq!(
                        messages::last_read(db, user, news)?.last_read_uid,
                        surviving_uid
                    );
                    assert_eq!(messages::highest_number(db, keep)?, 1);
                    assert_eq!(messages::highest_number(db, other)?, 2);
                    Ok(true)
                })
                .await
                .unwrap();
            if packed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

fn seed_maintenance_areas(root: &Path) -> (i64, i64, i64, i64, u32) {
    use imp_store::messages::{self, MessageData};

    std::fs::create_dir(root.join("data")).unwrap();
    let db = imp_store::Database::open(root.join("data").join("max.db")).unwrap();
    db.write(|db| {
        let news = messages::ensure_area(db, "NEWS")?;
        let keep = messages::ensure_area(db, "KEEP")?;
        let other = messages::ensure_area(db, "UNCONFIGURED")?;
        let now = jiff::ZonedDateTime::now().datetime();
        let old = "2001-01-01T00:00:00".parse().unwrap();
        let password = PasswordHash::from_stored("md5:5ebe2294ecd0e0f08eab7690d2a6ee69")?;
        let user = users::insert(db, &User::new("Reader", password, now))?;
        let fresh = MessageData {
            written_at: Some(now),
            ..MessageData::default()
        };
        let stale = MessageData {
            written_at: Some(old),
            ..MessageData::default()
        };
        messages::append(db, news, &fresh)?;
        messages::append(db, news, &fresh)?;
        let expired = messages::append(db, news, &stale)?;
        let surviving = messages::append(
            db,
            news,
            &MessageData {
                arrived_at: Some(now),
                reply_to_uid: Some(expired.uid),
                ..stale.clone()
            },
        )?;
        messages::append(db, news, &MessageData::default())?;
        messages::kill(db, news, 2)?;
        messages::mark_read(db, user, news, surviving.uid)?;
        for area in [keep, other] {
            messages::append(db, area, &stale)?;
            messages::append(db, area, &stale)?;
            messages::kill(db, area, 1)?;
        }
        Ok((news, keep, other, user, surviving.uid))
    })
    .unwrap()
}

async fn file_desk_fixture() -> (tempfile::TempDir, Daemon, i64) {
    use imp_store::files::{self, EntryData, FileData};

    let root = system();
    std::fs::write(
        root.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
Session Section
 Uses Filename_Format FileHelp
 Uses LocateHelp LocateHelp
End Session Section
Access Caller
 Level 0
 FileLimit 200
 FileCountLimit 1
 UploadReward 6000
End Access
Access Sysop
 Level 100
End Access
FileArea PUBLIC
 Download Public
 Upload Public
 Type DateAuto
End FileArea
FileDivisionBegin EXTRA Caller unused Extra downloads
FileArea SECOND
 Download Second
End FileArea
FileDivisionEnd
FileArea SKIP
 Download Second
 Type NoNew
End FileArea
FileArea STAFF
 ACS Sysop
 Download Second
End FileArea
Menu MAIN
 File_Area "" "A Choose file area"
 File_Titles "" "T Titles"
 File_Raw "" "R Directory"
 File_NewFiles "" "N New files"
 File_Contents "" "C Contents"
 File_Locate "" "L Locate"
 File_Type "" "V View"
 File_View "" "W Preview"
 File_Tag "" "G Download queue"
 File_Download "" "D Download"
 File_Upload "" "U Upload"
 File_Kill "" "K Kill"
 File_Hurl "" "H Hurl"
 File_Override "" "O Override"
End Menu
"#
        ),
    )
    .unwrap();
    write_file_desk_fixtures(root.path());
    let daemon = Daemon::start(root.path()).await.unwrap();
    let caller = add_account(&daemon).await;
    daemon
        .database()
        .write_async(|db| {
            for (tag, name, description) in [
                ("PUBLIC", "manual.zip", "Equipment guide"),
                ("EXTRA.SECOND", "notes.txt", "Equipment notes"),
                ("SKIP", "skip.zip", "Omit this from new files"),
                ("STAFF", "staff.zip", "Staff equipment"),
                ("EXTRA.SECOND", "binary.dat", "Binary document"),
                ("EXTRA.SECOND", "legacy.mock", "Configured archive"),
                ("PUBLIC", "guarded.zip", "Sensitive equipment"),
                ("PUBLIC", "override.zip", "Override location"),
            ] {
                let area = files::ensure_area(db, tag)?;
                files::append(
                    db,
                    area,
                    &EntryData::File(FileData {
                        name: name.into(),
                        size: Some(1024),
                        file_date: Some("2026-01-02T00:00:00".parse().unwrap()),
                        description: vec![description.into()],
                        access: (name == "guarded.zip").then(|| "Sysop".into()),
                        ..FileData::default()
                    }),
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
    (root, daemon, caller)
}

fn write_file_desk_fixtures(root: &Path) {
    std::fs::write(root.join("FileHelp.bbs"), b"Use a catalogue filename.").unwrap();
    std::fs::write(root.join("LocateHelp.bbs"), b"Locate help screen.").unwrap();
    std::fs::create_dir(root.join("Public")).unwrap();
    std::fs::create_dir(root.join("Second")).unwrap();
    std::fs::write(root.join("Public").join("disk-only.txt"), b"Raw file").unwrap();
    let packet = imp_session::qwk::archive(&imp_session::qwk::Files::from([(
        "CONTENTS.TXT".into(),
        b"Fixture".to_vec(),
    )]))
    .unwrap();
    std::fs::write(root.join("Public").join("manual.zip"), packet).unwrap();
    std::fs::write(root.join("Public").join("override.zip"), b"original").unwrap();
    std::fs::write(
        root.join("Second").join("notes.txt"),
        b"A file in the second area",
    )
    .unwrap();
    std::fs::write(root.join("Second").join("binary.dat"), b"text\0binary").unwrap();
    let view = if cfg!(windows) {
        "cmd.exe /d /c type %a"
    } else {
        "cat %a"
    };
    std::fs::write(
        root.join("compress.cfg"),
        format!("Archiver Mock\n Extension MOCK\n View {view}\nEnd\n"),
    )
    .unwrap();
    std::fs::write(
        root.join("Second").join("legacy.mock"),
        b"FILE.SCR in configured archive",
    )
    .unwrap();
    std::fs::write(root.join("Second").join("override.zip"), b"override").unwrap();
}

fn upload_archive(description: &[u8]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file("FILE_ID.DIZ", zip::write::SimpleFileOptions::default())
        .unwrap();
    archive.write_all(description).unwrap();
    archive.finish().unwrap().into_inner()
}

async fn upload_zmodem_file(daemon: &Daemon, name: &str, bytes: &[u8]) -> String {
    let socket = telnet_logo(daemon.address(Transport::Telnet).unwrap())
        .await
        .0;
    let (rx, mut tx) = tokio::io::split(telnet_data(socket));
    let mut rx = tokio::io::BufReader::new(rx);
    tx.write_all(b"Ada Lovelace\r").await.unwrap();
    transfer_menu(
        &mut rx,
        &mut tx,
        &[
            ("Password: ", "analytical-engine\r"),
            ("Select an option: ", "u\r"),
            ("Start a Zmodem upload now.\r\n", ""),
        ],
    )
    .await;
    imp_xfer::zmodem::send_bytes(&mut rx, &mut tx, name, bytes, None, Duration::from_secs(10))
        .await
        .unwrap();
    let output = read_until(&mut rx, "Select an option: ").await;
    drop((rx, tx));
    tokio::time::timeout(Duration::from_secs(5), async {
        while daemon.server().nodes().in_use() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    output
}

async fn file_desk_login(daemon: &Daemon) -> TcpStream {
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    read_until(&mut client, "Select an option: ").await;
    client
}

#[tokio::test]
async fn file_desk_lists_and_scans_accessible_areas_and_persists_selection() {
    let (_root, daemon, id) = file_desk_fixture().await;
    let mut client = file_desk_login(&daemon).await;
    let titles = menu_dialog(&mut client, "t", &[]).await;
    assert!(titles.contains("manual.zip"));
    assert!(!titles.contains("disk-only.txt"));
    let raw = menu_dialog(
        &mut client,
        "r",
        &[
            ("Filename or mask", "?"),
            ("Use a catalogue filename.", "*.TXT"),
        ],
    )
    .await;
    assert!(raw.contains("disk-only.txt"));
    assert!(!raw.contains("manual.zip"));
    let archive = menu_dialog(&mut client, "c", &[("Filename or mask", "MANUAL.ZIP")]).await;
    assert!(archive.contains("CONTENTS.TXT"));
    let scan = menu_dialog(&mut client, "n", &[("New files since", "2026-01-01")]).await;
    assert!(scan.contains("manual.zip"));
    assert!(scan.contains("notes.txt"));
    assert!(!scan.contains("skip.zip"));
    assert!(!scan.contains("staff.zip"));
    let again = menu_dialog(&mut client, "n", &[("New files since", "")]).await;
    assert!(again.contains("0 file(s) found."));
    let areas = menu_dialog(
        &mut client,
        "a",
        &[
            ("File area name or number", "EXTRA"),
            ("File area name or number", "1"),
        ],
    )
    .await;
    assert!(!areas.contains("STAFF"));
    let stored = daemon
        .database()
        .read_async(move |db| users::get_active(db, id))
        .await
        .unwrap();
    assert_eq!(stored.file_area, "EXTRA.SECOND");
    assert!(stored.new_files_since.is_some());
    let titles = menu_dialog(&mut client, "t", &[]).await;
    assert!(titles.contains("notes.txt"));
    drop(client);
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn file_operations_require_sysop_access() {
    let (root, daemon, _) = file_desk_fixture().await;
    let mut client = file_desk_login(&daemon).await;
    for command in ["k", "h", "o"] {
        send_line(&mut client, command).await;
        let output = read_until(&mut client, "Select an option: ").await;
        assert!(
            output.contains("That file or file area is not available."),
            "{output}"
        );
    }
    assert!(root.path().join("Public").join("manual.zip").exists());
    let catalogued = daemon
        .database()
        .read_async(|db| {
            let area = imp_store::files::area_by_tag(db, "PUBLIC")?.unwrap();
            Ok(imp_store::files::find(db, area.id, "manual.zip")?.is_some())
        })
        .await
        .unwrap();
    assert!(catalogued);
    let audit = daemon
        .database()
        .read_async(|db| imp_store::security::audit_entries(db, None, 10))
        .await
        .unwrap();
    assert_eq!(audit.len(), 0);
    drop(client);
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn sysop_file_operations_update_disk_catalogue_and_audit() {
    let (root, daemon, id) = file_desk_fixture().await;
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.priv_level = 100;
            users::update(db, &user)
        })
        .await
        .unwrap();
    let mut client = file_desk_login(&daemon).await;

    let moved = menu_dialog(
        &mut client,
        "a",
        &[("File area name or number", "EXTRA.SECOND")],
    )
    .await;
    assert!(moved.contains("EXTRA.SECOND"), "{moved}");
    let hurl = menu_dialog(
        &mut client,
        "h",
        &[
            ("Filename or mask", "notes.txt"),
            ("Target file area", "PUBLIC"),
        ],
    )
    .await;
    assert!(
        hurl.contains("File operation completed for notes.txt."),
        "{hurl}"
    );
    assert!(!root.path().join("Second").join("notes.txt").exists());
    assert!(root.path().join("Public").join("notes.txt").exists());

    menu_dialog(&mut client, "a", &[("File area name or number", "PUBLIC")]).await;
    let overridden = menu_dialog(
        &mut client,
        "o",
        &[
            ("Filename or mask", "override.zip"),
            ("Override directory", "Second"),
        ],
    )
    .await;
    assert!(
        overridden.contains("File operation completed for override.zip."),
        "{overridden}"
    );
    let killed = menu_dialog(&mut client, "k", &[("Filename or mask", "manual.zip")]).await;
    assert!(
        killed.contains("File operation completed for manual.zip."),
        "{killed}"
    );
    assert!(!root.path().join("Public").join("manual.zip").exists());

    let audit = daemon
        .database()
        .read_async(|db| {
            let actions = imp_store::security::audit_entries(db, None, 10)?
                .into_iter()
                .map(|(_, entry)| entry.action)
                .collect::<Vec<_>>();
            let public = imp_store::files::area_by_tag(db, "PUBLIC")?.unwrap();
            let second = imp_store::files::area_by_tag(db, "EXTRA.SECOND")?.unwrap();
            let hurl = imp_store::files::find(db, public.id, "notes.txt")?.is_some()
                && imp_store::files::find(db, second.id, "notes.txt")?.is_none();
            let killed = imp_store::files::find(db, public.id, "manual.zip")?.is_none();
            let override_path = imp_store::files::find(db, public.id, "override.zip")?
                .and_then(|entry| entry.data.as_file().cloned())
                .and_then(|file| file.path);
            Ok((actions, hurl, killed, override_path))
        })
        .await
        .unwrap();
    assert!(audit.0.contains(&"file.kill".to_owned()));
    assert!(audit.0.contains(&"file.hurl".to_owned()));
    assert!(audit.0.contains(&"file.override".to_owned()));
    assert!(audit.1);
    assert!(audit.2);
    assert_eq!(audit.3.as_deref(), Some("Second"));
    drop(client);
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn file_download_sends_the_selected_file_and_updates_accounting() {
    use imp_store::files;

    let (root, daemon, id) = file_desk_fixture().await;
    std::fs::write(
        root.path().join("max.ctl"),
        std::fs::read_to_string(root.path().join("max.ctl"))
            .unwrap()
            .replace(
                "End System Section",
                "Log File transfer.log\nEnd System Section",
            ),
    )
    .unwrap();
    daemon.shutdown("restart", Duration::from_secs(1)).await;
    let daemon = Daemon::start(root.path()).await.unwrap();
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.settings.default_protocol = -6;
            users::update(db, &user)
        })
        .await
        .unwrap();
    let socket = telnet_logo(daemon.address(Transport::Telnet).unwrap())
        .await
        .0;
    let (rx, mut tx) = tokio::io::split(telnet_data(socket));
    let mut rx = tokio::io::BufReader::new(rx);
    tx.write_all(b"Ada Lovelace\r").await.unwrap();
    transfer_menu(
        &mut rx,
        &mut tx,
        &[
            ("Password: ", "analytical-engine\r"),
            ("Select an option: ", "d\r"),
            ("Filename or mask", "manual.zip\r"),
            ("Start a Zmodem download now.\r\n", ""),
        ],
    )
    .await;
    let received =
        imp_xfer::zmodem::receive(&mut rx, &mut tx, 65_536, Duration::from_secs(10), None)
            .await
            .unwrap();
    assert_eq!(received.name, "manual.zip");
    assert_eq!(qwk_member(&received.bytes, "CONTENTS.TXT"), b"Fixture");
    let menu = read_until(&mut rx, "Select an option: ").await;
    assert!(!menu.contains("The file transfer did not complete."));
    tx.write_all(b"d\r").await.unwrap();
    transfer_menu(&mut rx, &mut tx, &[("Filename or mask", "manual.zip\r")]).await;
    let refusal = read_until(&mut rx, "Select an option: ").await;
    assert!(!refusal.contains("Start a Zmodem download"), "{refusal}");
    drop((rx, tx));
    tokio::time::timeout(Duration::from_secs(5), async {
        while daemon.server().nodes().in_use() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    daemon
        .database()
        .read_async(move |db| {
            let user = users::get_active(db, id)?;
            assert_eq!(user.stats.kb_downloaded, 1);
            assert_eq!(user.stats.kb_downloaded_today, 1);
            assert_eq!(user.stats.files_downloaded, 1);
            assert_eq!(user.stats.files_downloaded_today, 1);
            let area = files::area_by_tag(db, "PUBLIC")?.unwrap();
            let file = files::find(db, area.id, "manual.zip")?.unwrap();
            assert_eq!(file.data.as_file().unwrap().download_count, 1);
            let caller = callers::for_user(db, id, 1)?.remove(0).data;
            assert_eq!(caller.files_down, 1);
            assert_eq!(caller.kb_down, 1);
            assert!(caller.flags.contains(CallerFlags::DL_LIMIT));
            Ok(())
        })
        .await
        .unwrap();
    let log = std::fs::read_to_string(root.path().join("transfer.log")).unwrap();
    assert!(log.contains("File download manual.zip (1 KB) by Ada Lovelace"));
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn file_upload_extracts_diz_and_updates_accounting() {
    use imp_store::files;

    let (root, daemon, id) = file_desk_fixture().await;
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.settings.default_protocol = -6;
            users::update(db, &user)
        })
        .await
        .unwrap();
    let bytes = upload_archive(b"Uploaded through the file desk\r\nsecond line\r\n");
    let output = upload_zmodem_file(&daemon, "new-upload.zip", &bytes).await;
    assert!(output.contains("Uploaded 1 file(s)."), "{output}");

    daemon
        .database()
        .read_async(move |db| {
            let user = users::get_active(db, id)?;
            assert_eq!(user.stats.kb_uploaded, 1);
            assert_eq!(user.stats.files_uploaded, 1);
            let area = files::area_by_tag(db, "PUBLIC")?.unwrap();
            let file = files::find(db, area.id, "new-upload.zip")?.unwrap();
            assert_eq!(
                file.data.as_file().unwrap().description,
                ["Uploaded through the file desk", "second line"]
            );
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(root.path().join("Public").join("new-upload.zip")).unwrap(),
        bytes
    );
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn file_upload_rejects_a_duplicate_in_another_area() {
    use imp_store::files::{self, EntryData, FileData};

    let (root, daemon, id) = file_desk_fixture().await;
    daemon
        .database()
        .write_async(|db| {
            let area = files::area_by_tag(db, "EXTRA.SECOND")?.unwrap();
            files::append(
                db,
                area.id,
                &EntryData::File(FileData {
                    name: "duplicate.zip".into(),
                    ..FileData::default()
                }),
            )?;
            Ok(())
        })
        .await
        .unwrap();
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.settings.default_protocol = -6;
            users::update(db, &user)
        })
        .await
        .unwrap();
    let bytes = upload_archive(b"Duplicate file description\r\n");
    let output = upload_zmodem_file(&daemon, "duplicate.zip", &bytes).await;
    assert!(
        output.contains("That file or file area is not available."),
        "{output}"
    );
    assert!(!root.path().join("Public").join("duplicate.zip").exists());
    daemon
        .database()
        .read_async(move |db| {
            let user = users::get_active(db, id)?;
            assert_eq!(user.stats.files_uploaded, 0);
            let matches = files::locate(db, "duplicate.zip")?;
            assert_eq!(matches.len(), 1);
            Ok(())
        })
        .await
        .unwrap();
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn file_upload_scan_failure_quarantines_the_staged_file() {
    let (root, daemon, id) = file_desk_fixture().await;
    let max_ctl = std::fs::read_to_string(root.path().join("max.ctl")).unwrap();
    std::fs::write(
        root.path().join("max.ctl"),
        max_ctl.replace(
            "Uses Filename_Format FileHelp",
            "Uses Filename_Format FileHelp\n Upload Check Virus missing-scan-hook",
        ),
    )
    .unwrap();
    daemon.shutdown("restart", Duration::from_secs(1)).await;
    let daemon = Daemon::start(root.path()).await.unwrap();
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.settings.default_protocol = -6;
            users::update(db, &user)
        })
        .await
        .unwrap();
    let bytes = upload_archive(b"Quarantined file description\r\n");
    let output = upload_zmodem_file(&daemon, "quarantine.zip", &bytes).await;
    assert!(
        output.contains("could not be verified and was quarantined"),
        "{output}"
    );
    let quarantined = std::fs::read_dir(root.path().join("Public"))
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".max-upload-")
        })
        .expect("failed scan keeps a hidden upload staging directory");
    assert_eq!(
        std::fs::read(quarantined.path().join("payload")).unwrap(),
        bytes
    );
    daemon
        .database()
        .read_async(move |db| {
            let user = users::get_active(db, id)?;
            assert_eq!(user.stats.files_uploaded, 0);
            Ok(())
        })
        .await
        .unwrap();
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn file_desk_locate_help_returns_to_the_search_prompt() {
    let (root, daemon, _) = file_desk_fixture().await;
    let mut client = file_desk_login(&daemon).await;
    send_line(&mut client, "l").await;
    read_until(&mut client, "Search by filename mask").await;
    send_line(&mut client, "?").await;
    let help = read_until(&mut client, "Search by filename mask").await;
    assert!(help.contains("Locate help screen."), "{help}");
    send_line(&mut client, "N?TES.*").await;
    let results = read_until(&mut client, "Select an option: ").await;
    assert!(results.contains("notes.txt"), "{results}");
    std::fs::remove_file(root.path().join("LocateHelp.bbs")).unwrap();
    send_line(&mut client, "l").await;
    read_until(&mut client, "Search by filename mask").await;
    send_line(&mut client, "?").await;
    read_until(&mut client, "Search by filename mask").await;
    send_line(&mut client, "").await;
    read_until(&mut client, "Select an option: ").await;
    drop(client);
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn file_desk_locate_and_view_respect_area_and_file_access() {
    let (_root, daemon, _) = file_desk_fixture().await;
    let mut client = file_desk_login(&daemon).await;
    let results = menu_dialog(
        &mut client,
        "l",
        &[("Search by filename mask", "EQUIPMENT")],
    )
    .await;
    assert!(
        results.contains("manual.zip") && results.contains("notes.txt"),
        "{results}"
    );
    assert!(
        !results.contains("guarded.zip") && !results.contains("staff.zip"),
        "{results}"
    );
    let results = menu_dialog(&mut client, "l", &[("Search by filename mask", "N?TES.*")]).await;
    assert!(
        results.contains("notes.txt") && results.contains("1 file(s) found."),
        "{results}"
    );
    menu_dialog(
        &mut client,
        "a",
        &[("File area name or number", "EXTRA.SECOND")],
    )
    .await;
    let text = menu_dialog(&mut client, "v", &[("Filename or mask", "notes.txt")]).await;
    assert!(text.contains("A file in the second area"));
    let preview = menu_dialog(&mut client, "w", &[("Filename or mask", "notes.txt")]).await;
    assert!(preview.contains("A file in the second area"));
    let binary = menu_dialog(&mut client, "v", &[("Filename or mask", "binary.dat")]).await;
    assert!(binary.contains("Binary files cannot be displayed as text."));
    let archive = menu_dialog(&mut client, "v", &[("Filename or mask", "legacy.mock")]).await;
    assert!(
        archive.contains("FILE.SCR in configured archive"),
        "{archive}"
    );
    let path = menu_dialog(
        &mut client,
        "v",
        &[("Filename or mask", r"..\Public\disk-only.txt")],
    )
    .await;
    assert!(path.contains("That file or file area is not available."));
    drop(client);
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

#[tokio::test]
async fn file_desk_queue_keeps_order_and_totals_across_areas_but_not_calls() {
    const QUEUE: &str = "Download queue: [A]dd [L]ist [D]elete [C]lear [Q]uit: ";
    let (root, daemon, _) = file_desk_fixture().await;
    let second = root.path().join("Second").join("notes.txt");
    std::fs::write(&second, vec![b'a'; 3841]).unwrap();
    let mut client = file_desk_login(&daemon).await;
    let added = queue_dialog(
        &mut client,
        &[
            (QUEUE, "a"),
            ("Filename or mask", "manual.zip"),
            (QUEUE, "a"),
            ("Filename or mask", "MANUAL.ZIP"),
            (QUEUE, "a"),
            ("Filename or mask", "guarded.zip"),
            (QUEUE, "q"),
        ],
    )
    .await;
    assert!(added.contains("Added to the download queue."));
    assert!(added.contains("Already in the download queue."));
    assert!(added.contains("That file or file area is not available."));
    menu_dialog(
        &mut client,
        "a",
        &[("File area name or number", "EXTRA.SECOND")],
    )
    .await;
    let list = queue_dialog(
        &mut client,
        &[
            (QUEUE, "a"),
            ("Filename or mask", "notes.txt"),
            (QUEUE, "l"),
            (QUEUE, "q"),
        ],
    )
    .await;
    let first_size = std::fs::metadata(root.path().join("Public").join("manual.zip"))
        .unwrap()
        .len();
    assert!(list.contains("1  PUBLIC / manual.zip"), "{list}");
    assert!(list.contains("2  EXTRA.SECOND / notes.txt  3841"), "{list}");
    assert!(
        list.contains(&format!(
            "Queue: {} bytes, estimated 2 s at 3840 bytes/s.",
            first_size + 3841
        )),
        "{list}"
    );
    std::fs::remove_file(second).unwrap();
    let list = queue_dialog(
        &mut client,
        &[
            (QUEUE, "l"),
            (QUEUE, "d"),
            ("Remove queue number", "1"),
            (QUEUE, "l"),
            (QUEUE, "q"),
        ],
    )
    .await;
    assert!(
        list.contains("2  offline") && list.contains("1  offline"),
        "{list}"
    );
    assert!(list.contains("Queue: 0 bytes, estimated 0 s"), "{list}");
    drop(client);
    let mut next = file_desk_login(&daemon).await;
    let list = queue_dialog(&mut next, &[(QUEUE, "l"), (QUEUE, "q")]).await;
    assert!(
        list.contains("Queue: 0 bytes") && !list.contains("offline"),
        "{list}"
    );
    drop(next);
    daemon.shutdown("done", Duration::from_secs(1)).await;
}

async fn queue_dialog(client: &mut TcpStream, answers: &[(&str, &str)]) -> String {
    send_line(client, "g").await;
    let mut output = String::new();
    for (prompt, answer) in answers {
        output.push_str(&read_until(client, prompt).await);
        send_line(client, answer).await;
    }
    output.push_str(&read_until(client, "Select an option: ").await);
    output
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
    let mut client = ssh_connect(address).await;
    assert!(client.authenticate_none("guest").await.unwrap().success());
    ssh_read_until(&mut ssh_shell(&client).await, "Name: ").await
}

async fn ssh_connect(address: SocketAddr) -> client::Handle<Client> {
    client::connect(Arc::new(client::Config::default()), address, Client)
        .await
        .unwrap()
}

async fn ssh_shell(client: &client::Handle<Client>) -> russh::Channel<client::Msg> {
    let channel = client.channel_open_session().await.unwrap();
    channel
        .request_pty(true, "xterm-256color", 80, 24, 0, 0, &[])
        .await
        .unwrap();
    channel.request_shell(true).await.unwrap();
    channel
}

async fn ssh_read_until(channel: &mut russh::Channel<client::Msg>, needle: &str) -> String {
    let mut text = Vec::new();
    let read = async {
        while !String::from_utf8_lossy(&text).contains(needle) {
            match channel.wait().await {
                Some(ChannelMsg::Data { data }) => text.extend_from_slice(&data),
                Some(_) => {}
                None => panic!(
                    "SSH closed before {needle:?}: {}",
                    String::from_utf8_lossy(&text)
                ),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(15), read)
        .await
        .unwrap();
    String::from_utf8_lossy(&text).into_owned()
}

#[tokio::test]
async fn ssh_guest_name_is_not_a_bbs_credential() {
    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        MAX_CTL.replace("SSH Guest guest", "SSH Guest Enigma"),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    add_account(&daemon).await;
    let address = daemon.address(Transport::Ssh).unwrap();
    let mut guest = ssh_connect(address).await;
    assert!(
        guest
            .authenticate_password("Enigma", "not the BBS password")
            .await
            .unwrap()
            .success()
    );
    let mut shell = ssh_shell(&guest).await;
    assert!(
        !ssh_read_until(&mut shell, "Name: ")
            .await
            .contains("Signed in.")
    );
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn ssh_password_login_with_ecdsa_and_ed25519_host_keys() {
    use russh::keys::{Algorithm, ssh_key::EcdsaCurve};

    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        MAX_CTL.replace(
            "SSH Guest guest",
            "SSH ECDSAHostKey keys\\ssh_host_ecdsa_key\n    SSH Guest guest",
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    add_account(&daemon).await;
    let address = daemon.address(Transport::Ssh).unwrap();
    for algorithm in [
        Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        },
        Algorithm::Ed25519,
    ] {
        let config = client::Config {
            preferred: russh::Preferred {
                key: vec![algorithm].into(),
                ..russh::Preferred::DEFAULT
            },
            ..client::Config::default()
        };
        let mut caller = client::connect(Arc::new(config), address, Client)
            .await
            .unwrap();
        assert!(
            caller
                .authenticate_password("Ada Lovelace", "analytical-engine")
                .await
                .unwrap()
                .success()
        );
        let mut shell = ssh_shell(&caller).await;
        ssh_read_until(&mut shell, "Signed in.").await;
        shell.data(&b"\ry"[..]).await.unwrap();
        ssh_read_until(&mut shell, "Goodbye!").await;
    }
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn ssh_account_logs_in_with_a_legacy_password_or_registered_key() {
    let system = system();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let id = add_account(&daemon).await;
    let address = daemon.address(Transport::Ssh).unwrap();
    let (private, _) =
        imp_net::ssh::load_or_generate_host_key(&system.path().join("caller_key")).unwrap();
    let fingerprint = private
        .public_key()
        .fingerprint(HashAlg::Sha256)
        .to_string();
    let key = PrivateKeyWithHashAlg::new(Arc::new(private), None);
    daemon
        .database()
        .write(|tx| {
            // The Maximus MD5 digest of "secret".
            let legacy = PasswordHash::from_stored("md5:5ebe2294ecd0e0f08eab7690d2a6ee69")?;
            users::set_password(tx, id, &legacy, "2026-01-02T00:00:00".parse().unwrap())
        })
        .unwrap();

    let mut caller = ssh_connect(address).await;
    assert!(
        !caller
            .authenticate_none("Ada Lovelace")
            .await
            .unwrap()
            .success()
    );
    assert!(
        !caller
            .authenticate_publickey("Ada Lovelace", key.clone())
            .await
            .unwrap()
            .success()
    );
    assert!(
        !caller
            .authenticate_password("Ada Lovelace", "wrong")
            .await
            .unwrap()
            .success()
    );
    assert!(
        caller
            .authenticate_password("Ada Lovelace", "SeCrEt")
            .await
            .unwrap()
            .success()
    );
    let mut shell = ssh_shell(&caller).await;
    assert!(
        !ssh_read_until(&mut shell, "Signed in.")
            .await
            .contains("Name: ")
    );
    shell.data(&b"\ry"[..]).await.unwrap();
    ssh_read_until(&mut shell, "Goodbye!").await;
    let stored = daemon
        .database()
        .read(|tx| users::get(tx, id))
        .unwrap()
        .unwrap();
    assert!(!stored.password.is_legacy());
    assert_eq!(
        stored.password_changed_at.unwrap().to_string(),
        "2026-01-02T00:00:00"
    );
    daemon
        .database()
        .write(|tx| imp_store::ssh_keys::add(tx, id, &fingerprint))
        .unwrap();

    let mut caller = ssh_connect(address).await;
    assert!(
        caller
            .authenticate_publickey("Enigma", key)
            .await
            .unwrap()
            .success()
    );
    assert!(
        !ssh_read_until(&mut ssh_shell(&caller).await, "Signed in.")
            .await
            .contains("Name: ")
    );
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn rlogin_name_never_bypasses_password_authentication() {
    for auto in [false, true] {
        let system = system();
        if auto {
            std::fs::write(
                system.path().join("max.ctl"),
                MAX_CTL.replace(
                    "End System Section",
                    "RLogin AutoLogin on\nEnd System Section",
                ),
            )
            .unwrap();
        }
        let daemon = Daemon::start(system.path()).await.unwrap();
        add_account(&daemon).await;
        let mut client = TcpStream::connect(daemon.address(Transport::RLogin).unwrap())
            .await
            .unwrap();
        client
            .write_all(b"\0client\0Enigma\0ansi/38400\0")
            .await
            .unwrap();
        read_until(&mut client, "Name: Enigma").await;
        if auto {
            client.write_all(b"\r").await.unwrap();
        } else {
            // Replace the supplied alias instead of treating it as proof of identity.
            client
                .write_all(b"\x08\x08\x08\x08\x08\x08Ada Lovelace\r")
                .await
                .unwrap();
        }
        read_until(&mut client, "Password: ").await;
        client.write_all(b"analytical-engine\r").await.unwrap();
        read_until(&mut client, "Signed in.").await;
        daemon.shutdown("Done", Duration::from_secs(2)).await;
    }
}

async fn telnet_logo(address: SocketAddr) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let text = read_until(&mut stream, "Name: ").await;
    (stream, text)
}

async fn add_account(daemon: &Daemon) -> i64 {
    let mut user = User::new(
        "Ada Lovelace",
        PasswordHash::hash("analytical-engine").unwrap(),
        "2026-01-01T00:00:00".parse().unwrap(),
    );
    user.alias = Some("Enigma".into());
    daemon
        .database()
        .write_async(move |db| users::insert(db, &user))
        .await
        .unwrap()
}

#[tokio::test]
async fn local_node_uses_bbs_login_and_menus_without_network_listeners() {
    use imp_admin::{Command, Reply};
    use imp_store::callers;

    let root = system();
    std::fs::write(
        root.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
Menu MAIN
 UsrLocal Version "" "V Local version"
 UsrRemote Version "" "R Remote version"
 Goodbye "" "G Goodbye"
End Menu
"#
        ),
    )
    .unwrap();
    let (daemon, mut client) = Daemon::start_local(root.path(), (24, 80)).await.unwrap();
    assert_eq!(daemon.listeners(), []);
    assert!(
        !root.path().join("keys").exists(),
        "no SSH key should be generated"
    );
    let user = add_account(&daemon).await;
    let name = read_until(&mut client, "Name: ").await;
    assert!(
        name.contains("Local") && !name.contains("Enable RIP graphics?"),
        "{name}"
    );
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    let menu = read_until(&mut client, "Select an option: ").await;
    assert!(
        menu.contains("Local version") && !menu.contains("Remote version"),
        "{menu}"
    );
    assert!(!menu.contains("analytical-engine"));

    let endpoint = imp_admin::Endpoint::for_system(root.path(), None).unwrap();
    let mut admin = imp_admin::connect(&endpoint).await.unwrap();
    let Reply::Nodes(nodes) = admin_request(&mut admin, 1, Command::Nodes).await else {
        panic!("expected a node snapshot");
    };
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].transport, "Local");
    assert_eq!(nodes[0].user.as_deref(), Some("Ada Lovelace"));
    assert_eq!(nodes[0].peer, "-");

    client.write_all(b"v\r").await.unwrap();
    read_until(
        &mut client,
        concat!("Imperator v", env!("CARGO_PKG_VERSION")),
    )
    .await;
    client.write_all(b"g\ry").await.unwrap();
    read_until(&mut client, "Goodbye!").await;
    let log = daemon
        .database()
        .read(|db| callers::for_user(db, user, 1))
        .unwrap();
    assert_eq!(log[0].data.transport.as_deref(), Some("local"));
    assert_eq!(log[0].data.remote_addr, None);
    assert_eq!(daemon.shutdown("Done", Duration::from_secs(2)).await, 0);
}

async fn chat_fixture(menus: &str) -> (tempfile::TempDir, Daemon) {
    let root = system();
    let config = MAX_CTL.replace("    Name Test BBS", "    Name Test BBS\n    Nodes 4");
    std::fs::write(root.path().join("max.ctl"), format!("{config}\n{menus}")).unwrap();
    let daemon = Daemon::start(root.path()).await.unwrap();
    daemon
        .database()
        .write_async(|db| {
            for (name, hidden) in [
                ("Ada Lovelace", false),
                ("Grace Hopper", false),
                ("Alan Turing", false),
                ("Hidden Caller", true),
            ] {
                let mut user = User::new(
                    name,
                    PasswordHash::hash("chat-password")?,
                    "2026-01-01T00:00:00".parse().unwrap(),
                );
                user.flags.hidden = hidden;
                "Test City".clone_into(&mut user.city);
                users::insert(db, &user)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    (root, daemon)
}

async fn chat_caller(daemon: &Daemon, name: &str) -> TcpStream {
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    client
        .write_all(format!("{name}\r").as_bytes())
        .await
        .unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"chat-password\r").await.unwrap();
    read_until(&mut client, "Select an option: ").await;
    client
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "exercise one live call through its operator workflow"
)]
async fn admin_operator_actions_are_scoped_to_the_live_call_and_audited() {
    use imp_admin::{Command as AdminCommand, Event, Message, NodeAction, Reply};

    let (root, daemon) = chat_fixture(
        r#"
Access Normal
 Level 0
End Access
Access Sysop
 Level 100
End Access
Menu MAIN
 Who_Is_On "" "W Who is on"
 Version Sysop "V Privileged"
End Menu
"#,
    )
    .await;
    let mut ada = chat_caller(&daemon, "Ada Lovelace").await;
    let mut grace = chat_caller(&daemon, "Grace Hopper").await;
    let endpoint = imp_admin::Endpoint::for_system(root.path(), None).unwrap();
    let mut admin = imp_admin::connect(&endpoint).await.unwrap();
    let session = snoop_session(&endpoint, 1).await;
    let grace_session = snoop_session(&endpoint, 2).await;
    let mut chat = imp_admin::connect(&endpoint).await.unwrap();
    assert_eq!(
        admin_request(
            &mut chat,
            1,
            AdminCommand::OperatorChat { node: 1, session }
        )
        .await,
        Reply::Subscribed
    );
    read_until(&mut ada, "The operator has joined.").await;
    chat_admin_request(
        &mut chat,
        2,
        AdminCommand::ChatLine {
            text: "Hello from admin".into(),
        },
    )
    .await;
    read_until(&mut ada, "SysOp: Hello from admin").await;
    ada.write_all(b"Hello from caller\r").await.unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(5), imp_admin::read_frame(&mut chat))
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(reply, Some(Message::Event(frame)) if frame.event == Event::OperatorLine { text: "Hello from caller".into() })
    );
    drop(chat);
    read_until(&mut ada, "Select an option: ").await;
    let before = remaining_time(&mut admin).await;
    chat_admin_request(
        &mut admin,
        2,
        AdminCommand::Operate {
            node: 1,
            session,
            action: NodeAction::Time { minutes: 5 },
        },
    )
    .await;
    let increased = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let after = remaining_time(&mut admin).await;
            if after > before + 270 {
                break after;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    chat_admin_request(
        &mut admin,
        3,
        AdminCommand::Operate {
            node: 1,
            session,
            action: NodeAction::Time { minutes: -5 },
        },
    )
    .await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if remaining_time(&mut admin).await + 270 < increased {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    chat_admin_request(
        &mut admin,
        4,
        AdminCommand::Operate {
            node: 1,
            session,
            action: NodeAction::Privilege { level: Some(100) },
        },
    )
    .await;
    let raised_menu = read_until(&mut ada, "Select an option: ").await;
    assert!(raised_menu.contains("Privileged"), "{raised_menu}");
    let user = daemon
        .database()
        .read(|db| users::find_by_name(db, "Ada Lovelace"))
        .unwrap()
        .unwrap();
    assert_eq!(user.priv_level, 0);
    chat_admin_request(
        &mut admin,
        5,
        AdminCommand::Operate {
            node: 1,
            session,
            action: NodeAction::Lockout,
        },
    )
    .await;
    read_until(&mut ada, "You have been disconnected by the SysOp.").await;
    chat_admin_request(
        &mut admin,
        6,
        AdminCommand::Operate {
            node: 2,
            session: grace_session,
            action: NodeAction::Kick,
        },
    )
    .await;
    read_until(&mut grace, "You have been disconnected by the SysOp.").await;
    assert!(
        daemon
            .database()
            .read(|db| users::get(db, user.id))
            .unwrap()
            .unwrap()
            .is_deleted()
    );
    let audit = daemon
        .database()
        .read(|db| imp_store::security::audit_entries(db, None, 50))
        .unwrap();
    for action in [
        "node.chat",
        "node.time",
        "node.privilege",
        "node.lockout",
        "node.kick",
    ] {
        assert!(
            audit.iter().any(|(_, entry)| entry.action == action),
            "{audit:?}"
        );
    }
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

async fn snoop_session(endpoint: &imp_admin::Endpoint, node: u16) -> u64 {
    let mut snoop = imp_admin::connect(endpoint).await.unwrap();
    let imp_admin::Reply::Snooping { session } =
        admin_request(&mut snoop, 1, imp_admin::Command::Snoop { node }).await
    else {
        panic!("expected snoop subscription");
    };
    session
}

async fn remaining_time(admin: &mut imp_admin::AdminStream) -> u64 {
    let imp_admin::Reply::Nodes(nodes) = admin_request(admin, 100, imp_admin::Command::Nodes).await
    else {
        panic!("expected nodes");
    };
    nodes
        .iter()
        .find(|node| node.number == 1)
        .unwrap()
        .remaining_seconds
        .unwrap()
}

#[tokio::test]
async fn admin_snoop_streams_public_keys_and_terminal_output() {
    use imp_admin::{Event, Message, SnoopData};

    let (root, daemon) = chat_fixture("Menu MAIN\n Who_Is_On \"\" \"W Who is on\"\nEnd Menu").await;
    let mut caller = chat_caller(&daemon, "Ada Lovelace").await;
    let endpoint = imp_admin::Endpoint::for_system(root.path(), None).unwrap();
    let mut admin = imp_admin::connect(&endpoint).await.unwrap();
    assert!(matches!(
        admin_request(&mut admin, 1, imp_admin::Command::Snoop { node: 1 }).await,
        imp_admin::Reply::Snooping { .. }
    ));
    caller.write_all(b"w\r").await.unwrap();
    read_until(&mut caller, "Select an option: ").await;
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut output = Vec::new();
        let mut key = false;
        while !key || !String::from_utf8_lossy(&output).contains("Who's on") {
            let Some(Message::Event(frame)) = imp_admin::read_frame(&mut admin).await.unwrap()
            else {
                panic!("expected snoop event");
            };
            match frame.event {
                Event::Snoop(SnoopData::Key { label }) => key |= label == "w",
                Event::Snoop(SnoopData::Output { bytes, .. }) => output.extend(bytes),
                event => panic!("unexpected snoop event {event:?}"),
            }
        }
    })
    .await
    .unwrap();
    drop(caller);
    tokio::time::timeout(Duration::from_secs(5), async {
        while imp_admin::read_frame(&mut admin).await.unwrap().is_some() {}
    })
    .await
    .unwrap();
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn admin_node_snapshot_includes_live_caller_and_activity() {
    let (root, daemon) = chat_fixture(
        "Menu MAIN\n File \"\" \"F File area\"\nEnd Menu\nMenu FILE\n Who_Is_On \"\" \"W Who is on\"\nEnd Menu",
    ).await;
    let mut caller = chat_caller(&daemon, "Ada Lovelace").await;
    caller.write_all(b"f\r").await.unwrap();
    read_until(&mut caller, "Select an option: ").await;
    let endpoint = imp_admin::Endpoint::for_system(root.path(), None).unwrap();
    let mut admin = imp_admin::connect(&endpoint).await.unwrap();
    let imp_admin::Reply::Nodes(nodes) =
        admin_request(&mut admin, 1, imp_admin::Command::Nodes).await
    else {
        panic!("expected nodes");
    };
    assert_eq!(nodes.len(), 1);
    let node = &nodes[0];
    assert_eq!(node.user.as_deref(), Some("Ada Lovelace"));
    assert_eq!(node.location.as_deref(), Some("Test City"));
    assert_eq!(node.activity.as_deref(), Some("File area"));
    assert!(node.remaining_seconds.is_some_and(|seconds| seconds > 0));
    assert_eq!(node.transport, "Telnet");
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn who_is_on_shows_live_activity_without_listing_hidden_callers() {
    let (_root, daemon) = chat_fixture(
        r#"
Menu MAIN
 Who_Is_On "" "W Who is on"
 File "" "F File area"
End Menu
Menu FILE
 Who_Is_On "" "W Who is on"
End Menu
"#,
    )
    .await;
    let mut ada = chat_caller(&daemon, "Ada Lovelace").await;
    let mut grace = chat_caller(&daemon, "Grace Hopper").await;
    let _hidden = chat_caller(&daemon, "Hidden Caller").await;
    grace.write_all(b"f\r").await.unwrap();
    read_until(&mut grace, "Select an option: ").await;
    ada.write_all(b"w\r").await.unwrap();
    let output = read_until(&mut ada, "Select an option: ").await;
    assert!(
        output.contains("Node 1: Ada Lovelace | At a menu | Available"),
        "{output}"
    );
    assert!(
        output.contains("Node 2: Grace Hopper | File area | Available"),
        "{output}"
    );
    assert!(!output.contains("Hidden Caller"), "{output}");
    drop(grace);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            ada.write_all(b"w\r").await.unwrap();
            if !read_until(&mut ada, "Select an option: ")
                .await
                .contains("Grace Hopper")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn private_chat_pages_accepts_exchanges_lines_and_releases_nodes() {
    let (_root, daemon) = chat_fixture(
        r#"
Menu MAIN
 Chat_Page "" "P Page"
 Chat_Pvt "" "A Answer"
 Chat_Toggle "" "T Toggle availability"
End Menu
"#,
    )
    .await;
    let mut ada = chat_caller(&daemon, "Ada Lovelace").await;
    let mut grace = chat_caller(&daemon, "Grace Hopper").await;
    let _hidden = chat_caller(&daemon, "Hidden Caller").await;
    grace.write_all(b"t\r").await.unwrap();
    let reply = read_until(&mut grace, "Select an option: ").await;
    assert!(reply.contains("no longer accepting chat pages"));
    assert!(
        daemon
            .database()
            .read(|db| users::find_by_name(db, "Grace Hopper"))
            .unwrap()
            .unwrap()
            .flags
            .chat_unavailable
    );
    for node in [1, 2, 3] {
        ada.write_all(b"p\r").await.unwrap();
        read_until(&mut ada, "Node to page").await;
        ada.write_all(format!("{node}\r").as_bytes()).await.unwrap();
        let reply = read_until(&mut ada, "Select an option: ").await;
        assert!(reply.contains("That node cannot be paged."), "{reply}");
    }
    grace.write_all(b"t\r").await.unwrap();
    let reply = read_until(&mut grace, "Select an option: ").await;
    assert!(reply.contains("now accepting chat pages"));

    for cancel in [true, false] {
        ada.write_all(b"p\r").await.unwrap();
        read_until(&mut ada, "Node to page").await;
        ada.write_all(b"2\r").await.unwrap();
        read_until(&mut ada, "Page sent.").await;
        let reply = read_until(&mut grace, "Select an option: ").await;
        assert!(
            reply.contains("Chat page from node 1 (Ada Lovelace)"),
            "{reply}"
        );
        if cancel {
            ada.write_all(b"/q\r").await.unwrap();
            read_until(&mut ada, "Select an option: ").await;
            grace.write_all(b"a\r").await.unwrap();
            let reply = read_until(&mut grace, "Select an option: ").await;
            assert!(reply.contains("There is no pending chat page."), "{reply}");
        }
    }
    grace.write_all(b"a\r").await.unwrap();
    read_until(&mut grace, "Chat connected.").await;
    read_until(&mut ada, "Chat connected.").await;
    ada.write_all(b"Hello Grace\r").await.unwrap();
    read_until(&mut grace, "Ada Lovelace: Hello Grace").await;
    grace.write_all(b"Hello Ada\r/q\r").await.unwrap();
    let reply = read_until(&mut ada, "Select an option: ").await;
    assert!(reply.contains("Grace Hopper: Hello Ada"), "{reply}");
    assert!(reply.contains("Chat ended."), "{reply}");
    let reply = read_until(&mut grace, "Select an option: ").await;
    assert!(reply.contains("Chat ended."), "{reply}");
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn chat_notifications_redraw_partial_menu_and_chat_input() {
    use imp_admin::Command as AdminCommand;

    let (root, daemon) = chat_fixture(
        r#"
Menu MAIN
 Who_Is_On "" "W Who is on"
 Chat_Page "" "P Page"
 Chat_Pvt "" "A Answer"
End Menu
"#,
    )
    .await;
    let mut ada = chat_caller(&daemon, "Ada Lovelace").await;
    let mut grace = chat_caller(&daemon, "Grace Hopper").await;
    let endpoint = imp_admin::Endpoint::for_system(root.path(), None).unwrap();
    let mut admin = imp_admin::connect(&endpoint).await.unwrap();

    grace.write_all(b"w").await.unwrap();
    read_until(&mut grace, "w").await;
    ada.write_all(b"p\r").await.unwrap();
    read_until(&mut ada, "Node to page").await;
    ada.write_all(b"2\r").await.unwrap();
    let reply = read_until(&mut grace, "Select an option: w").await;
    assert!(
        reply.contains("Chat page from node 1 (Ada Lovelace)"),
        "{reply}"
    );

    chat_admin_request(
        &mut admin,
        1,
        AdminCommand::Broadcast {
            message: "Scheduled maintenance tonight".to_owned(),
        },
    )
    .await;
    let reply = read_until(&mut grace, "Select an option: w").await;
    assert!(reply.contains("Scheduled maintenance tonight"), "{reply}");
    grace.write_all(b"\r").await.unwrap();
    let reply = read_until(&mut grace, "Select an option: ").await;
    assert!(
        reply.contains("Who's on") && reply.contains("Grace Hopper"),
        "{reply}"
    );

    grace.write_all(b"a\r").await.unwrap();
    read_until(&mut grace, "Chat connected.").await;
    read_until(&mut ada, "Chat connected.").await;
    grace.write_all(b"Hello").await.unwrap();
    read_until(&mut grace, "Hello").await;
    chat_admin_request(
        &mut admin,
        2,
        AdminCommand::Broadcast {
            message: "Network service announcement".to_owned(),
        },
    )
    .await;
    let reply = read_until(&mut grace, "> Hello").await;
    assert!(reply.contains("Network service announcement"), "{reply}");
    grace.write_all(b" Ada\r").await.unwrap();
    read_until(&mut ada, "Grace Hopper: Hello Ada").await;

    chat_admin_request(&mut admin, 3, AdminCommand::Kick { node: 1 }).await;
    read_until(&mut ada, "You have been disconnected by the SysOp.").await;
    let reply = read_until(&mut grace, "Select an option: ").await;
    assert!(reply.contains("Chat ended."), "{reply}");
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

async fn chat_admin_request(
    admin: &mut (impl AsyncRead + AsyncWrite + Unpin),
    id: u64,
    command: imp_admin::Command,
) {
    assert!(matches!(
        admin_request(admin, id, command).await,
        imp_admin::Reply::Accepted { .. }
    ));
}

async fn admin_request(
    admin: &mut (impl AsyncRead + AsyncWrite + Unpin),
    id: u64,
    command: imp_admin::Command,
) -> imp_admin::Reply {
    admin_result(admin, id, command).await.unwrap()
}

async fn admin_result(
    admin: &mut (impl AsyncRead + AsyncWrite + Unpin),
    id: u64,
    command: imp_admin::Command,
) -> Result<imp_admin::Reply, String> {
    use imp_admin::{Message, PROTOCOL_VERSION, Request, read_frame, write_frame};
    write_frame(
        admin,
        &Message::Request(Request {
            version: PROTOCOL_VERSION,
            id,
            command,
        }),
    )
    .await
    .unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(5), read_frame(admin))
        .await
        .unwrap()
        .unwrap();
    let Some(Message::Response(response)) = reply else {
        panic!("expected a response: {reply:?}");
    };
    assert_eq!(response.version, PROTOCOL_VERSION);
    assert_eq!(response.id, id);
    response.result
}

#[tokio::test]
async fn cb_chat_tracks_three_callers_and_isolates_channels() {
    let (_root, daemon) = chat_fixture(
        r#"
Menu MAIN
 Chat_CB "" "C Join a channel"
End Menu
"#,
    )
    .await;
    let mut ada = chat_caller(&daemon, "Ada Lovelace").await;
    let mut grace = chat_caller(&daemon, "Grace Hopper").await;
    let mut alan = chat_caller(&daemon, "Alan Turing").await;
    let mut hidden = chat_caller(&daemon, "Hidden Caller").await;
    for (client, input, expected) in [
        (&mut alan, "256", "Choose a channel from 1 through 255."),
        (&mut hidden, "1", "You cannot join a CB channel right now."),
    ] {
        client.write_all(b"c\r").await.unwrap();
        read_until(client, "CB channel (1-255").await;
        client
            .write_all(format!("{input}\r").as_bytes())
            .await
            .unwrap();
        let output = read_until(client, "Select an option: ").await;
        assert!(output.contains(expected), "{output}");
    }
    for (client, channel) in [(&mut ada, 1), (&mut grace, 1), (&mut alan, 255)] {
        join_chat_channel(client, channel).await;
    }

    ada.write_all(b"Channel one only\r").await.unwrap();
    read_until(&mut grace, "Ada Lovelace: Channel one only").await;
    alan.write_all(b"/w\r").await.unwrap();
    let roster = read_until(&mut alan, "Node 3: Alan Turing").await;
    assert!(!roster.contains("Ada Lovelace"), "{roster}");
    assert!(!roster.contains("Grace Hopper"), "{roster}");

    alan.write_all(b"/q\r").await.unwrap();
    read_until(&mut alan, "Select an option: ").await;
    join_chat_channel(&mut alan, 1).await;
    ada.write_all(b"/w\r").await.unwrap();
    let roster = read_until(&mut ada, "Node 3: Alan Turing").await;
    assert!(roster.contains("Node 1: Ada Lovelace"), "{roster}");
    assert!(roster.contains("Node 2: Grace Hopper"), "{roster}");

    alan.write_all(b"Everybody in channel one\r").await.unwrap();
    for client in [&mut ada, &mut grace] {
        read_until(client, "Alan Turing: Everybody in channel one").await;
    }
    grace.write_all(b"/q\r").await.unwrap();
    read_until(&mut grace, "Select an option: ").await;
    ada.write_all(b"/w\r").await.unwrap();
    let roster = read_until(&mut ada, "Node 3: Alan Turing").await;
    assert!(!roster.contains("Grace Hopper"), "{roster}");
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

async fn join_chat_channel(client: &mut TcpStream, channel: u8) {
    client.write_all(b"c\r").await.unwrap();
    read_until(client, "CB channel (1-255").await;
    client
        .write_all(format!("{channel}\r").as_bytes())
        .await
        .unwrap();
    read_until(client, &format!("Joined CB channel {channel}.")).await;
}

#[tokio::test]
async fn logoff_and_carrier_loss_record_one_call_each() {
    let system = system();
    let root = system.path();
    std::fs::write(
        root.join("max.ctl"),
        format!("{MAX_CTL}\nSession Section\n Uses ByeBye bye\nEnd Session Section\n"),
    )
    .unwrap();
    std::fs::write(root.join("bye.bbs"), b"Configured goodbye\r\n").unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    let id = add_account(&daemon).await;
    let address = daemon.address(Transport::Telnet).unwrap();

    for (count, carrier_lost) in [(1, false), (2, true)] {
        let (mut client, _) = telnet_logo(address).await;
        client.write_all(b"Enigma\r").await.unwrap();
        read_until(&mut client, "Password: ").await;
        client.write_all(b"analytical-engine\r").await.unwrap();
        read_until(&mut client, "Signed in.").await;
        let online = daemon.database().read(callers::online).unwrap();
        assert_eq!(online.len(), 1);
        assert_eq!(online[0].user_id, Some(id));
        let node = online[0].node;
        if !carrier_lost {
            client.write_all(b"\r").await.unwrap();
            read_until(&mut client, "Log off now?").await;
            client.write_all(b"n").await.unwrap();
            read_until(&mut client, "Signed in.").await;
            client.write_all(b"\ry").await.unwrap();
            let output = read_until(&mut client, "Goodbye!").await;
            assert!(output.contains("Configured goodbye"));
        }
        drop(client);
        tokio::time::timeout(Duration::from_secs(5), async {
            while daemon.server().nodes().in_use() != 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        daemon
            .database()
            .read(|db| {
                assert_eq!(callers::online(db)?, []);
                assert_eq!(callers::for_user(db, id, 10)?.len(), count);
                let last = callers::last_caller(db, Some(node))?.unwrap().data;
                assert_eq!(last.name, "Ada Lovelace");
                assert_eq!(last.transport.as_deref(), Some("telnet"));
                assert_eq!(last.user_id, Some(id));
                assert!(last.logoff_at.is_some());
                assert!(last.flags.contains(CallerFlags::LOGON));
                assert_eq!(last.flags.contains(CallerFlags::LOST_CARRIER), carrier_lost);
                let user = users::get(db, id)?.unwrap();
                assert_eq!(user.stats.times_called, last.calls);
                assert_eq!(user.stats.calls_today, last.calls);
                assert_eq!(user.last_call_at, Some(last.login_at));
                let stats = callers::node_stats(db, node)?;
                assert_eq!(stats.num_callers, last.calls);
                assert_eq!(stats.today_callers, last.calls);
                assert_eq!(stats.last_user, last.name);
                Ok(())
            })
            .unwrap();
    }

    daemon.shutdown("Done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn authenticated_call_warns_and_ends_at_subscription_expiry() {
    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!("{MAX_CTL}\nSession Section\n Uses TimeWarn timewarn\nEnd Session Section\n"),
    )
    .unwrap();
    std::fs::write(
        system.path().join("timewarn.bbs"),
        b"Configured time warning\r\n",
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let id = add_account(&daemon).await;
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    let now = jiff::ZonedDateTime::now();
    let expires = now
        .checked_add(jiff::SignedDuration::from_secs(5))
        .unwrap()
        .datetime();
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get(db, id)?.unwrap();
            user.expiry.date = Some(expires);
            user.expiry.flags = 0x01 | 0x08;
            users::update(db, &user)
        })
        .await
        .unwrap();
    client.write_all(b"analytical-engine\r").await.unwrap();
    let output = read_until(&mut client, "Configured time warning").await;
    assert!(output.contains("Signed in."));
    let output = read_until(&mut client, "subscription has expired").await;
    assert!(output.contains("Goodbye!"));
    let user = daemon
        .database()
        .read_async(move |db| users::get(db, id))
        .await
        .unwrap()
        .unwrap();
    assert!(user.is_deleted());
    assert_eq!(user.stats.times_called, 1);
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn main_commands_list_visible_users_and_post_a_private_comment() {
    let system = system();
    let root = system.path();
    std::fs::write(root.join("max.ctl"), format!(
        "{MAX_CTL}\nInclude menus.ctl\nSession Section\n Comment Area PRIVATE\nEnd Session Section\nMsgArea PRIVATE\n Style Private\nEnd MsgArea\n"
    )).unwrap();
    std::fs::write(
        root.join("menus.ctl"),
        r#"
Menu MAIN
Title Main desk
Userlist "" "L List"
Version "" "V Version"
Statistics "" "S Statistics"
Yell "" "Y Page"
Leave_Comment "" "C Comment"
Goodbye "" "G Goodbye"
End Menu
"#,
    )
    .unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    let caller_id = add_account(&daemon).await;
    daemon
        .database()
        .write_async(|db| {
            for (name, hidden) in [("Visible Caller", false), ("Hidden Caller", true)] {
                let mut user = User::new(
                    name,
                    PasswordHash::hash("test password")?,
                    "2026-01-01T00:00:00".parse().unwrap(),
                );
                user.flags.hidden = hidden;
                users::insert(db, &user)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    read_until(&mut client, "Select an option: ").await;
    for (key, what) in [
        ("l", "Visible Caller"),
        ("v", concat!("Imperator v", env!("CARGO_PKG_VERSION"))),
        ("s", "Calls: "),
        ("y", "The sysop is not available for paging."),
    ] {
        client
            .write_all(format!("{key}\r").as_bytes())
            .await
            .unwrap();
        let output = read_until(&mut client, "Select an option: ").await;
        assert!(output.contains(what), "{output}");
        assert!(!output.contains("Hidden Caller"), "{output}");
    }
    client.write_all(b"c\r").await.unwrap();
    read_until(&mut client, "Comment subject").await;
    client.write_all(b"Testing\r").await.unwrap();
    read_until(&mut client, "private comment").await;
    client
        .write_all(b"First line\rSecond line\r.\r")
        .await
        .unwrap();
    read_until(&mut client, "Saved.").await;
    let message = daemon
        .database()
        .read_async(|db| {
            let area = imp_store::messages::area_by_tag(db, "PRIVATE")?.unwrap();
            imp_store::messages::by_uid(db, area.id, 1)
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(message.data.subject, "Testing");
    assert_eq!(message.data.body, "First line\rSecond line");
    assert_eq!(message.data.to_name, "Sysop");
    assert!(
        message
            .data
            .attributes
            .contains(imp_store::messages::Attributes::PRIVATE)
    );
    client.write_all(b"g\r").await.unwrap();
    read_until(&mut client, "Log off now?").await;
    client.write_all(b"n").await.unwrap();
    read_until(&mut client, "Select an option: ").await;
    client.write_all(b"g\r").await.unwrap();
    read_until(&mut client, "Log off now?").await;
    client.write_all(b"y").await.unwrap();
    read_until(&mut client, "Goodbye!").await;
    assert_page_log(&daemon, caller_id, 1);
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn sysop_page_can_be_answered_but_expires_if_unanswered() {
    use imp_admin::{Command, Event, Message, Reply};

    let (root, daemon, mut client, caller_id) = sysop_paging_fixture().await;
    let endpoint = imp_admin::Endpoint::for_system(root.path(), None).unwrap();
    let mut admin = imp_admin::connect(&endpoint).await.unwrap();
    client.write_all(b"y\r").await.unwrap();
    read_until(&mut client, "Paging the sysop.").await;
    let first = page_id(&mut admin).await.unwrap();
    let mut chat = imp_admin::connect(&endpoint).await.unwrap();
    assert_eq!(
        admin_request(
            &mut chat,
            1,
            Command::AcceptPage {
                node: 1,
                page: first
            }
        )
        .await,
        Reply::Subscribed
    );
    read_until(&mut client, "The operator has joined.").await;
    assert_eq!(page_id(&mut admin).await, None);
    chat_admin_request(
        &mut chat,
        2,
        Command::ChatLine {
            text: "Hello from admin".into(),
        },
    )
    .await;
    read_until(&mut client, "SysOp: Hello from admin").await;
    client.write_all(b"Hello again\r").await.unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(5), imp_admin::read_frame(&mut chat))
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(reply, Some(Message::Event(frame)) if frame.event == Event::OperatorLine { text: "Hello again".into() })
    );
    drop(chat);
    read_until(&mut client, "Select an option: ").await;

    // Answering resets the quota. A stale page ID cannot answer the next page.
    client.write_all(b"y\r").await.unwrap();
    read_until(&mut client, "Paging the sysop.").await;
    let second = page_id(&mut admin).await.unwrap();
    let mut stale = imp_admin::connect(&endpoint).await.unwrap();
    assert!(
        admin_result(
            &mut stale,
            1,
            Command::AcceptPage {
                node: 1,
                page: first
            }
        )
        .await
        .is_err()
    );
    read_until(&mut client, "Please try again later.").await;
    assert_eq!(page_id(&mut admin).await, None);
    let mut expired = imp_admin::connect(&endpoint).await.unwrap();
    assert!(
        admin_result(
            &mut expired,
            1,
            Command::AcceptPage {
                node: 1,
                page: second
            }
        )
        .await
        .is_err()
    );

    // The unanswered attempt used the caller's quota, so the next request is not delivered.
    client.write_all(b"y\r").await.unwrap();
    read_until(&mut client, "The sysop is not available for paging.").await;
    assert_eq!(page_id(&mut admin).await, None);
    client.write_all(b"g\ry").await.unwrap();
    read_until(&mut client, "Goodbye!").await;
    assert_page_log(&daemon, caller_id, 3);
    let audit = daemon
        .database()
        .read(|db| imp_store::security::audit_entries(db, None, 10))
        .unwrap();
    assert_eq!(
        audit
            .iter()
            .filter(|(_, entry)| entry.action == "node.chat")
            .count(),
        1
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

async fn sysop_paging_fixture() -> (tempfile::TempDir, Daemon, TcpStream, i64) {
    let root = system();
    std::fs::write(
        root.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
Menu MAIN
 Yell "" "Y Page"
 Goodbye "" "G Goodbye"
End Menu
"#
        ),
    )
    .unwrap();
    std::fs::write(
        root.path().join("events00.bbs"),
        "Event All 00:00 24:00 bells=1 maxyell=1\n",
    )
    .unwrap();
    let misc = root.path().join("Misc");
    std::fs::create_dir(&misc).unwrap();
    std::fs::write(misc.join("NotIn.bbs"), b"\r\nPlease try again later.\r\n").unwrap();
    let daemon = Daemon::start(root.path()).await.unwrap();
    let caller_id = add_account(&daemon).await;
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    read_until(&mut client, "Select an option: ").await;
    (root, daemon, client, caller_id)
}

fn assert_page_log(daemon: &Daemon, caller_id: i64, count: u32) {
    let recent = daemon
        .database()
        .read(|db| callers::for_user(db, caller_id, 1))
        .unwrap();
    assert_eq!(recent[0].data.paged, count);
    assert!(
        recent[0]
            .data
            .flags
            .contains(CallerFlags::PAGED_AFTER_HOURS)
    );
}

async fn page_id(admin: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> Option<u64> {
    let imp_admin::Reply::Nodes(nodes) = admin_request(admin, 1, imp_admin::Command::Nodes).await
    else {
        panic!("expected nodes");
    };
    nodes
        .iter()
        .find(|node| node.number == 1)
        .and_then(|node| node.sysop_page)
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "validates the full QWK-to-REP transaction"
)]
async fn qwk_rep_import_replies_to_exported_uid_and_reports_rejects() {
    use imp_store::messages::{self, Attributes, MessageData};

    let system = system();
    std::fs::create_dir(system.path().join("Olr")).unwrap();
    std::fs::write(system.path().join("Olr").join("hello"), b"Packet welcome").unwrap();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
Reader Section
  Packet Name reader
  Work Directory Olr
  Phone Number 555-0100
  Max Messages 1
End Reader Section
MsgArea LOCAL
  Style Private
End MsgArea
Menu MAIN
  Msg_Browse "" "V Browse"
  Msg_Upload_QWK "" "U Upload replies"
End Menu
"#
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let caller = add_account(&daemon).await;
    let (area, original_uid) = daemon
        .database()
        .write_async(move |db| {
            let area = messages::ensure_area(db, "LOCAL")?;
            messages::raise_next_uid(db, area, 60)?;
            let original = messages::append(
                db,
                area,
                &MessageData {
                    from_name: "Grace Hopper".into(),
                    to_name: "Ada Lovelace".into(),
                    subject: "Original subject".into(),
                    body: "Hello".into(),
                    ..MessageData::default()
                },
            )?;
            messages::append(
                db,
                area,
                &MessageData {
                    from_name: "Grace Hopper".into(),
                    to_name: "Ada Lovelace".into(),
                    subject: "Unpacked by limit".into(),
                    body: "Second message".into(),
                    ..MessageData::default()
                },
            )?;
            messages::tag_area(db, caller, area)?;
            Ok((area, original.uid))
        })
        .await
        .unwrap();
    let (socket, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    let (rx, mut tx) = tokio::io::split(telnet_data(socket));
    let mut rx = tokio::io::BufReader::new(rx);
    tx.write_all(b"Ada Lovelace\r").await.unwrap();
    transfer_menu(
        &mut rx,
        &mut tx,
        &[
            ("Password: ", "analytical-engine\r"),
            ("Select an option: ", "v\r"),
            ("(Enter exits): ", "t\r"),
            ("Q quits): ", "\r"),
            ("(Enter exits): ", "q\r"),
            (
                "Start a Zmodem download for READER.QWK (1 message(s)) now.\r\n",
                "",
            ),
        ],
    )
    .await;
    let packet = imp_xfer::zmodem::receive(&mut rx, &mut tx, 65_536, Duration::from_secs(10), None)
        .await
        .unwrap();
    assert_eq!(packet.name, "READER.QWK");
    assert_eq!(qwk_member(&packet.bytes, "HELLO"), b"Packet welcome");
    assert!(
        String::from_utf8(qwk_member(&packet.bytes, "CONTROL.DAT"))
            .unwrap()
            .contains("555-0100")
    );
    let data = qwk_member(&packet.bytes, "MESSAGES.DAT");
    assert_eq!(
        data.len(),
        384,
        "Max Messages must leave the second message for later"
    );
    let bytes = test_rep("READER", &data[128..256], true);

    transfer_menu(
        &mut rx,
        &mut tx,
        &[
            ("Select an option: ", "u\r"),
            ("Start a Zmodem upload now.\r\n", ""),
        ],
    )
    .await;
    imp_xfer::zmodem::send_bytes(
        &mut rx,
        &mut tx,
        "reader.rep",
        &bytes,
        None,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    transfer_menu(
        &mut rx,
        &mut tx,
        &[("Offline replies: 1 posted, 1 rejected.", "")],
    )
    .await;
    daemon
        .database()
        .read_async(move |db| {
            let replies = messages::by_uid(db, area, original_uid)?
                .unwrap()
                .data
                .replies;
            assert_eq!(replies.len(), 1);
            let stored = messages::by_uid(db, area, replies[0])?.unwrap();
            assert_eq!(stored.data.reply_to_uid, Some(original_uid));
            assert_eq!(stored.data.author_id, Some(caller));
            assert_eq!(stored.data.from_name, "Ada Lovelace");
            assert_eq!(stored.data.to_name, "Grace Hopper");
            assert_eq!(stored.data.body, "An offline reply.\rSecond line.");
            assert!(stored.data.attributes.contains(Attributes::PRIVATE));
            assert_eq!(
                messages::last_read(db, caller, area)?.last_read_uid,
                original_uid
            );
            Ok(())
        })
        .await
        .unwrap();
    drop((rx, tx));
    daemon
        .shutdown("test shutdown", Duration::from_secs(1))
        .await;
}

fn qwk_member(bytes: &[u8], name: &str) -> Vec<u8> {
    use std::io::Read as _;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut file = zip.by_name(name).unwrap();
    let mut data = Vec::new();
    file.read_to_end(&mut data).unwrap();
    data
}

fn test_rep(id: &str, header: &[u8], include_reject: bool) -> Vec<u8> {
    use imp_session::qwk::{self, Files};
    let mut rep = vec![b' '; 128];
    rep[..id.len()].copy_from_slice(id.as_bytes());
    let mut reply = header.to_vec();
    reply[0] = b' ';
    reply[21..46].copy_from_slice(&header[46..71]);
    reply[46..71].copy_from_slice(b"Forged Sender            ");
    // The reader uses the packet's immutable message number as the reply reference.
    reply[108..115].copy_from_slice(&header[1..8]);
    reply[116..122].copy_from_slice(b"2     ");
    reply.extend_from_slice(b"An offline reply.\xe3Second line.");
    reply.resize(256, b' ');
    rep.extend_from_slice(&reply);
    if include_reject {
        reply[123..125].copy_from_slice(&250_u16.to_le_bytes());
        rep.extend_from_slice(&reply);
    }
    qwk::archive(&Files::from([(format!("{id}.MSG"), rep)])).unwrap()
}

async fn qwk_sftp(
    address: SocketAddr,
    user: &str,
    password: &str,
) -> (client::Handle<Client>, russh_sftp::client::SftpSession) {
    let mut client = ssh_connect(address).await;
    assert!(
        client
            .authenticate_password(user, password)
            .await
            .unwrap()
            .success()
    );
    let channel = client.channel_open_session().await.unwrap();
    channel.request_subsystem(true, "sftp").await.unwrap();
    let sftp = russh_sftp::client::SftpSession::new(channel.into_stream())
        .await
        .unwrap();
    (client, sftp)
}

async fn assert_sftp_guest_denied(ssh: SocketAddr) {
    let mut guest = ssh_connect(ssh).await;
    assert!(guest.authenticate_none("guest").await.unwrap().success());
    let mut channel = guest.channel_open_session().await.unwrap();
    channel.request_subsystem(true, "sftp").await.unwrap();
    assert!(matches!(channel.wait().await, Some(ChannelMsg::Failure)));
}

#[tokio::test]
async fn ssh_refuses_shell_commands_and_guest_scp() {
    let (_root, daemon, _caller) = file_desk_fixture().await;
    let address = daemon.address(Transport::Ssh).unwrap();
    let mut guest = ssh_connect(address).await;
    assert!(guest.authenticate_none("guest").await.unwrap().success());
    let mut guest_channel = guest.channel_open_session().await.unwrap();
    guest_channel
        .exec(true, "scp -f /PUBLIC/manual.zip")
        .await
        .unwrap();
    assert!(matches!(
        guest_channel.wait().await,
        Some(ChannelMsg::Failure)
    ));
    let mut caller = ssh_connect(address).await;
    assert!(
        caller
            .authenticate_password("Ada Lovelace", "analytical-engine")
            .await
            .unwrap()
            .success()
    );
    let mut channel = caller.channel_open_session().await.unwrap();
    for command in [
        "echo not permitted",
        "scp -r -f /PUBLIC",
        "scp -f -t /PUBLIC/manual.zip",
    ] {
        channel.exec(true, command).await.unwrap();
        assert!(matches!(channel.wait().await, Some(ChannelMsg::Failure)));
    }
    daemon
        .shutdown("test shutdown", Duration::from_secs(2))
        .await;
}

#[tokio::test]
#[ignore = "requires the OpenSSH scp client on PATH"]
async fn openssh_scp_transfers_files_in_legacy_and_sftp_modes() {
    use imp_store::files;

    for legacy in [true, false] {
        let (root, daemon, _caller) = file_desk_fixture().await;
        let address = daemon.address(Transport::Ssh).unwrap();
        let caller = register_scp_client(&daemon, root.path(), address).await;
        let payload = vec![0xD2; 96 * 1024 + 7];
        std::fs::write(root.path().join("incoming.bin"), &payload).unwrap();
        let put = openssh_scp(
            root.path(),
            address,
            legacy,
            ["incoming.bin", "127.0.0.1:/upload/PUBLIC/"],
        )
        .await;
        assert!(
            put.status.success(),
            "put (legacy={legacy}): {}",
            String::from_utf8_lossy(&put.stderr)
        );
        assert_eq!(
            std::fs::read(root.path().join("Public").join("incoming.bin")).unwrap(),
            payload
        );
        let get = openssh_scp(
            root.path(),
            address,
            legacy,
            ["127.0.0.1:/PUBLIC/incoming.bin", "outgoing.bin"],
        )
        .await;
        assert!(
            get.status.success(),
            "get (legacy={legacy}): {}",
            String::from_utf8_lossy(&get.stderr)
        );
        assert_eq!(
            std::fs::read(root.path().join("outgoing.bin")).unwrap(),
            payload
        );
        let denied = openssh_scp(
            root.path(),
            address,
            legacy,
            ["127.0.0.1:/PUBLIC/manual.zip", "blocked.zip"],
        )
        .await;
        assert!(
            !denied.status.success(),
            "limit did not block scp (legacy={legacy})"
        );
        assert!(!root.path().join("blocked.zip").exists());
        daemon
            .database()
            .read_async(move |db| {
                let user = users::get_active(db, caller)?;
                assert_eq!(
                    (user.stats.files_uploaded, user.stats.files_downloaded),
                    (1, 1)
                );
                assert_eq!((user.stats.kb_uploaded, user.stats.kb_downloaded), (97, 97));
                let area = files::area_by_tag(db, "PUBLIC")?.unwrap();
                let entry = files::find(db, area.id, "incoming.bin")?.unwrap();
                assert_eq!(entry.data.as_file().unwrap().download_count, 1);
                Ok(())
            })
            .await
            .unwrap();
        daemon
            .shutdown("test shutdown", Duration::from_secs(2))
            .await;
    }
}

async fn register_scp_client(daemon: &Daemon, root: &Path, address: SocketAddr) -> i64 {
    let (key, _) = imp_net::ssh::load_or_generate_host_key(&root.join("caller_key")).unwrap();
    let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
    let (host, _) =
        imp_net::ssh::load_or_generate_host_key(&root.join("keys").join("ssh_host_ed25519_key"))
            .unwrap();
    std::fs::write(
        root.join("known_hosts"),
        format!(
            "[127.0.0.1]:{} {}\n",
            address.port(),
            host.public_key().to_openssh().unwrap()
        ),
    )
    .unwrap();
    std::fs::write(root.join("ssh_config"), "").unwrap();
    daemon
        .database()
        .write_async(move |db| {
            let caller = User::new(
                "scp-test",
                PasswordHash::hash("unused scp password").unwrap(),
                jiff::ZonedDateTime::now().datetime(),
            );
            let id = users::insert(db, &caller)?;
            imp_store::ssh_keys::add(db, id, &fingerprint)?;
            Ok(id)
        })
        .await
        .unwrap()
}

async fn openssh_scp(
    root: &Path,
    address: SocketAddr,
    legacy: bool,
    paths: [&str; 2],
) -> std::process::Output {
    let mut command = tokio::process::Command::new("scp");
    command
        .current_dir(root)
        .kill_on_drop(true)
        .args([
            "-B",
            "-F",
            "ssh_config",
            "-o",
            "UserKnownHostsFile=known_hosts",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "IdentitiesOnly=yes",
            "-i",
            "caller_key",
            "-o",
            "User=scp-test",
            "-P",
        ])
        .arg(address.port().to_string());
    if legacy {
        command.arg("-O");
    }
    command.args(paths);
    tokio::time::timeout(Duration::from_secs(15), command.output())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn sftp_lists_and_charges_only_completed_catalogue_downloads() {
    use imp_store::files;

    let (root, daemon, caller) = file_desk_fixture().await;
    std::fs::write(
        root.path().join("Public").join("manual.zip"),
        vec![b'x'; 128 * 1024],
    )
    .unwrap();
    let (_client, sftp) = qwk_sftp(
        daemon.address(Transport::Ssh).unwrap(),
        "Ada Lovelace",
        "analytical-engine",
    )
    .await;
    let names: Vec<_> = sftp
        .read_dir("/")
        .await
        .unwrap()
        .map(|entry| entry.file_name())
        .collect();
    for name in ["PUBLIC", "EXTRA", "qwk"] {
        assert!(names.iter().any(|entry| entry.as_str() == name));
    }
    assert!(!names.iter().any(|entry| entry.as_str() == "STAFF"));
    let public = sftp
        .read_dir("/PUBLIC")
        .await
        .unwrap()
        .map(|entry| entry.file_name())
        .collect::<Vec<_>>();
    assert!(public.iter().any(|entry| entry.as_str() == "manual.zip"));
    assert!(
        !public
            .iter()
            .any(|entry| matches!(entry.as_str(), "disk-only.txt" | "guarded.zip"))
    );
    for path in ["/STAFF", "/PUBLIC/../STAFF", r"/EXTRA\SECOND"] {
        assert!(sftp.read_dir(path).await.is_err(), "{path}");
    }
    assert!(sftp.write("/PUBLIC/never.txt", b"denied").await.is_err());
    let path = "/extra/second/notes.txt";
    let mut partial = sftp.open("/PUBLIC/manual.zip").await.unwrap();
    let mut byte = [0];
    partial.read_exact(&mut byte).await.unwrap();
    partial.close().await.unwrap();
    assert_eq!(sftp.read(path).await.unwrap(), b"A file in the second area");
    assert!(
        sftp.open("/PUBLIC/manual.zip")
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("Download limit reached")
    );
    sftp.close().await.unwrap();
    let database = daemon.database().clone();
    daemon
        .shutdown("test shutdown", Duration::from_secs(2))
        .await;

    database
        .read_async(move |db| {
            let user = users::get_active(db, caller)?;
            assert_eq!(
                (
                    user.stats.files_downloaded_today,
                    user.stats.kb_downloaded_today
                ),
                (1, 1)
            );
            let last = callers::for_user(db, caller, 1)?.remove(0).data;
            assert_eq!((last.files_down, last.kb_down), (1, 1));
            assert!(last.flags.contains(CallerFlags::DL_LIMIT));
            let area = files::area_by_tag(db, "EXTRA.SECOND")?.unwrap();
            let entry = files::find(db, area.id, "notes.txt")?.unwrap();
            assert_eq!(entry.data.as_file().unwrap().download_count, 1);
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn sftp_counts_a_full_download_even_without_a_close_request() {
    let (_root, daemon, caller) = file_desk_fixture().await;
    let (_client, sftp) = qwk_sftp(
        daemon.address(Transport::Ssh).unwrap(),
        "Ada Lovelace",
        "analytical-engine",
    )
    .await;
    let mut file = sftp.open("/EXTRA/SECOND/notes.txt").await.unwrap();
    let mut data = Vec::new();
    file.read_to_end(&mut data).await.unwrap();
    assert_eq!(data, b"A file in the second area");
    sftp.close().await.unwrap();
    drop(file);
    let database = daemon.database().clone();
    daemon
        .shutdown("test shutdown", Duration::from_secs(2))
        .await;
    database
        .read_async(move |db| {
            let last = callers::for_user(db, caller, 1)?.remove(0).data;
            assert_eq!((last.files_down, last.kb_down), (1, 1));
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "checks upload and description ownership in one live session"
)]
async fn sftp_put_uses_the_shared_upload_pipeline() {
    use imp_store::files;
    use russh_sftp::protocol::OpenFlags;

    let (root, daemon, caller) = file_desk_fixture().await;
    let (_client, sftp) = qwk_sftp(
        daemon.address(Transport::Ssh).unwrap(),
        "Ada Lovelace",
        "analytical-engine",
    )
    .await;
    let areas: Vec<_> = sftp
        .read_dir("/upload")
        .await
        .unwrap()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(areas, ["PUBLIC"]);
    for path in [
        "/upload/EXTRA.SECOND/no.txt",
        "/upload/PUBLIC/../no.txt",
        "/upload/PUBLIC/notes.txt",
        "/upload/PUBLIC/unsafe.rbs",
    ] {
        assert!(
            sftp.write(path, b"must not publish").await.is_err(),
            "{path}"
        );
    }

    let bytes = upload_archive(b"SSH upload\r\nSecond line\r\n");
    let flags = OpenFlags::WRITE | OpenFlags::CREATE;
    let mut upload = sftp
        .open_with_flags("/upload/PUBLIC/packet.zip", flags)
        .await
        .unwrap();
    upload.write_all(&bytes).await.unwrap();
    let directory = root.path().join("Public");
    assert!(!directory.join("packet.zip").exists());
    tokio::time::sleep(Duration::from_millis(1100)).await;
    upload.close().await.unwrap();
    assert_eq!(std::fs::read(directory.join("packet.zip")).unwrap(), bytes);
    sftp.write("/upload/public/no-diz.txt", b"just text")
        .await
        .unwrap();
    daemon
        .database()
        .write_async(|db| {
            let other = User::new(
                "Other Caller",
                PasswordHash::hash("other password").unwrap(),
                jiff::ZonedDateTime::now().datetime(),
            );
            users::insert(db, &other)
        })
        .await
        .unwrap();
    let (_other, other) = qwk_sftp(
        daemon.address(Transport::Ssh).unwrap(),
        "Other Caller",
        "other password",
    )
    .await;
    let description = "/upload/PUBLIC/descriptions/no-diz.txt";
    assert!(other.write(description, b"Not my upload").await.is_err());
    other.close().await.unwrap();
    sftp.write(description, b"Updated description\r\n")
        .await
        .unwrap();
    assert!(sftp.write(description, b"Already described").await.is_err());
    assert!(
        sftp.write(
            "/upload/PUBLIC/descriptions/packet.zip",
            b"Already has a DIZ"
        )
        .await
        .is_err()
    );
    let mut interrupted = sftp
        .open_with_flags("/upload/PUBLIC/incomplete.txt", flags)
        .await
        .unwrap();
    interrupted.write_all(b"unfinished").await.unwrap();
    sftp.close().await.unwrap();
    drop(interrupted);
    let database = daemon.database().clone();
    daemon
        .shutdown("test shutdown", Duration::from_secs(2))
        .await;

    assert!(!directory.join("incomplete.txt").exists());
    database
        .read_async(move |db| {
            let user = users::get_active(db, caller)?;
            assert_eq!((user.stats.files_uploaded, user.stats.kb_uploaded), (2, 2));
            assert!(user.stats.minutes_added_today >= 1);
            let last = callers::for_user(db, caller, 1)?.remove(0).data;
            assert_eq!((last.files_up, last.kb_up), (2, 2));
            let area = files::area_by_tag(db, "PUBLIC")?.unwrap();
            for (name, description) in [
                ("packet.zip", vec!["SSH upload", "Second line"]),
                ("no-diz.txt", vec!["Updated description"]),
            ] {
                let file = files::find(db, area.id, name)?.unwrap();
                assert_eq!(file.data.as_file().unwrap().description, description);
            }
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn qwk_sftp_commits_complete_downloads_and_keeps_replies_account_local() {
    use imp_store::messages::{self, Attributes, MessageData};

    let system = system();
    std::fs::write(system.path().join("max.ctl"), format!(
        "{MAX_CTL}\nMsgArea LOCAL\nStyle Private\nEnd MsgArea\nMenu MAIN\nReturn \"\" \"Quit\"\nEnd Menu\n"
    )).unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let caller = add_account(&daemon).await;
    let (area, uid) = daemon
        .database()
        .write_async(move |db| {
            let stranger = User::new(
                "Test Stranger",
                PasswordHash::hash("sftp test password").unwrap(),
                jiff::ZonedDateTime::now().datetime(),
            );
            let stranger = users::insert(db, &stranger)?;
            let area = messages::ensure_area(db, "LOCAL")?;
            messages::tag_area(db, caller, area)?;
            messages::tag_area(db, stranger, area)?;
            let original = messages::append(
                db,
                area,
                &MessageData {
                    from_name: "Grace Hopper".into(),
                    to_name: "Ada Lovelace".into(),
                    subject: "Private in the packet".into(),
                    body: "Only the recipient may download this message.".into(),
                    attributes: Attributes::PRIVATE,
                    ..MessageData::default()
                },
            )?;
            Ok((area, original.uid))
        })
        .await
        .unwrap();

    let ssh = daemon.address(Transport::Ssh).unwrap();
    assert_sftp_guest_denied(ssh).await;

    let (_caller, sftp) = qwk_sftp(ssh, "Ada Lovelace", "analytical-engine").await;
    let qwk = "/qwk/MAXIMUS.QWK";
    let rep = "/qwk/MAXIMUS.REP";
    assert!(sftp.try_exists(qwk).await.unwrap());
    let never_read = sftp.open(qwk).await.unwrap();
    never_read.close().await.unwrap();
    assert_eq!(
        daemon
            .database()
            .read_async(move |db| messages::last_read(db, caller, area))
            .await
            .unwrap()
            .last_read_uid,
        0
    );
    let packet = sftp.read(qwk).await.unwrap();
    let data = qwk_member(&packet, "MESSAGES.DAT");
    assert_eq!(&data[199..220], b"Private in the packet");
    assert_eq!(
        daemon
            .database()
            .read_async(move |db| messages::last_read(db, caller, area))
            .await
            .unwrap()
            .last_read_uid,
        uid
    );
    let reply = test_rep("MAXIMUS", &data[128..256], false);

    let (_stranger, other) = qwk_sftp(ssh, "Test Stranger", "sftp test password").await;
    assert!(!other.try_exists(qwk).await.unwrap());
    assert!(other.write(qwk, &reply).await.is_err());
    assert!(other.write("/qwk/../MAXIMUS.REP", &reply).await.is_err());
    assert!(
        other
            .write(rep, &reply)
            .await
            .unwrap_err()
            .to_string()
            .contains("0 posted, 1 rejected")
    );
    sftp.write(rep, &reply).await.unwrap();
    daemon
        .database()
        .read_async(move |db| {
            let parent = messages::by_uid(db, area, uid)?.unwrap();
            assert_eq!(parent.data.replies.len(), 1);
            let message = messages::by_uid(db, area, parent.data.replies[0])?.unwrap();
            assert_eq!(message.data.author_id, Some(caller));
            assert_eq!(message.data.reply_to_uid, Some(uid));
            Ok(())
        })
        .await
        .unwrap();
    sftp.close().await.unwrap();
    other.close().await.unwrap();
    daemon
        .shutdown("test shutdown", Duration::from_secs(2))
        .await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "checks filter changes and pointer effects in one session"
)]
async fn message_browse_applies_and_clears_the_date_restriction() {
    use imp_store::messages::{self, MessageData};

    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            "{MAX_CTL}\nMsgArea LOCAL\nEnd MsgArea\n\
         Menu MAIN\nMsg_List \"\" \"L List\"\nMsg_Browse \"\" \"V Browse\"\n\
         Read_Next \"\" \"N Next\"\nMsg_Restrict \"\" \"D Date\"\n\
         Msg_Track \"\" \"T Track\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let id = add_account(&daemon).await;
    let area = daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.last_call_at = Some("2024-02-29T23:00:00".parse().unwrap());
            users::update(db, &user)?;
            let area = messages::ensure_area(db, "LOCAL")?;
            for (subject, written, arrived) in [
                (
                    "Early arrival",
                    Some("2024-03-01T00:00:00"),
                    Some("2024-02-28T23:59:59"),
                ),
                (
                    "Boundary arrival",
                    Some("2024-02-01T00:00:00"),
                    Some("2024-02-29T00:00:00"),
                ),
                ("Written fallback", Some("2024-03-01T00:00:00"), None),
                ("Undated note", None, None),
            ] {
                messages::append(
                    db,
                    area,
                    &MessageData {
                        subject: subject.into(),
                        written_at: written.map(|text| text.parse().unwrap()),
                        arrived_at: arrived.map(|text| text.parse().unwrap()),
                        ..MessageData::default()
                    },
                )?;
            }
            Ok(area)
        })
        .await
        .unwrap();

    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    assert!(
        menu_command(&mut client, "t")
            .await
            .contains("Legacy message tracking is not supported.")
    );
    let list = [("Start at message number", "1")];
    let before = menu_dialog(&mut client, "l", &list).await;
    assert!(before.contains("Early arrival") && before.contains("Undated note"));
    assert!(
        menu_dialog(&mut client, "d", &[("Earliest browse date", "L")])
            .await
            .contains("Saved.")
    );
    let restricted = menu_dialog(&mut client, "l", &list).await;
    assert!(restricted.contains("Boundary arrival") && restricted.contains("Written fallback"));
    assert!(!restricted.contains("Early arrival") && !restricted.contains("Undated note"));
    assert!(
        menu_dialog(&mut client, "d", &[("Earliest browse date", "2024-02-30")])
            .await
            .contains("Enter a valid date")
    );
    cancel_qwk_download(&mut client, "a", 2).await;
    assert!(
        menu_dialog(&mut client, "d", &[("Earliest browse date", "2024-03-01")])
            .await
            .contains("Saved.")
    );
    let read = menu_dialog(
        &mut client,
        "v",
        &[
            ("Browse areas", "c"),
            ("Messages [N]", "a"),
            ("Output [L]", "r"),
        ],
    )
    .await;
    assert!(read.contains("Written fallback") && !read.contains("Boundary arrival"));
    assert_eq!(
        daemon
            .database()
            .read_async(move |db| messages::last_read(db, id, area))
            .await
            .unwrap()
            .last_read_uid,
        0
    );
    assert!(
        menu_command(&mut client, "n")
            .await
            .contains("Early arrival"),
        "direct reading ignores the browse date"
    );
    assert!(
        menu_dialog(&mut client, "d", &[("Earliest browse date", "-")])
            .await
            .contains("Saved.")
    );
    let cleared = menu_dialog(&mut client, "l", &list).await;
    assert!(cleared.contains("Early arrival") && cleared.contains("Undated note"));
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one Telnet scenario verifies the full audit sequence"
)]
async fn sysop_editor_enforces_access_and_audits_account_changes() {
    use imp_store::{messages, password::Verification, security};

    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            "{MAX_CTL}\nAccess Normal\n Level 0\nEnd Access\nAccess Sysop\n Level 100\nEnd Access\n\
             MsgArea LOCAL\nEnd MsgArea\n\
             Menu MAIN\nUser_Editor \"\" \"E Edit user\"\n\
             Read_Next \"\" \"N Read next\"\n\
             Msg_Edit_User \"\" \"M Edit author\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let target = add_account(&daemon).await;
    daemon
        .database()
        .write_async(|db| {
            let mut operator = User::new(
                "Test Operator",
                PasswordHash::hash("operator password")?,
                "2026-01-01T00:00:00".parse().unwrap(),
            );
            operator.priv_level = 100;
            operator.msg_area = "LOCAL".into();
            users::insert(db, &operator)?;
            let area = messages::ensure_area(db, "LOCAL")?;
            messages::append(
                db,
                area,
                &messages::MessageData {
                    from_name: "Enigma".into(),
                    ..messages::MessageData::default()
                },
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let address = daemon.address(Transport::Telnet).unwrap();
    let (mut caller, _) = telnet_logo(address).await;
    menu_login(&mut caller, "Ada Lovelace", "analytical-engine").await;
    for command in ["e", "m"] {
        send_line(&mut caller, command).await;
        assert!(
            read_until(&mut caller, "Select an option: ")
                .await
                .contains("sysop access is required")
        );
    }
    drop(caller);

    let (mut operator, _) = telnet_logo(address).await;
    menu_login(&mut operator, "Test Operator", "operator password").await;
    send_line(&mut operator, "e").await;
    read_until(&mut operator, "User name, alias").await;
    send_line(&mut operator, "Enigma").await;
    read_until(&mut operator, "Field [profile").await;
    send_line(&mut operator, "city").await;
    read_until(&mut operator, "New value").await;
    send_line(&mut operator, "London").await;
    assert!(
        read_until(&mut operator, "Select an option: ")
            .await
            .contains("Saved.")
    );

    for field in ["delete", "undelete", "password"] {
        send_line(&mut operator, "e").await;
        read_until(&mut operator, "User name, alias").await;
        send_line(&mut operator, &format!("#{target}")).await;
        let account = read_until(&mut operator, "Field [profile").await;
        assert!(account.contains("Ada Lovelace"));
        assert_eq!(account.contains("deleted: yes"), field == "undelete");
        send_line(&mut operator, field).await;
        if field == "password" {
            read_until(&mut operator, "Choose a password: ").await;
            send_line(&mut operator, "new caller password").await;
            let repeat = read_until(&mut operator, "Repeat the password: ").await;
            assert!(!repeat.contains("new caller password"));
            send_line(&mut operator, "new caller password").await;
        } else {
            read_until(&mut operator, "Confirm account change").await;
            send_line(&mut operator, "y").await;
        }
        let result = read_until(&mut operator, "Select an option: ").await;
        assert!(result.contains("Saved."));
        assert!(!result.contains("new caller password"));
    }

    send_line(&mut operator, "m").await;
    read_until(&mut operator, "Message number").await;
    send_line(&mut operator, "2").await;
    assert!(
        read_until(&mut operator, "Select an option: ")
            .await
            .contains("no local account for that message author")
    );
    send_line(&mut operator, "n").await;
    assert!(
        read_until(&mut operator, "Select an option: ")
            .await
            .contains("From: Enigma")
    );
    send_line(&mut operator, "m").await;
    assert!(
        read_until(&mut operator, "Field [profile")
            .await
            .contains("Ada Lovelace")
    );
    send_line(&mut operator, "hidden").await;
    read_until(&mut operator, "New value").await;
    send_line(&mut operator, "1").await;
    assert!(
        read_until(&mut operator, "Select an option: ")
            .await
            .contains("Saved.")
    );

    let (account, audit) = daemon
        .database()
        .read_async(move |db| {
            Ok((
                users::get(db, target)?.unwrap(),
                security::audit_entries(db, None, 20)?,
            ))
        })
        .await
        .unwrap();
    assert_eq!(account.city, "London");
    assert!(account.flags.hidden);
    assert!(!account.is_deleted());
    assert!(matches!(
        account.password.verify("new caller password").unwrap(),
        Verification::Match
    ));
    let edits: Vec<_> = audit
        .iter()
        .filter(|(_, entry)| entry.action.starts_with("user."))
        .collect();
    let target = format!("#{target}");
    assert!(
        edits
            .iter()
            .all(|(_, entry)| entry.actor == "Test Operator" && entry.target == target)
    );
    assert_eq!(
        edits
            .iter()
            .map(|(_, entry)| (entry.action.as_str(), entry.detail.as_str()))
            .collect::<Vec<_>>(),
        [
            ("user.edit", "hidden"),
            ("user.password_reset", ""),
            ("user.undelete", ""),
            ("user.delete", ""),
            ("user.edit", "city")
        ]
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

async fn send_line(stream: &mut TcpStream, value: &str) {
    stream
        .write_all(format!("{value}\r").as_bytes())
        .await
        .unwrap();
}

async fn menu_command(client: &mut TcpStream, command: &str) -> String {
    send_line(client, command).await;
    read_until(client, "Select an option: ").await
}

async fn jump_to_message(client: &mut TcpStream, number: &str) -> String {
    send_line(client, "j").await;
    read_until(client, "Message number").await;
    menu_command(client, number).await
}

async fn menu_dialog(client: &mut TcpStream, command: &str, answers: &[(&str, &str)]) -> String {
    send_line(client, command).await;
    for (prompt, answer) in answers {
        read_until(client, prompt).await;
        send_line(client, answer).await;
    }
    read_until(client, "Select an option: ").await
}

async fn cancel_qwk_download(client: &mut TcpStream, criteria: &str, count: usize) {
    send_line(client, "v").await;
    for (prompt, answer) in [
        ("Browse areas", "c"),
        ("Messages [N]", criteria),
        ("Output [L]", "q"),
    ] {
        read_until(client, prompt).await;
        send_line(client, answer).await;
    }
    read_until(
        client,
        &format!("Start a Zmodem download for MAXIMUS.QWK ({count} message(s)) now."),
    )
    .await;
    let mut cancel = vec![0x18; 10];
    cancel.extend([0x08; 10]);
    client.write_all(&cancel).await.unwrap();
    let menu = read_until(client, "Select an option: ").await;
    assert!(
        menu.contains("The file transfer did not complete."),
        "{menu}"
    );
}

async fn transfer_menu<R, W>(reader: &mut R, writer: &mut W, answers: &[(&str, &str)])
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    for (prompt, answer) in answers {
        // Only consume the prompt, even when a protocol header follows in the same read.
        let mut bytes = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !bytes.ends_with(prompt.as_bytes()) {
                bytes.push(reader.read_u8().await.unwrap());
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!(
                "waiting for {prompt:?}, got {:?}",
                String::from_utf8_lossy(&bytes)
            );
        });
        if !answer.is_empty() {
            writer.write_all(answer.as_bytes()).await.unwrap();
            writer.flush().await.unwrap();
        }
    }
}

fn telnet_data(socket: TcpStream) -> tokio::io::DuplexStream {
    use imp_xfer::telnet::{TelnetDecoder, escape};
    let (mut wire_read, mut wire_write) = socket.into_split();
    let (client, bridge) = tokio::io::duplex(8192);
    let (mut inbound, mut outbound) = tokio::io::split(bridge);
    tokio::spawn(async move {
        let receive = async {
            let mut codec = TelnetDecoder::new();
            let mut buf = [0; 4096];
            let mut decoded = Vec::new();
            loop {
                let count = wire_read.read(&mut buf).await?;
                if count == 0 {
                    return outbound.shutdown().await;
                }
                decoded.clear();
                codec.decode(&buf[..count], &mut decoded);
                outbound.write_all(&decoded).await?;
            }
        };
        let send = async {
            let mut buf = [0; 4096];
            let mut framed = Vec::new();
            loop {
                let count = inbound.read(&mut buf).await?;
                if count == 0 {
                    return wire_write.shutdown().await;
                }
                framed.clear();
                escape(&buf[..count], &mut framed);
                wire_write.write_all(&framed).await?;
            }
        };
        tokio::try_join!(receive, send)
    });
    client
}

async fn download_attachment<R, W>(reader: &mut R, writer: &mut W)
where
    R: tokio::io::AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    transfer_menu(
        reader,
        writer,
        &[
            ("Select an option: ", "j\r"),
            ("Message number (Enter cancels): ", "1\r"),
            ("Start a Zmodem download now.\r\n", ""),
        ],
    )
    .await;
    let attachment = imp_xfer::zmodem::receive(reader, writer, 2048, Duration::from_secs(10), None)
        .await
        .unwrap();
    assert_eq!(attachment.name, "test.bin");
    assert_eq!(attachment.modified, Some(1_700_000_000));
    assert_eq!(
        attachment.bytes,
        (0..=255).cycle().take(2048).collect::<Vec<_>>()
    );
}

async fn upload_text_and_attach<R, W>(reader: &mut R, writer: &mut W)
where
    R: tokio::io::AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    use imp_xfer::zmodem::send_bytes;
    let limit = Duration::from_secs(10);
    transfer_menu(
        reader,
        writer,
        &[
            ("Select an option: ", "o\r"),
            ("To (Enter cancels): ", "Grace Hopper\r"),
            ("Subject (Enter cancels): ", "Transferred message\r"),
            ("Start a Zmodem upload now.\r\n", ""),
        ],
    )
    .await;
    send_bytes(
        reader,
        writer,
        "mail.txt",
        b"Uploaded\r\nsecond line",
        None,
        limit,
    )
    .await
    .unwrap();
    transfer_menu(
        reader,
        writer,
        &[
            ("Attach a file [y/N]: ", "y\r"),
            ("Start a Zmodem upload now.\r\n", ""),
        ],
    )
    .await;
    let bytes: Vec<_> = (0..=255).cycle().take(2048).collect();
    send_bytes(
        reader,
        writer,
        "test.bin",
        &bytes,
        Some(1_700_000_000),
        limit,
    )
    .await
    .unwrap();
    transfer_menu(reader, writer, &[("Saved.", "")]).await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "two transports, private downloads and export confinement"
)]
async fn message_files_transfer_between_telnet_and_ssh_and_export() {
    use imp_store::messages::{self, Attributes};

    let system = system();
    std::fs::create_dir(system.path().join("MsgText")).unwrap();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
Access Normal
  Level 0
End Access
Access Sysop
  Level 100
End Access
Matrix Section
  Message Show Private to Sysop
End Matrix Section
MsgArea LOCAL
  Style Private Attach
End MsgArea
Menu MAIN
  Msg_Upload "" "O Upload"
  Msg_Download_Attach "" "J Download"
  Msg_Xport "" "Z Export"
End Menu
"#
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let author = add_account(&daemon).await;
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, author)?;
            user.msg_area = "LOCAL".into();
            users::update(db, &user)?;
            for (name, level) in [
                ("Grace Hopper", 0),
                ("Test Operator", 100),
                ("Test Stranger", 0),
            ] {
                let mut user = User::new(
                    name,
                    PasswordHash::hash("transfer test secret").unwrap(),
                    jiff::ZonedDateTime::now().datetime(),
                );
                user.msg_area = "LOCAL".into();
                user.priv_level = level;
                users::insert(db, &user)?;
            }
            Ok(())
        })
        .await
        .unwrap();

    let telnet = daemon.address(Transport::Telnet).unwrap();
    let (socket, _) = telnet_logo(telnet).await;
    let (rx, mut tx) = tokio::io::split(telnet_data(socket));
    let mut rx = tokio::io::BufReader::new(rx);
    tx.write_all(b"Ada Lovelace\r").await.unwrap();
    transfer_menu(&mut rx, &mut tx, &[("Password: ", "analytical-engine\r")]).await;
    transfer_menu(
        &mut rx,
        &mut tx,
        &[
            ("Select an option: ", "o\r"),
            ("To (Enter cancels): ", "Grace Hopper\r"),
            ("Subject (Enter cancels): ", "Cancelled upload\r"),
            ("Start a Zmodem upload now.\r\n", ""),
        ],
    )
    .await;
    tx.write_all(&[0x18; 10]).await.unwrap();
    tx.write_all(&[0x08; 10]).await.unwrap();
    transfer_menu(
        &mut rx,
        &mut tx,
        &[("The file transfer did not complete.", "")],
    )
    .await;
    upload_text_and_attach(&mut rx, &mut tx).await;
    drop((rx, tx));
    tokio::time::timeout(Duration::from_secs(5), async {
        while daemon.server().nodes().in_use() != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    daemon
        .database()
        .read_async(move |db| {
            let area = messages::area_by_tag(db, "LOCAL")?.unwrap().id;
            assert_eq!(messages::count(db, area)?, 1);
            let posted = messages::by_number(db, area, 1)?.unwrap();
            assert_eq!(posted.data.body, "Uploaded\rsecond line");
            assert!(
                posted
                    .data
                    .attributes
                    .contains(Attributes::FILE_ATTACH | Attributes::PRIVATE)
            );
            assert_eq!(posted.data.author_id, Some(author));
            assert_eq!(
                messages::attachment(db, posted.id)?.unwrap().filename,
                "test.bin"
            );
            Ok(())
        })
        .await
        .unwrap();

    let mut socket = TcpStream::connect(telnet).await.unwrap();
    socket.write_all(&[255, 251, 0, 255, 253, 0]).await.unwrap();
    let (rx, mut tx) = tokio::io::split(telnet_data(socket));
    let mut rx = tokio::io::BufReader::new(rx);
    transfer_menu(
        &mut rx,
        &mut tx,
        &[
            ("Name: ", "Grace Hopper\r"),
            ("Password: ", "transfer test secret\r"),
        ],
    )
    .await;
    download_attachment(&mut rx, &mut tx).await;
    transfer_menu(&mut rx, &mut tx, &[("Select an option: ", "")]).await;
    drop((rx, tx));

    let mut ssh = ssh_connect(daemon.address(Transport::Ssh).unwrap()).await;
    assert!(ssh.authenticate_none("guest").await.unwrap().success());
    let (rx, mut tx) = tokio::io::split(ssh_shell(&ssh).await.into_stream());
    let mut rx = tokio::io::BufReader::new(rx);
    transfer_menu(
        &mut rx,
        &mut tx,
        &[
            ("Name: ", "Grace Hopper\r"),
            ("Password: ", "transfer test secret\r"),
        ],
    )
    .await;
    download_attachment(&mut rx, &mut tx).await;
    transfer_menu(
        &mut rx,
        &mut tx,
        &[
            ("Select an option: ", "z\r"),
            ("You do not have access", ""),
        ],
    )
    .await;
    drop((rx, tx, ssh));

    let (mut client, _) = telnet_logo(telnet).await;
    menu_login(&mut client, "Test Stranger", "transfer test secret").await;
    assert!(
        menu_dialog(&mut client, "j", &[("Message number", "1")])
            .await
            .contains("You do not have access")
    );
    drop(client);
    let (mut client, _) = telnet_logo(telnet).await;
    menu_login(&mut client, "Test Operator", "transfer test secret").await;
    for name in ["../out.txt", "out.txt", "out.txt"] {
        let response = menu_dialog(
            &mut client,
            "z",
            &[
                ("Message number", "1"),
                ("Export filename in MsgText", name),
            ],
        )
        .await;
        assert!(response.contains(if name.contains('/') {
            "not valid"
        } else {
            "Saved."
        }));
    }
    assert!(!system.path().join("out.txt").exists());
    let exported = std::fs::read_to_string(system.path().join("MsgText").join("out.txt")).unwrap();
    assert_eq!(exported.matches("Subject: Transferred message").count(), 2);
    assert_eq!(exported.matches("Uploaded\r\nsecond line").count(), 2);
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

fn prepare_lfa_system(root: &Path) -> (std::path::PathBuf, Vec<u8>) {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3");
    let system = root.join("max");
    copy_tree(&repository.join("system"), &system);
    let lab = repository.join("data/dosbox-lab");
    for name in ["USER.BBS", "USER.IDX"] {
        std::fs::copy(lab.join(name), system.join(name)).unwrap();
    }
    for entry in std::fs::read_dir(lab.join("MSG")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), system.join("Msg").join(entry.file_name())).unwrap();
        }
    }
    copy_tree(&lab.join("MSG/SDM"), &system.join("Msg/Sdm"));
    configure_lfa_system(&system);
    let bytes = write_lfa_fixture(&system);
    (system, bytes)
}

fn configure_lfa_system(system: &Path) {
    let mut ctl = std::fs::read(system.join("max.ctl")).unwrap();
    let marker = b"End System Section";
    let offset = ctl
        .windows(marker.len())
        .position(|window| window == marker)
        .unwrap();
    let settings = b"Listen Telnet 127.0.0.1:0\nPath Database Imperator.db\n";
    ctl.splice(offset..offset, settings.iter().copied());
    std::fs::write(system.join("max.ctl"), ctl).unwrap();
    let mut areas = std::fs::read(system.join("msgarea.ctl")).unwrap();
    let muf_start = areas
        .windows(b"MsgArea MUF".len())
        .position(|window| window == b"MsgArea MUF")
        .unwrap();
    let muf_end = areas[muf_start..]
        .windows(b"End MsgArea".len())
        .position(|window| window == b"End MsgArea")
        .map(|offset| muf_start + offset)
        .unwrap();
    let sysop = areas[muf_start..muf_end]
        .windows(b"Sysop".len())
        .position(|window| window == b"Sysop")
        .map(|offset| muf_start + offset)
        .unwrap();
    areas.splice(sysop..sysop + b"Sysop".len(), b"Normal".iter().copied());
    std::fs::write(system.join("msgarea.ctl"), areas).unwrap();
    let mut menus = std::fs::read(system.join("menus.ctl")).unwrap();
    let main_menu = menus
        .windows(b"Menu MAIN".len())
        .position(|window| window == b"Menu MAIN")
        .unwrap();
    let end_menu = menus[main_menu..]
        .windows(b"End Menu".len())
        .position(|window| window == b"End Menu")
        .map(|offset| main_menu + offset)
        .unwrap();
    menus.splice(
        end_menu..end_menu,
        b"Msg_Download_Attach \"\" \"J Download attachment\"\n"
            .iter()
            .copied(),
    );
    std::fs::write(system.join("menus.ctl"), menus).unwrap();
}

fn write_lfa_fixture(system: &Path) -> Vec<u8> {
    let bytes: Vec<_> = (0..=255).cycle().take(2048).collect();
    std::fs::create_dir_all(system.join("Attach")).unwrap();
    std::fs::write(system.join("Attach/test.bin"), &bytes).unwrap();
    let mut lfa = vec![0; 276 * 2];
    let record = &mut lfa[276..];
    record[..4].copy_from_slice(&1u32.to_le_bytes());
    record[4..7].copy_from_slice(b"All");
    record[40..43].copy_from_slice(b"MUF");
    record[104..108].copy_from_slice(&1u32.to_le_bytes());
    record[108..112].copy_from_slice(b"Test");
    record[144..152].copy_from_slice(b"test.bin");
    std::fs::write(system.join("Att.db"), lfa).unwrap();
    bytes
}

#[tokio::test]
async fn imported_lfa_attachment_is_downloadable_only_by_its_recipient() {
    let root = tempfile::tempdir().unwrap();
    let (system, bytes) = prepare_lfa_system(root.path());
    let database_path = system.join("Imperator.db");
    imp_import::run(
        &imp_import::Options {
            system: system.clone(),
            database: Some(database_path.clone()),
            ..imp_import::Options::default()
        },
        &mut |_| {},
    )
    .unwrap();
    let database = imp_store::Database::open(database_path).unwrap();
    database
        .write_async(|db| {
            for name in ["All", "Test Stranger"] {
                let mut user = User::new(
                    name,
                    PasswordHash::hash("imported attachment test").unwrap(),
                    "2026-01-01T00:00:00".parse().unwrap(),
                );
                user.msg_area = "MUF".into();
                user.priv_level = 30;
                users::insert(db, &user)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    let daemon = Daemon::start(&system).await.unwrap();
    let address = daemon.address(Transport::Telnet).unwrap();

    let mut socket = TcpStream::connect(address).await.unwrap();
    socket.write_all(&[255, 251, 0, 255, 253, 0]).await.unwrap();
    let (rx, mut tx) = tokio::io::split(telnet_data(socket));
    let mut rx = tokio::io::BufReader::new(rx);
    transfer_menu(
        &mut rx,
        &mut tx,
        &[
            ("What is your name: ", "All\r"),
            ("Password: ", "imported attachment test\r"),
            ("Select an option: ", "j\r"),
            ("Message number (Enter cancels): ", "1\r"),
            ("Start a Zmodem download now.\r\n", ""),
        ],
    )
    .await;
    let downloaded =
        imp_xfer::zmodem::receive(&mut rx, &mut tx, 4096, Duration::from_secs(10), None)
            .await
            .unwrap();
    assert_eq!(downloaded.name, "test.bin");
    assert_eq!(downloaded.bytes, bytes);
    transfer_menu(&mut rx, &mut tx, &[("Select an option: ", "")]).await;
    drop((rx, tx));

    let mut stranger = TcpStream::connect(address).await.unwrap();
    read_until(&mut stranger, "What is your name: ").await;
    menu_login(&mut stranger, "Test Stranger", "imported attachment test").await;
    let response = menu_dialog(
        &mut stranger,
        "j",
        &[("Message number (Enter cancels): ", "1")],
    )
    .await;
    assert!(response.contains("You do not have access"), "{response}");
    drop(stranger);
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "posts to three area types and verifies atomic netmail charging"
)]
async fn message_entry_saves_local_echo_and_netmail() {
    use imp_store::ftn::{self, ExportKind};
    use imp_store::messages::{self, Attributes};

    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
Access Normal
  Level 0
End Access
Access Sysop
  Level 100
End Access
Matrix Section
  Address 1:234/5
  Address 1:234/8
  Log EchoMail echotoss.log
  Message Edit Ask Crash Sysop
  Message Edit Ask Hold Normal
  Message Send Unlisted Normal 25
End Matrix Section
MsgArea LOCAL
  Style Alias Private
End MsgArea
MsgArea ECHO
  Style Echo Public Real
  Tag NETWORK.TEST
  Origin 1:234/9 . "Test echo origin"
End MsgArea
MsgArea NET
  Style Net Private
End MsgArea
MsgArea LOCKED
  Style ReadOnly
End MsgArea
Menu MAIN
  Msg_Enter "" "E Enter"
  Msg_Area "" "] Next area"
End Menu
Menu EDIT
  Edit_Save "" "W Write"
  Edit_Abort "" "A Abort"
  Edit_Subj "" "J Subject"
End Menu
"#
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let id = add_account(&daemon).await;
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.msg_area = "LOCAL".into();
            user.stats.netmail_credit = 25;
            users::update(db, &user)
        })
        .await
        .unwrap();
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    for (area, subject, destination) in [
        ("LOCAL", "Local note", None),
        ("ECHO", "Echo note", None),
        ("NET", "Net note", Some("234/11")),
        ("NET", "Secondary local AKA", Some("234/8")),
        ("NET", "Over balance", Some("234/11")),
    ] {
        send_line(&mut client, "e").await;
        read_until(&mut client, "To (Enter cancels)").await;
        send_line(&mut client, "Test Recipient").await;
        if let Some(destination) = destination {
            read_until(&mut client, "FTN destination").await;
            send_line(&mut client, destination).await;
        }
        read_until(&mut client, "Subject (Enter cancels)").await;
        send_line(&mut client, subject).await;
        if destination.is_some() {
            let options = read_until(&mut client, "Set Hold").await;
            assert!(!options.contains("Set Crash"));
            send_line(&mut client, "y").await;
        }
        read_until(&mut client, "Enter message text").await;
        send_line(&mut client, "Draft text").await;
        send_line(&mut client, ".").await;
        assert!(
            read_until(&mut client, "Edit command: ")
                .await
                .contains("Write")
        );
        if subject == "Over balance" {
            send_line(&mut client, "w").await;
            assert!(
                read_until(&mut client, "Edit command: ")
                    .await
                    .contains("Insufficient netmail credit.")
            );
            menu_command(&mut client, "a").await;
        } else {
            assert!(menu_command(&mut client, "w").await.contains("Saved."));
        }
        if area != "NET" {
            assert!(menu_command(&mut client, "]").await.contains("Saved."));
        }
    }
    assert!(menu_command(&mut client, "]").await.contains("Saved."));
    assert!(
        menu_command(&mut client, "e")
            .await
            .contains("You do not have access")
    );

    let (local, echo, net) = daemon
        .database()
        .read_async(move |db| {
            let mut entries = Vec::new();
            for (name, count) in [("LOCAL", 1), ("ECHO", 1), ("NET", 2)] {
                let area = messages::area_by_tag(db, name)?.unwrap().id;
                assert_eq!(messages::count(db, area)?, count);
                entries.push(messages::by_number(db, area, 1)?.unwrap());
            }
            let user = users::get_active(db, id)?;
            assert_eq!((user.stats.msgs_posted, user.stats.netmail_debit), (4, 25));
            let queued = ftn::local_exports(db)?;
            assert_eq!(
                queued
                    .iter()
                    .map(|item| (item.message_id, item.tag.as_str(), item.kind))
                    .collect::<Vec<_>>(),
                [
                    (entries[1].id, "NETWORK.TEST", ExportKind::Echo),
                    (entries[2].id, "NET", ExportKind::Netmail),
                ]
            );
            Ok((
                entries.remove(0).data,
                entries.remove(0).data,
                entries.remove(0).data,
            ))
        })
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(system.path().join("echotoss.log")).unwrap(),
        b"NETWORK.TEST\r\nNET\r\n"
    );
    assert_eq!(local.from_name, "Enigma");
    assert_eq!(local.author_id, Some(id));
    assert_eq!(local.body, "Draft text");
    assert!(local.attributes.contains(Attributes::PRIVATE));
    assert_eq!(local.kludges, [] as [String; 0]);
    assert_eq!(echo.from_name, "Ada Lovelace");
    assert_eq!(echo.orig.unwrap().to_string(), "1:234/9");
    assert_eq!(net.dest.unwrap().to_string(), "1:234/11");
    assert!(
        net.attributes
            .contains(Attributes::PRIVATE | Attributes::HOLD)
    );
    assert!(!net.attributes.contains(Attributes::CRASH));
    for (area, address) in [(&echo.body, "1:234/9"), (&net.body, "1:234/5")] {
        assert!(area.contains("\r--- Imperator\r * Origin: "));
        assert!(area.ends_with(&format!("({address})")));
    }
    assert!(echo.kludges[0].starts_with("MSGID: 1:234/9 "));
    assert!(net.kludges[0].starts_with("MSGID: 1:234/5 "));
    assert_ne!(
        echo.kludges[0].split_whitespace().last(),
        net.kludges[0].split_whitespace().last()
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn editor_menu_commands_change_the_draft_header_and_body() {
    use imp_store::messages::{self, Attributes};

    let system = system();
    std::fs::create_dir(system.path().join("MsgText")).unwrap();
    std::fs::write(system.path().join("MsgText").join("extra.txt"), "from disk").unwrap();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            "{MAX_CTL}\nAccess Sysop\n Level 100\nEnd Access\n\
             MsgArea LOCAL\n Style Public Private Anonymous\nEnd MsgArea\n\
             Menu MAIN\n Msg_Enter \"\" \"E Enter\"\nEnd Menu\n\
             Menu EDIT\n Edit_Continue \"\" \"C Continue\"\n Edit_Insert \"\" \"I Insert\"\n\
             Edit_To \"\" \"T To\"\n Edit_From \"\" \"F From\"\n Edit_Subj \"\" \"J Subject\"\n\
             Edit_Handling \"\" \"H Handling\"\n Read_DiskFile \"\" \"R Read\"\n\
             Edit_Save \"\" \"S Save\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let id = add_account(&daemon).await;
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.priv_level = 100;
            user.msg_area = "LOCAL".into();
            users::update(db, &user)
        })
        .await
        .unwrap();
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    for (answer, prompt) in [
        ("e", "Pseudonym"),
        ("", "To (Enter cancels)"),
        ("Old Recipient", "Subject (Enter cancels)"),
        ("Old subject", "Private message"),
        ("n", "Enter message text"),
        ("first", "2: "),
        (".", "Edit command: "),
        ("c", "2: "),
        ("third", "3: "),
        (".", "Edit command: "),
        ("i", "Line number"),
        ("2", "Line text"),
        ("second", "Edit command: "),
        ("t", "To (Enter cancels)"),
        ("New Recipient", "Edit command: "),
        ("f", "From (Enter cancels)"),
        ("A Stranger", "Edit command: "),
        ("j", "Subject (Enter cancels)"),
        ("New subject", "Edit command: "),
        ("h", "Private message"),
        ("y", "Edit command: "),
        ("r", "Text filename in MsgText"),
        ("extra.txt", "Edit command: "),
    ] {
        send_line(&mut client, answer).await;
        read_until(&mut client, prompt).await;
    }
    assert!(menu_command(&mut client, "s").await.contains("Saved."));
    let saved = daemon
        .database()
        .read_async(|db| {
            let area = messages::area_by_tag(db, "LOCAL")?.unwrap().id;
            Ok(messages::by_number(db, area, 1)?.unwrap().data)
        })
        .await
        .unwrap();
    assert_eq!(saved.to_name, "New Recipient");
    assert_eq!(saved.from_name, "A Stranger");
    assert_eq!(saved.subject, "New subject");
    assert_eq!(saved.body, "first\rsecond\rthird\rfrom disk");
    assert!(saved.attributes.contains(Attributes::PRIVATE));
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn cls_and_press_enter_clear_the_screen_and_wait() {
    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            "{MAX_CTL}\nMenu MAIN\n Chg_Video \"\" \"V Video\"\n Cls \"\" \"C Clear\"\n \
             Press_Enter \"\" \"P Pause\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    add_account(&daemon).await;
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    assert!(!menu_command(&mut client, "c").await.contains("\u{1b}[2J"));
    menu_dialog(&mut client, "v", &[("Video [", "ANSI")]).await;
    assert!(menu_command(&mut client, "c").await.contains("\u{1b}[2J"));
    send_line(&mut client, "p").await;
    read_until(&mut client, "Press Enter to continue.").await;
    send_line(&mut client, "").await;
    read_until(&mut client, "Select an option: ").await;
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn message_bored_wraps_lists_edits_and_saves_the_draft() {
    use imp_store::messages;

    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            "{MAX_CTL}\nMsgArea LOCAL\n Style Public\nEnd MsgArea\n\
             Menu MAIN\n Msg_Enter \"\" \"E Enter\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    add_account(&daemon).await;
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    send_line(&mut client, "e").await;
    read_until(&mut client, "To (Enter cancels)").await;
    send_line(&mut client, "All").await;
    read_until(&mut client, "Subject (Enter cancels)").await;
    send_line(&mut client, "Test editing").await;
    read_until(&mut client, "1: ").await;
    let first = "x".repeat(72);
    send_line(&mut client, &format!("{first} original word")).await;
    read_until(&mut client, "3: ").await;
    send_line(&mut client, "delete me").await;
    send_line(&mut client, "delete me too").await;
    send_line(&mut client, "").await;
    read_until(&mut client, "Edit command: ").await;
    send_line(&mut client, "l").await;
    let listed = read_until(&mut client, "Edit command: ").await;
    assert!(listed.contains("Subject: Test editing"));
    assert!(listed.contains("2: original word"));

    for (prompt, answer) in [
        ("Line number", "2"),
        ("Find text", "ORIGINAL"),
        ("Line text", "updated"),
    ] {
        if prompt == "Line number" {
            send_line(&mut client, "e").await;
        }
        read_until(&mut client, prompt).await;
        send_line(&mut client, answer).await;
    }
    read_until(&mut client, "Edit command: ").await;
    send_line(&mut client, "d").await;
    read_until(&mut client, "Line number").await;
    send_line(&mut client, "3").await;
    read_until(&mut client, "Last line").await;
    send_line(&mut client, "4").await;
    read_until(&mut client, "Edit command: ").await;
    send_line(&mut client, "?").await;
    assert!(
        read_until(&mut client, "Edit command: ")
            .await
            .contains("Delete takes a range")
    );
    assert!(menu_command(&mut client, "s").await.contains("Saved."));
    let body = daemon
        .database()
        .read_async(|db| {
            let area = messages::area_by_tag(db, "LOCAL")?.unwrap();
            Ok(messages::by_number(db, area.id, 1)?.unwrap().data.body)
        })
        .await
        .unwrap();
    assert_eq!(body, format!("{first}\rupdated word"));
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the same live session exercises a reply chain and its subsequent mutation"
)]
async fn message_actions_preserve_threads_and_enforce_ownership() {
    use imp_store::messages::{self, Attributes, MessageData};

    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            r#"{MAX_CTL}
Access Normal
  Level 0
End Access
Access Sysop
  Level 100
End Access
MsgArea LOCAL
  Style Public
End MsgArea
MsgArea OTHER
  Style Public
End MsgArea
MsgArea SECRET
  ACS Sysop
  Style Public
End MsgArea
Menu MAIN
  Read_Individual "" "J Jump"
  Msg_Reply "" "Y Reply"
  Msg_Reply_Area . "" "R Reply elsewhere"
  Msg_Forward "" "F Forward"
  Msg_Change "" "C Change"
  Msg_Kill "" "K Kill"
  Msg_Hurl "" "H Move"
  Msg_Unreceive "" "U Unreceive"
End Menu
"#
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let id = add_account(&daemon).await;
    let (area, source, impostor) = daemon
        .database()
        .write_async(move |db| {
            let area = messages::ensure_area(db, "LOCAL")?;
            messages::ensure_area(db, "OTHER")?;
            let other = User::new(
                "Grace Hopper",
                PasswordHash::hash("test password").unwrap(),
                "2026-01-01T00:00:00".parse().unwrap(),
            );
            let other_id = users::insert(db, &other)?;
            let source = messages::append(
                db,
                area,
                &MessageData {
                    author_id: Some(other_id),
                    from_name: other.name,
                    to_name: "Ada Lovelace".into(),
                    subject: "Original subject".into(),
                    body: "Original body".into(),
                    ..MessageData::default()
                },
            )?;
            let impostor = messages::append(
                db,
                area,
                &MessageData {
                    author_id: Some(other_id),
                    from_name: "Ada Lovelace".into(),
                    to_name: "All".into(),
                    subject: "A displayed name is not ownership".into(),
                    body: "Other body".into(),
                    ..MessageData::default()
                },
            )?;
            Ok((area, source, impostor))
        })
        .await
        .unwrap();

    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    assert!(
        jump_to_message(&mut client, "2")
            .await
            .contains("Other body")
    );
    for command in ["c", "k", "u"] {
        assert!(
            menu_command(&mut client, command)
                .await
                .contains("You do not have access")
        );
    }
    assert!(
        jump_to_message(&mut client, "1")
            .await
            .contains("Original body")
    );
    assert!(menu_command(&mut client, "u").await.contains("Saved."));
    let current = daemon
        .database()
        .read_async(move |db| Ok(messages::by_uid(db, area, source.uid)?.unwrap()))
        .await
        .unwrap();
    assert!(!current.data.attributes.contains(Attributes::RECEIVED));

    send_line(&mut client, "y").await;
    read_until(&mut client, "Enter message text").await;
    send_line(&mut client, "A reply").await;
    send_line(&mut client, ".").await;
    read_until(&mut client, "Edit command: ").await;
    send_line(&mut client, "q").await;
    read_until(&mut client, "Edit command: ").await;
    assert!(menu_command(&mut client, "s").await.contains("Saved."));
    let reply = daemon
        .database()
        .read_async(move |db| {
            let original = messages::by_uid(db, area, source.uid)?.unwrap();
            assert_eq!(original.data.replies.len(), 1);
            Ok(messages::by_uid(db, area, original.data.replies[0])?.unwrap())
        })
        .await
        .unwrap();
    assert_eq!(reply.data.reply_to_uid, Some(source.uid));
    assert_eq!(reply.data.to_name, "Grace Hopper");
    assert_eq!(reply.data.body, "A reply\rGH> Original body");

    assert!(
        menu_dialog(&mut client, "r", &[("Destination area", "SECRET")])
            .await
            .contains("You do not have access")
    );
    assert!(
        menu_dialog(
            &mut client,
            "r",
            &[
                ("Destination area", "OTHER"),
                ("Enter message text", "A cross-area reply"),
                ("2: ", "."),
                ("Edit command: ", "s"),
            ]
        )
        .await
        .contains("Saved.")
    );
    assert!(
        menu_dialog(
            &mut client,
            "f",
            &[
                ("To (Enter cancels)", "Another user"),
                ("Enter message text", "."),
                ("Edit command: ", "s"),
            ]
        )
        .await
        .contains("Saved.")
    );

    assert!(
        jump_to_message(&mut client, &reply.number.to_string())
            .await
            .contains("A reply")
    );
    assert!(
        menu_dialog(
            &mut client,
            "c",
            &[
                ("Enter message text", "Added through change"),
                ("4: ", "."),
                ("Edit command: ", "s"),
            ]
        )
        .await
        .contains("Saved.")
    );
    let reply_uid = reply.uid;
    let edited = daemon
        .database()
        .read_async(move |db| Ok(messages::by_uid(db, area, reply_uid)?.unwrap().data))
        .await
        .unwrap();
    assert_eq!(edited.author_id, Some(id));
    assert_eq!(edited.reply_to_uid, Some(source.uid));
    assert!(edited.body.ends_with("\rAdded through change"));

    jump_to_message(&mut client, "1").await;
    assert!(
        menu_dialog(&mut client, "h", &[("Destination area", "OTHER")])
            .await
            .contains("Saved.")
    );
    daemon
        .database()
        .read_async(move |db| {
            assert!(messages::by_uid(db, area, source.uid)?.is_none());
            assert!(messages::by_uid(db, area, impostor.uid)?.is_some());
            assert!(
                messages::by_uid(db, area, reply_uid)?
                    .unwrap()
                    .data
                    .reply_to_uid
                    .is_none()
            );
            let other = messages::area_by_tag(db, "OTHER")?.unwrap().id;
            let cross = messages::by_number(db, other, 1)?.unwrap().data;
            assert_eq!(cross.body, "A cross-area reply");
            assert_eq!(cross.reply_to_uid, None);
            let moved = messages::by_number(db, other, 2)?.unwrap().data;
            assert_eq!(moved.body, "Original body");
            assert_eq!(moved.replies, [] as [u32; 0]);
            let forwarded = messages::by_number(db, area, 4)?.unwrap().data;
            assert!(
                forwarded.body.contains("Forwarded message")
                    && forwarded.body.ends_with("Original body")
            );
            Ok(())
        })
        .await
        .unwrap();
    jump_to_message(&mut client, &reply.number.to_string()).await;
    assert!(
        menu_dialog(&mut client, "k", &[("Delete this message", "y")])
            .await
            .contains("Saved.")
    );
    assert!(
        daemon
            .database()
            .read_async(move |db| messages::by_uid(db, area, reply_uid))
            .await
            .unwrap()
            .is_none()
    );
    let private = daemon
        .database()
        .write_async(move |db| {
            messages::append(
                db,
                area,
                &MessageData {
                    to_name: "Ada Lovelace".into(),
                    from_name: "Grace Hopper".into(),
                    subject: "Private source".into(),
                    body: "Private text".into(),
                    attributes: Attributes::PRIVATE,
                    ..MessageData::default()
                },
            )
        })
        .await
        .unwrap();
    jump_to_message(&mut client, &private.number.to_string()).await;
    assert!(
        menu_command(&mut client, "f")
            .await
            .contains("You do not have access")
    );
    assert!(
        menu_command(&mut client, "y")
            .await
            .contains("You do not have access")
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "tests the browse scopes and options on a shared multi-area fixture"
)]
async fn message_browse_filters_lists_reads_and_tags_50_areas() {
    use imp_store::messages::{self, Attributes, MessageData};
    use std::fmt::Write as _;

    let system = system();
    let mut config = format!(
        "{MAX_CTL}\nAccess Normal\n Level 0\nEnd Access\nAccess Sysop\n Level 100\nEnd Access\n"
    );
    for index in 0..50 {
        writeln!(config, "MsgArea B{index:02}\nEnd MsgArea").unwrap();
    }
    config.push_str(
        r#"
MsgArea Hidden
    Style Hidden
End MsgArea
MsgArea Secret
    ACS Sysop
End MsgArea
MsgArea Skip
    Style NoMailCheck
End MsgArea
Menu MAIN
    Msg_Browse "" "V Browse"
    Msg_List "" "L List"
    Msg_Scan "" "S Scan"
    Msg_Inquire "" "I Inquire"
    Msg_Checkmail "" "K Check mail"
    Msg_Tag "" "T Tags"
End Menu
"#,
    );
    std::fs::write(system.path().join("max.ctl"), config).unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let id = add_account(&daemon).await;
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.flags.more_prompt = false;
            user.msg_area = "B00".into();
            users::update(db, &user)?;
            for index in 0..50 {
                let area = messages::ensure_area(db, &format!("B{index:02}"))?;
                let entry = messages::append(
                    db,
                    area,
                    &MessageData {
                        from_name: "Public Author".into(),
                        subject: format!("Area title {index:02}"),
                        body: "Mixed-Case needle".into(),
                        ..MessageData::default()
                    },
                )?;
                if index == 0 {
                    messages::mark_read(db, id, area, entry.uid)?;
                } else if index <= 20 {
                    messages::append(
                        db,
                        area,
                        &MessageData {
                            subject: format!("Second title {index:02}"),
                            ..MessageData::default()
                        },
                    )?;
                }
            }
            let area = messages::ensure_area(db, "B00")?;
            for (to, subject, attributes) in [
                ("Test Other", "Private secret", Attributes::PRIVATE),
                ("ENIGMA", "Unread personal", Attributes::PRIVATE),
                (
                    "Enigma",
                    "Already received",
                    Attributes::PRIVATE | Attributes::RECEIVED,
                ),
            ] {
                messages::append(
                    db,
                    area,
                    &MessageData {
                        from_name: "Test Author".into(),
                        to_name: to.into(),
                        subject: subject.into(),
                        body: format!("Full body: {subject}"),
                        attributes,
                        ..MessageData::default()
                    },
                )?;
            }
            for tag in ["Hidden", "Secret", "Skip"] {
                let area = messages::ensure_area(db, tag)?;
                messages::append(
                    db,
                    area,
                    &MessageData {
                        to_name: "Enigma".into(),
                        subject: format!("{tag} area message"),
                        attributes: Attributes::PRIVATE,
                        ..MessageData::default()
                    },
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();

    let address = daemon.address(Transport::Telnet).unwrap();
    let (mut client, _) = telnet_logo(address).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    send_line(&mut client, "v").await;
    read_until(&mut client, "Browse areas").await;
    send_line(&mut client, "a").await;
    read_until(&mut client, "Messages [N]").await;
    send_line(&mut client, "a").await;
    read_until(&mut client, "Output [L]").await;
    let start = std::time::Instant::now();
    let listing = tokio::time::timeout(Duration::from_secs(1), menu_command(&mut client, "l"))
        .await
        .expect("browse over 50 areas must complete in under one second");
    eprintln!("50-area live browse: {:?}", start.elapsed());
    for index in 0..50 {
        assert!(listing.contains(&format!("B{index:02} #1")));
        if (1..=20).contains(&index) {
            assert_eq!(listing.matches(&format!("B{index:02} #2")).count(), 1);
        }
    }
    for secret in [
        "Private secret",
        "Hidden area message",
        "Secret area message",
        "Full body",
    ] {
        assert!(!listing.contains(secret));
    }

    let current_new = menu_dialog(
        &mut client,
        "v",
        &[
            ("Browse areas", "c"),
            ("Messages [N]", "n"),
            ("Output [L]", "l"),
        ],
    )
    .await;
    assert!(current_new.contains("Unread personal"));
    assert!(!current_new.contains("Area title 00"));
    assert!(!current_new.contains("Area title 01"));
    let from = menu_dialog(&mut client, "l", &[("Start at message number", "4")]).await;
    assert!(from.contains("Already received") && !from.contains("Unread personal"));
    let inquire = menu_dialog(
        &mut client,
        "i",
        &[("Search in", "b"), ("Search text", "CASE NEEDLE")],
    )
    .await;
    assert!(inquire.contains("Area title 00") && !inquire.contains("Area title 01"));
    let private = menu_dialog(
        &mut client,
        "v",
        &[
            ("Browse areas", "a"),
            ("Messages [N]", "s"),
            ("Search in", "s"),
            ("Search text", "Private secret"),
            ("Output [L]", "l"),
        ],
    )
    .await;
    assert!(private.contains("No matching message."));
    cancel_qwk_download(&mut client, "y", 1).await;
    let scan = menu_command(&mut client, "s").await;
    assert!(scan.contains("Unread personal") && !scan.contains("Already received"));
    assert!(!scan.contains("Skip area message") && !scan.contains("Full body"));

    send_line(&mut client, "t").await;
    read_until(&mut client, "Toggle area tag").await;
    send_line(&mut client, "B01").await;
    assert!(
        read_until(&mut client, "Toggle area tag")
            .await
            .contains("Tagged B01.")
    );
    send_line(&mut client, "?").await;
    assert!(
        read_until(&mut client, "Toggle area tag")
            .await
            .contains("* B01")
    );
    send_line(&mut client, "B01").await;
    assert!(
        read_until(&mut client, "Toggle area tag")
            .await
            .contains("Untagged B01.")
    );
    send_line(&mut client, "B01").await;
    read_until(&mut client, "Toggle area tag").await;
    menu_command(&mut client, "").await;
    drop(client);
    let (mut client, _) = telnet_logo(address).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    let tagged = menu_dialog(
        &mut client,
        "v",
        &[
            ("Browse areas", "t"),
            ("Messages [N]", "f"),
            ("Start at message number", "1"),
            ("Output [L]", "r"),
        ],
    )
    .await;
    assert!(tagged.contains("Area title 01") && tagged.contains("Mixed-Case needle"));
    assert!(!tagged.contains("Area title 00") && !tagged.contains("Area title 02"));
    let mail = menu_command(&mut client, "k").await;
    assert!(mail.contains("Full body: Unread personal"));
    assert!(!mail.contains("Skip area message"));
    assert!(
        menu_command(&mut client, "s")
            .await
            .contains("No matching message.")
    );
    send_line(&mut client, "t").await;
    read_until(&mut client, "Toggle area tag").await;
    send_line(&mut client, "-").await;
    read_until(&mut client, "Toggle area tag").await;
    menu_command(&mut client, "").await;
    assert_eq!(
        daemon
            .database()
            .read_async(move |db| messages::tagged_areas(db, id))
            .await
            .unwrap(),
        []
    );
    assert_eq!(
        daemon
            .database()
            .read_async(move |db| users::get_active(db, id))
            .await
            .unwrap()
            .msg_area,
        "B00"
    );
    let pointers = daemon
        .database()
        .read_async(move |db| {
            let current = messages::area_by_tag(db, "B00")?.unwrap().id;
            let tagged = messages::area_by_tag(db, "B01")?.unwrap().id;
            let other = messages::area_by_tag(db, "B02")?.unwrap().id;
            Ok([
                messages::last_read(db, id, current)?.last_read_uid,
                messages::last_read(db, id, tagged)?.last_read_uid,
                messages::last_read(db, id, other)?.last_read_uid,
            ])
        })
        .await
        .unwrap();
    assert_eq!(
        pointers,
        [1, 2, 0],
        "only the tagged, unrestricted browse read advances"
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "checks pointer movement against the same caller and database"
)]
async fn message_reader_resumes_pointers_across_area_changes_and_reconnects() {
    use imp_store::messages::{self, LastRead, MessageData};

    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            "{MAX_CTL}\nMsgArea ONE\n Style Echo\nEnd MsgArea\nMsgArea TWO\nEnd MsgArea\n\
         Menu MAIN\nRead_Next \"\" \"N Next\"\nRead_Previous \"\" \"P Previous\"\n\
         Msg_Current \"\" \"C Current\"\nRead_Individual \"\" \"J Jump\"\n\
         Read_Nonstop \"\" \"T Nonstop\"\nSame_Direction \"\" \"S Same direction\"\n\
         Msg_Area \"\" \"] Next area\"\nMsg_Area \"\" \"[ Previous area\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let id = add_account(&daemon).await;
    let (one, two) = daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.msg_area = "ONE".into();
            users::update(db, &user)?;
            let one = messages::ensure_area(db, "ONE")?;
            let two = messages::ensure_area(db, "TWO")?;
            for (area, uid) in [(one, 10), (one, 20), (one, 30), (one, 40), (two, 100)] {
                messages::append_with_uid(
                    db,
                    area,
                    uid,
                    &MessageData {
                        subject: format!("Subject UID {uid}"),
                        ..MessageData::default()
                    },
                )?;
            }
            messages::mark_read(db, id, one, 20)?;
            messages::kill(db, one, 2)?;
            messages::renumber(db, one)?;
            messages::set_high_water(db, one, 10)?;
            Ok((one, two))
        })
        .await
        .unwrap();
    let database = daemon.database();
    let pointers = |area| async move {
        database
            .read_async(move |db| {
                Ok((
                    messages::last_read(db, id, area)?,
                    messages::high_water(db, area)?,
                ))
            })
            .await
            .unwrap()
    };
    let address = daemon.address(Transport::Telnet).unwrap();
    let (mut client, _) = telnet_logo(address).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    assert!(
        menu_command(&mut client, "n")
            .await
            .contains("Subject UID 30")
    );
    assert_eq!(
        pointers(one).await,
        (
            LastRead {
                last_read_uid: 30,
                high_read_uid: 30
            },
            10
        )
    );
    assert!(
        menu_command(&mut client, "p")
            .await
            .contains("Subject UID 10")
    );
    assert_eq!(
        pointers(one).await,
        (
            LastRead {
                last_read_uid: 10,
                high_read_uid: 30
            },
            10
        )
    );
    assert!(
        jump_to_message(&mut client, "3")
            .await
            .contains("Subject UID 40")
    );
    assert!(
        menu_command(&mut client, "s")
            .await
            .contains("Subject UID 30")
    );
    assert!(
        menu_command(&mut client, "s")
            .await
            .contains("Subject UID 10")
    );
    assert!(
        menu_command(&mut client, "s")
            .await
            .contains("No matching message.")
    );
    assert_eq!(
        pointers(one).await,
        (
            LastRead {
                last_read_uid: 10,
                high_read_uid: 40
            },
            10
        )
    );
    assert!(menu_command(&mut client, "]").await.contains("Saved."));
    assert!(
        menu_command(&mut client, "n")
            .await
            .contains("Subject UID 100")
    );
    assert_eq!(
        pointers(two).await,
        (
            LastRead {
                last_read_uid: 100,
                high_read_uid: 100
            },
            0
        )
    );
    assert!(menu_command(&mut client, "[").await.contains("Saved."));
    assert!(
        menu_command(&mut client, "c")
            .await
            .contains("Subject UID 10")
    );
    let output = menu_command(&mut client, "t").await;
    assert!(output.contains("Subject UID 30") && output.contains("Subject UID 40"));
    assert_eq!(
        pointers(one).await,
        (
            LastRead {
                last_read_uid: 40,
                high_read_uid: 40
            },
            10
        )
    );
    drop(client);
    let (mut client, _) = telnet_logo(address).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    assert!(
        menu_command(&mut client, "p")
            .await
            .contains("Subject UID 30")
    );
    assert_eq!(
        pointers(one).await,
        (
            LastRead {
                last_read_uid: 30,
                high_read_uid: 40
            },
            10
        )
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "tests privacy and read state against one shared message fixture"
)]
async fn message_reader_displays_and_protects_private_messages() {
    use imp_store::messages::{self, Attributes, MessageData};

    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            "{MAX_CTL}\nAccess Normal\n Level 0\nEnd Access\nAccess Sysop\n Level 100\nEnd Access\n\
         Matrix Section\n Message Show Private to Sysop\nEnd Matrix Section\n\
         MsgArea LOCAL\n Style Net\nEnd MsgArea\n\
         Menu MAIN\nRead_Next \"\" \"N Next\"\nRead_Previous \"\" \"P Previous\"\n\
         Read_Individual \"\" \"J Jump\"\nMsg_Current \"\" \"C Current\"\n\
         Read_Reply \"\" \"R Reply\"\nRead_Original \"\" \"O Original\"\n\
         Same_Direction \"\" \"S Same direction\"\nRead_Nonstop \"\" \"T Nonstop\"\n\
         Msg_Kludges \"\" \"K Kludges\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    let sender = add_account(&daemon).await;
    let (area, private) = daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, sender)?;
            user.flags.configured = true;
            user.settings.video = 0;
            users::update(db, &user)?;
            let hash = PasswordHash::hash("reader test secret")?;
            for (name, alias, privilege, video) in [
                ("Test Recipient", Some("Receiver"), 0, 1),
                ("Test Stranger", None, 0, 0),
                ("Test Operator", None, 100, 0),
            ] {
                let mut user =
                    User::new(name, hash.clone(), "2026-01-01T00:00:00".parse().unwrap());
                user.alias = alias.map(str::to_owned);
                user.priv_level = privilege;
                user.flags.configured = true;
                user.settings.video = video;
                users::insert(db, &user)?;
            }
            let area = messages::ensure_area(db, "LOCAL")?;
            let private = messages::append(
                db,
                area,
                &MessageData {
                    from_name: "ENIGMA".into(),
                    to_name: "receiver".into(),
                    subject: "Unlisted plans".into(),
                    written_at: Some("2026-01-02T03:04:05".parse().unwrap()),
                    orig: Some("1:234/5".parse().unwrap()),
                    dest: Some("1:234/6.7".parse().unwrap()),
                    attributes: Attributes::PRIVATE,
                    body: "Private body\r!|*\r\x1b[31mPlain\r\x01HIDDEN\r".into(),
                    kludges: vec!["MSGID: example".into()],
                    ..MessageData::default()
                },
            )?;
            let reply = messages::append(
                db,
                area,
                &MessageData {
                    subject: "Public response".into(),
                    reply_to_uid: Some(private.uid),
                    ..MessageData::default()
                },
            )?;
            messages::add_reply(db, area, private.uid, reply.uid)?;
            Ok((area, private.uid))
        })
        .await
        .unwrap();

    let address = daemon.address(Transport::Telnet).unwrap();
    for (name, secret, mode) in [
        ("Ada Lovelace", "analytical-engine", "tty"),
        ("Test Operator", "reader test secret", "sysop"),
        ("Test Recipient", "reader test secret", "ansi"),
    ] {
        let (mut client, _) = telnet_logo(address).await;
        menu_login(&mut client, name, secret).await;
        let output = menu_command(&mut client, "n").await;
        assert!(output.contains("Private body") && !output.contains("MSGID:"));
        assert!(!output.contains("HIDDEN") && !output.contains("!|"));
        if mode == "sysop" {
            assert!(menu_command(&mut client, "k").await.contains("Saved."));
            assert!(
                menu_command(&mut client, "c")
                    .await
                    .contains("Kludge: MSGID: example")
            );
            assert!(
                menu_command(&mut client, "r")
                    .await
                    .contains("Public response")
            );
            assert!(
                menu_command(&mut client, "o")
                    .await
                    .contains("Private body")
            );
            daemon
                .database()
                .write_async(|db| {
                    let mut operator = users::find_by_name(db, "Test Operator")?.unwrap();
                    operator.priv_level = 0;
                    users::update(db, &operator)
                })
                .await
                .unwrap();
            assert!(
                menu_command(&mut client, "c")
                    .await
                    .contains("No matching message.")
            );
        } else {
            let end = output.find("Plain").unwrap() + "Plain".len();
            let display = output[..end].trim_start_matches(['n', '\r', '\n']);
            assert_eq!(display.contains('\x1b'), mode == "ansi");
            insta::assert_snapshot!(format!("reader-{mode}"), display.replace('\x1b', "<ESC>"));
        }
        let received = daemon
            .database()
            .read_async(move |db| {
                Ok(messages::by_uid(db, area, private)?
                    .unwrap()
                    .data
                    .attributes
                    .contains(Attributes::RECEIVED))
            })
            .await
            .unwrap();
        assert_eq!(received, mode == "ansi");
    }

    let (mut client, _) = telnet_logo(address).await;
    menu_login(&mut client, "Test Stranger", "reader test secret").await;
    assert!(
        menu_command(&mut client, "n")
            .await
            .contains("Public response")
    );
    for output in [
        jump_to_message(&mut client, "1").await,
        menu_command(&mut client, "o").await,
    ] {
        assert!(output.contains("No matching message."));
        assert!(!output.contains("Unlisted plans"));
    }
    assert!(
        menu_command(&mut client, "k")
            .await
            .contains("Sysop access is required.")
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn private_messages_follow_show_private_policy_not_sysop_class() {
    use imp_store::messages::{self, Attributes, MessageData};

    let system = system();
    std::fs::write(
        system.path().join("max.ctl"),
        format!(
            "{MAX_CTL}\nAccess Normal\n Level 0\nEnd Access\n\
         Access Moderator\n Level 50\n Mail ShowPvt\nEnd Access\n\
         Access Sysop\n Level 100\nEnd Access\n\
         MsgArea LOCAL\n Style Net\nEnd MsgArea\n\
         Menu MAIN\nRead_Next \"\" \"N Next\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    let daemon = Daemon::start(system.path()).await.unwrap();
    daemon
        .database()
        .write_async(|db| {
            let hash = PasswordHash::hash("policy test secret")?;
            for (name, privilege) in [("Test Operator", 100), ("Test Moderator", 50)] {
                let mut user =
                    User::new(name, hash.clone(), "2026-01-01T00:00:00".parse().unwrap());
                user.priv_level = privilege;
                user.flags.configured = true;
                users::insert(db, &user)?;
            }
            let area = messages::ensure_area(db, "LOCAL")?;
            messages::append(
                db,
                area,
                &MessageData {
                    from_name: "ENIGMA".into(),
                    to_name: "Somebody Else".into(),
                    subject: "Between users".into(),
                    orig: Some("1:234/5".parse().unwrap()),
                    dest: Some("1:234/6".parse().unwrap()),
                    attributes: Attributes::PRIVATE,
                    body: "Private body\r".into(),
                    ..MessageData::default()
                },
            )?;
            Ok(())
        })
        .await
        .unwrap();

    let address = daemon.address(Transport::Telnet).unwrap();
    for (name, sees) in [("Test Operator", false), ("Test Moderator", true)] {
        let (mut client, _) = telnet_logo(address).await;
        menu_login(&mut client, name, "policy test secret").await;
        let output = menu_command(&mut client, "n").await;
        assert_eq!(output.contains("Private body"), sees, "{name}: {output:?}");
    }
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn message_areas_filter_hidden_divisions_and_barricades() {
    let system = system();
    let root = system.path();
    std::fs::write(
        root.join("max.ctl"),
        format!(
            "{MAX_CTL}\nAccess Sysop\n Level 100\nEnd Access\nAccess Caller\n Level 0\nEnd Access\n\
         Include msgarea.ctl\nMenu MAIN\nMsg_Area \"\" \"A Areas\"\n\
         Msg_Area \"\" \"] Next area\"\nMsg_Area \"\" \"[ Previous area\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    let fixture = include_str!("../../../tests/fixtures/v3/system/msgarea.ctl");
    std::fs::write(root.join("msgarea.ctl"), format!(
        "{fixture}\nMsgDivisionBegin TECH Caller unused Tech\n\
         MsgArea HIDDEN\n Desc Unlisted board\n Style Hidden\nEnd MsgArea\n\
         MsgArea GATE\n Desc Members area\n Barricade MAIN gate.dat\nEnd MsgArea\n\
         MsgArea OPEN\n Desc Open discussion\nEnd MsgArea\nMsgDivisionEnd\n\
         MsgDivisionBegin STAFF Sysop unused Staff only\nMsgArea INNER\nEnd MsgArea\nMsgDivisionEnd\n"
    )).unwrap();
    std::fs::write(root.join("gate.dat"), "entrycode Caller/A\n").unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    let account = add_account(&daemon).await;
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    send_line(&mut client, "a").await;
    let listing = read_until(&mut client, "Enter to exit").await;
    assert!(listing.contains("Tech"));
    assert!(!listing.contains("Staff only"));
    send_line(&mut client, "TECH").await;
    let children = read_until(&mut client, "Enter to exit").await;
    assert!(children.contains("Open discussion"));
    assert!(!children.contains("Unlisted board"));
    send_line(&mut client, "HIDDEN").await;
    assert!(
        read_until(&mut client, "Select an option: ")
            .await
            .contains("Saved.")
    );
    send_line(&mut client, "]").await;
    assert!(
        read_until(&mut client, "Select an option: ")
            .await
            .contains("Saved.")
    );
    let selected = daemon
        .database()
        .read_async(move |db| users::get(db, account))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(selected.msg_area, "TECH.OPEN");
    send_line(&mut client, "a").await;
    read_until(&mut client, "Enter to exit").await;
    send_line(&mut client, "TECH.GATE").await;
    read_until(&mut client, "Area password").await;
    send_line(&mut client, "wrong").await;
    assert!(
        read_until(&mut client, "Select an option: ")
            .await
            .contains("access denied")
    );
    send_line(&mut client, "a").await;
    read_until(&mut client, "Enter to exit").await;
    send_line(&mut client, "TECH.GATE").await;
    read_until(&mut client, "Area password").await;
    send_line(&mut client, "entrycode").await;
    let response = read_until(&mut client, "Select an option: ").await;
    assert!(response.contains("Saved.") && !response.contains("entrycode"));
    let selected = daemon
        .database()
        .read_async(move |db| users::get(db, account))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(selected.msg_area, "TECH.GATE");
    assert_eq!(selected.keys, 0);
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn file_area_barricades_require_admission_and_do_not_persist_grants() {
    let system = system();
    let root = system.path();
    std::fs::write(
        root.join("max.ctl"),
        format!(
            "{MAX_CTL}\nAccess Caller\n Level 0\nEnd Access\n\
             FileArea OPEN\n Desc Open area\nEnd FileArea\n\
             FileArea GATE\n Desc Protected area\n Barricade FILE gate.dat\nEnd FileArea\n\
             FileArea OTHER\n Desc Other area\nEnd FileArea\n\
             FileArea DENY\n Desc Denied area\n Barricade FILE deny.dat\nEnd FileArea\n\
             FileArea NAMED\n Desc Named area\n Barricade FILE named.dat\nEnd FileArea\n\
             Menu MAIN\n File \"\" \"F Files\"\nEnd Menu\n\
             Menu FILE\n File_Area \"\" \"A Areas\"\n File_Area \"\" \"] Next\"\n\
             File_Titles Caller/A \"T Granted titles\"\nEnd Menu\n"
        ),
    )
    .unwrap();
    std::fs::write(root.join("gate.dat"), "entrycode Caller/A\n").unwrap();
    std::fs::write(root.join("deny.dat"), "!ALL NoAccess\n").unwrap();
    std::fs::write(root.join("named.dat"), "!Ada_Lovelace Caller/A\n").unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    let account = add_account(&daemon).await;
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    send_line(&mut client, "f").await;
    let menu = read_until(&mut client, "Select an option: ").await;
    assert!(!menu.contains("Granted titles"));
    send_line(&mut client, "]").await;
    read_until(&mut client, "Select an option: ").await;
    send_line(&mut client, "]").await;
    read_until(&mut client, "Select an option: ").await;
    let current = daemon
        .database()
        .read_async(move |db| users::get(db, account))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.file_area, "OTHER");
    send_line(&mut client, "a").await;
    read_until(&mut client, "Enter to exit").await;
    send_line(&mut client, "GATE").await;
    read_until(&mut client, "Area password").await;
    send_line(&mut client, "wrong").await;
    assert!(
        read_until(&mut client, "Select an option: ")
            .await
            .contains("not available")
    );
    send_line(&mut client, "a").await;
    read_until(&mut client, "Enter to exit").await;
    send_line(&mut client, "GATE").await;
    read_until(&mut client, "Area password").await;
    send_line(&mut client, "entrycode").await;
    let menu = read_until(&mut client, "Select an option: ").await;
    assert!(menu.contains("Saved.") && menu.contains("Granted titles"));
    let stored = daemon
        .database()
        .read_async(move |db| users::get(db, account))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.file_area, "GATE");
    assert_eq!(stored.keys, 0);
    send_line(&mut client, "]").await;
    let menu = read_until(&mut client, "Select an option: ").await;
    assert!(menu.contains("Saved.") && !menu.contains("Granted titles"));
    send_line(&mut client, "a").await;
    read_until(&mut client, "Enter to exit").await;
    send_line(&mut client, "DENY").await;
    assert!(
        read_until(&mut client, "Select an option: ")
            .await
            .contains("not available")
    );
    send_line(&mut client, "a").await;
    read_until(&mut client, "Enter to exit").await;
    send_line(&mut client, "NAMED").await;
    let menu = read_until(&mut client, "Select an option: ").await;
    assert!(menu.contains("Saved.") && menu.contains("Granted titles"));
    drop(client);
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    send_line(&mut client, "f").await;
    assert!(
        read_until(&mut client, "Select an option: ")
            .await
            .contains("Granted titles")
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn file_area_menu_replacements_and_overrides_are_scoped() {
    let system = system();
    let root = system.path();
    std::fs::write(root.join("max.ctl"), format!(
        "{MAX_CTL}\nAccess Caller\n Level 0\nEnd Access\nAccess Sysop\n Level 100\nEnd Access\n\
         FileArea OPEN\n Desc Open\nEnd FileArea\n\
         FileArea SPECIAL\n Desc Special\n MenuName FILE CUSTOM\n Override CUSTOM File_Titles Caller T\nEnd FileArea\n\
         Menu MAIN\n File \"\" \"F Files\"\nEnd Menu\n\
         Menu FILE\n Title Default files\n File_Area \"\" \"A Areas\"\n File_Titles Sysop \"T Titles\"\nEnd Menu\n\
         Menu CUSTOM\n Title Special files\n File_Area \"\" \"A Areas\"\n File_Titles Sysop \"T Titles\"\n\
         File_Titles Sysop \"U Other titles\"\nEnd Menu\n"
    )).unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    add_account(&daemon).await;
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    send_line(&mut client, "f").await;
    let menu = read_until(&mut client, "Select an option: ").await;
    assert!(menu.contains("Default files") && !menu.contains("Titles"));
    send_line(&mut client, "a").await;
    read_until(&mut client, "Enter to exit").await;
    send_line(&mut client, "SPECIAL").await;
    let menu = read_until(&mut client, "Select an option: ").await;
    assert!(menu.contains("Special files") && menu.contains("Titles"));
    assert!(!menu.contains("Other titles"));
    send_line(&mut client, "a").await;
    read_until(&mut client, "Enter to exit").await;
    send_line(&mut client, "OPEN").await;
    let menu = read_until(&mut client, "Select an option: ").await;
    assert!(menu.contains("Default files") && !menu.contains("Titles"));
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn file_area_format_configures_selector_rows() {
    let system = system();
    let root = system.path();
    std::fs::write(root.join("max.ctl"), format!(
        "{MAX_CTL}\nSession Section\n Format FileFormat %x16%x01%x0e%-8.8#:%-12.12n%2c%x0a\nEnd Session Section\n\
         FileArea FIRST\n Desc First area\nEnd FileArea\n\
         FileArea SECOND\n Desc Second area\nEnd FileArea\n\
         Menu MAIN\n File_Area \"\" \"A Areas\"\nEnd Menu\n"
    )).unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    add_account(&daemon).await;
    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    menu_login(&mut client, "Ada Lovelace", "analytical-engine").await;
    send_line(&mut client, "a").await;
    let listing = read_until(&mut client, "Enter to exit").await;
    assert!(listing.contains("FIRST   :First area  SECOND  :Second area "));
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

async fn menu_login(stream: &mut TcpStream, name: &str, password: &str) {
    send_line(stream, name).await;
    read_until(stream, "Password: ").await;
    send_line(stream, password).await;
    read_until(stream, "Select an option: ").await;
}

#[tokio::test]
async fn change_menu_persists_caller_preferences() {
    use std::fmt::Write as _;
    let system = system();
    let root = system.path();
    std::fs::write(root.join("max.ctl"), format!(
        "{MAX_CTL}\nInclude menus.ctl\nSession Section\n Check RIP\nEnd Session Section\nLanguage Section\n Language english\n Language second\nEnd Language Section\n"
    )).unwrap();
    std::fs::create_dir(root.join("Lang")).unwrap();
    for (name, message) in [("english", "Saved."), ("second", "Stored.")] {
        std::fs::write(
            root.join("Lang").join(format!("{name}.mad")),
            format!(":global\nv4_setting_saved=\"\\n{message}\\n\";\n"),
        )
        .unwrap();
    }
    std::fs::write(
        root.join("compress.cfg"),
        "Archiver ARC\nEnd Archiver\nArchiver ZIP\nEnd Archiver\n",
    )
    .unwrap();
    let commands = [
        ('a', "City", Some(("City: ", "Ottawa")), "Saved."),
        ('b', "Help", Some(("Help level", "regular")), "Saved."),
        ('c', "Nulls", Some(("NUL padding", "12")), "Saved."),
        ('d', "Width", Some(("Screen width", "100")), "Saved."),
        ('e', "Length", Some(("Screen length", "40")), "Saved."),
        ('f', "Tabs", None, "Saved."),
        ('g', "More", None, "Saved."),
        ('h', "Video", Some(("Video [", "ANSI")), "Saved."),
        ('i', "Editor", None, "Message editor: line editor."),
        ('j', "Clear", None, "Saved."),
        ('k', "IBM", None, "Saved."),
        ('l', "Phone", Some(("Voice phone", "555-0100")), "Saved."),
        ('m', "RealName", Some(("Alias (", "New Handle")), "Saved."),
        ('n', "Userlist", None, "Saved."),
        ('o', "Protocol", Some(("Protocol [", "ZMODEM")), "Saved."),
        ('p', "FSR", None, "Saved."),
        ('q', "Archiver", Some(("Archiver [", "ZIP")), "Saved."),
        ('r', "Charset", Some(("Charset [", "CP437")), "Saved."),
        ('s', "Colour", Some(("Colours [", "256")), "Saved."),
        ('t', "Language", Some(("Language [", "second")), "Stored."),
    ];
    let mut menus = String::from("Menu MAIN\nTitle Settings hub\n");
    for (key, command, _, _) in commands {
        writeln!(menus, "Chg_{command} \"\" \"{key} {command}\"").unwrap();
    }
    menus.push_str("Chg_Password \"\" \"u Password\"\nChg_Ssh_Keys \"\" \"v Keys\"\nChg_Hotkeys \"\" \"w Hotkeys\"\nChg_RIP \"\" \"x RIP\"\nReturn \"\" \"z Exit\"\nEnd Menu\n");
    std::fs::write(root.join("menus.ctl"), menus).unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    let id = add_account(&daemon).await;
    let address = daemon.address(Transport::Telnet).unwrap();
    let (mut client, _) = telnet_logo(address).await;
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    read_until(&mut client, "Settings hub:").await;
    for (key, _, input, expected) in commands {
        client
            .write_all(format!("{key}\r").as_bytes())
            .await
            .unwrap();
        if let Some((prompt, value)) = input {
            read_until(&mut client, prompt).await;
            client
                .write_all(format!("{value}\r").as_bytes())
                .await
                .unwrap();
        }
        read_until(&mut client, expected).await;
    }
    change_password_and_key(&mut client, &daemon, id).await;
    client.write_all(b"x\r").await.unwrap();
    read_until(&mut client, "RIP was not detected").await;
    client.write_all(b"w\r").await.unwrap();
    read_until(&mut client, "Hotkeys on.").await;
    client.write_all(b"z").await.unwrap();
    read_until(&mut client, "Goodbye!").await;
    verify_preferences(&daemon, id).await;
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

async fn change_password_and_key(client: &mut TcpStream, daemon: &Daemon, id: i64) {
    client.write_all(b"u\r").await.unwrap();
    read_until(client, "Current password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    read_until(client, "Choose a password: ").await;
    client.write_all(b"difference-engine\r").await.unwrap();
    read_until(client, "Repeat the password: ").await;
    client.write_all(b"difference-engine\r").await.unwrap();
    read_until(client, "Stored.").await;
    let temp = tempfile::tempdir().unwrap();
    let (private, _) =
        imp_net::ssh::load_or_generate_host_key(&temp.path().join("caller_key")).unwrap();
    let key = private.public_key();
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    client.write_all(b"v\r").await.unwrap();
    read_until(client, "SSH keys [").await;
    client.write_all(b"add\r").await.unwrap();
    read_until(client, "OpenSSH public key: ").await;
    client
        .write_all(format!("{}\r", key.to_openssh().unwrap()).as_bytes())
        .await
        .unwrap();
    read_until(client, "Stored.").await;
    assert_eq!(
        daemon
            .database()
            .read_async(move |db| imp_store::ssh_keys::list(db, id))
            .await
            .unwrap(),
        std::slice::from_ref(&fingerprint)
    );
    client.write_all(b"v\r").await.unwrap();
    let keys = read_until(client, "SSH keys [").await;
    assert!(keys.contains(&fingerprint));
    client.write_all(b"remove\r").await.unwrap();
    read_until(client, "SHA256 fingerprint: ").await;
    client
        .write_all(format!("{fingerprint}\r").as_bytes())
        .await
        .unwrap();
    read_until(client, "Stored.").await;
    assert_eq!(
        daemon
            .database()
            .read_async(move |db| imp_store::ssh_keys::list(db, id))
            .await
            .unwrap(),
        Vec::<String>::new()
    );
}

async fn verify_preferences(daemon: &Daemon, id: i64) {
    let user = daemon
        .database()
        .read_async(move |db| users::get(db, id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(user.city, "Ottawa");
    assert_eq!(user.alias.as_deref(), Some("New Handle"));
    assert_eq!(user.voice_phone, "555-0100");
    assert_eq!(user.settings.help_level, 4);
    assert_eq!(user.settings.nulls, 12);
    assert_eq!(
        (user.settings.screen_width, user.settings.screen_height),
        (100, 40)
    );
    assert_eq!(user.settings.video, 1);
    assert_eq!(user.settings.default_protocol, -6);
    assert_eq!(user.settings.archiver, Some(1));
    assert_eq!(user.settings.language, 1);
    assert_eq!(user.settings.utf8, Some(false));
    assert_eq!(user.settings.colour_bits, Some(8));
    assert!(user.flags.raw_tabs && user.flags.more_prompt && user.flags.line_editor);
    assert!(user.flags.clear_screen && user.flags.ibm_chars && user.flags.hidden);
    assert!(user.flags.fs_reader && user.flags.hotkeys && !user.flags.rip);
    assert_eq!(
        user.password.verify("difference-engine").unwrap(),
        imp_store::password::Verification::Match
    );
}

#[tokio::test]
async fn configured_menu_runs_ordered_commands_and_discards_stacked_keys() {
    let system = system();
    let root = system.path();
    std::fs::write(
        root.join("max.ctl"),
        format!("{MAX_CTL}\nInclude menus.ctl\nSession Section\n First Menu Lobby\nEnd Session Section\n"),
    )
    .unwrap();
    std::fs::write(
        root.join("menus.ctl"),
        r#"
Menu Lobby
    Title Entry desk
    HeaderFile heading Novice
    Link_Menu SUB "" "Link"
    Display_File wrong "" "X wrong"
    NoDsp If "name=Ada_Lovelace" "" "C condition"
    Then Display_File right "" "C allowed"
    Else Display_File wrong "" "C denied"
    NoDsp Key_Poke c "" "K chain"
    NoDsp MenuPath Alt "" "P use alternate definitions"
    NoDsp Display_Menu REMOTE "" "P open alternate menu"
    File_Download "" "Unavailable"
    Return "" "Quit"
End Menu
Menu SUB
    Title Side room
    MenuFile custom Novice
    MenuLength 3
    Clear_Stacked "" "Clear"
    Display_File wrong "" "X wrong"
    Return "" "Return"
End Menu
"#,
    )
    .unwrap();
    std::fs::write(root.join("heading.bbs"), "Configured header\r\n").unwrap();
    std::fs::write(root.join("custom.bbs"), "Custom side room\r\n").unwrap();
    std::fs::write(root.join("wrong.bbs"), "Should not appear\r\n").unwrap();
    std::fs::write(root.join("right.bbs"), "Conditional display\r\n").unwrap();
    std::fs::create_dir(root.join("Alt")).unwrap();
    std::fs::write(
        root.join("Alt").join("menus.ctl"),
        "Menu REMOTE\nTitle Alternate desk\nReturn \"\" \"Quit\"\nEnd Menu\n",
    )
    .unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    add_account(&daemon).await;

    let (mut client, _) = telnet_logo(daemon.address(Transport::Telnet).unwrap()).await;
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    let entry = read_until(&mut client, "Select an option: ").await;
    assert!(entry.contains("Entry desk") && entry.contains("Configured header"));

    client.write_all(b"l\r").await.unwrap();
    let submenu = read_until(&mut client, "Custom side room").await;
    assert!(!submenu.contains("Side room:"));
    client.write_all(b"cx\r").await.unwrap();
    let submenu = read_until(&mut client, "Custom side room").await;
    assert!(!submenu.contains("Should not appear"));

    client.write_all(b"r\r").await.unwrap();
    read_until(&mut client, "Select an option: ").await;
    client.write_all(b"k\r").await.unwrap();
    let conditional = read_until(&mut client, "Select an option: ").await;
    assert!(conditional.contains("Conditional display"), "{conditional}");
    assert!(!conditional.contains("Should not appear"));
    client.write_all(b"u\r").await.unwrap();
    let unavailable = read_until(&mut client, "Select an option: ").await;
    assert!(unavailable.contains("That file or file area is not available."));
    client.write_all(b"p\r").await.unwrap();
    let alternate = read_until(&mut client, "Select an option: ").await;
    assert!(alternate.contains("Alternate desk"));
    client.write_all(b"q\r").await.unwrap();
    read_until(&mut client, "Goodbye!").await;
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn login_checks_names_and_passwords_and_shows_configured_displays() {
    let system = system();
    let root = system.path();
    std::fs::write(root.join("max.ctl"), MAX_CTL.replace(
        "End System Section",
        "    Log File max.log\n    Ban Attempts 10\nEnd System Section\nSession Section\n Logon Preregistered\n Uses Welcome hello\n Uses BadLogon badlogon\nEnd Session Section\nLanguage Section\n Language english\nEnd Language Section",
    )).unwrap();
    std::fs::create_dir(root.join("Lang")).unwrap();
    std::fs::write(
        root.join("Lang").join("english.mad"),
        b":global\r\nso_and_so_calling=\"+Calling: %s\";\r\n",
    )
    .unwrap();
    std::fs::write(root.join("hello.bbs"), b"Configured welcome\r\n").unwrap();
    std::fs::write(root.join("badlogon.bbs"), b"Configured bad logon\r\n").unwrap();
    std::fs::write(root.join("baduser.bbs"), b"; local policy\r\n~blocked\r\n").unwrap();
    std::fs::write(root.join("names.max"), b"reserved,Ada Lovelace\r\nend\r\n").unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    let account = add_account(&daemon).await;
    let address = daemon.address(Transport::Telnet).unwrap();

    for (first, last) in [("enigma", None), ("Ada", Some("Lovelace"))] {
        let (mut client, _) = telnet_logo(address).await;
        client
            .write_all(format!("{first}\r").as_bytes())
            .await
            .unwrap();
        if let Some(last) = last {
            read_until(&mut client, "Last name: ").await;
            client
                .write_all(format!("{last}\r").as_bytes())
                .await
                .unwrap();
        }
        read_until(&mut client, "Password: ").await;
        client.write_all(b"analytical-engine\r").await.unwrap();
        let output = read_until(&mut client, "Signed in.").await;
        assert!(output.contains("Configured welcome"));
        assert!(!output.contains("analytical-engine"), "password was echoed");
        client.write_all(b"\ry").await.unwrap();
        read_until(&mut client, "Goodbye!").await;
    }

    for (name, expected) in [
        ("No Account\r", "No account"),
        ("Blocked Person\r", "That name is not allowed"),
        ("Reserved\r\r", "That name is not allowed"),
    ] {
        let (mut client, _) = telnet_logo(address).await;
        client.write_all(name.as_bytes()).await.unwrap();
        let output = read_until(&mut client, "Goodbye!").await;
        assert!(output.contains(expected), "{output}");
        assert!(!output.contains("Password:"), "{output}");
    }

    let (mut client, _) = telnet_logo(address).await;
    client.write_all(b"Enigma\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    for _ in 1..5 {
        client.write_all(b"incorrect-secret\r").await.unwrap();
        let output = read_until(&mut client, "Password: ").await;
        assert!(output.contains("Incorrect password"));
        assert!(!output.contains("incorrect-secret"));
    }
    client.write_all(b"incorrect-secret\r").await.unwrap();
    let output = read_until(&mut client, "Goodbye!").await;
    assert!(output.contains("Password retry limit reached"));
    assert!(output.contains("Configured bad logon"));
    let user = daemon
        .database()
        .read_async(move |db| users::get(db, account))
        .await
        .unwrap()
        .unwrap();
    assert!(user.flags.last_logon_failed);
    let log = std::fs::read_to_string(root.join("max.log")).unwrap();
    assert!(log.contains("MAX  Calling: enigma [node "), "{log}");
    assert!(log.contains(", Telnet, 127.0.0.1]"), "{log}");
    assert!(
        log.lines()
            .any(|line| line.contains("Password retry limit reached [node ")),
        "{log}"
    );
    assert!(!log.contains("incorrect-secret") && !log.contains("analytical-engine"));
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn applicants_get_the_default_class_and_can_log_in_again() {
    let system = system();
    let root = system.path();
    std::fs::write(root.join("max.ctl"), format!(
            "{MAX_CTL}\nAccess Members\n Level 30\nEnd Access\nSession Section\n Logon Level Members\n Ask Alias\n Ask Phone\n Uses Application application\n Uses NewUser1 before\n Uses NewUser2 after\nEnd Session Section\n"
        )).unwrap();
    for (name, text) in [
        ("application", "Application art"),
        ("before", "Before password"),
        ("after", "Account ready"),
    ] {
        std::fs::write(root.join(format!("{name}.bbs")), format!("{text}\r\n")).unwrap();
    }
    let daemon = Daemon::start(root).await.unwrap();
    let address = daemon.address(Transport::Telnet).unwrap();
    let (mut client, _) = telnet_logo(address).await;
    for (input, following) in [
        ("Grace Hopper\r", "Apply for an account as Grace Hopper"),
        ("y\r", "Alias (optional): "),
        ("Compiler\r", "City or location: "),
        ("Arlington\r", "Voice phone"),
        ("555-0101\r", "Data phone"),
        ("\r", "Choose a password: "),
        ("a test pass phrase\r", "Repeat the password: "),
        ("not the same phrase\r", "Choose a password: "),
        ("a test pass phrase\r", "Repeat the password: "),
        ("a test pass phrase\r", "Video ["),
        ("ANSI\r", "Charset ["),
        ("UTF-8\r", "Colours ["),
        ("256\r", "Signed in."),
    ] {
        client.write_all(input.as_bytes()).await.unwrap();
        let output = read_until(&mut client, following).await;
        if following.starts_with("Alias") {
            assert!(output.contains("Application art"));
        } else if input == "\r" {
            assert!(output.contains("Before password"));
        } else if input == "256\r" {
            assert!(output.contains("Account ready"));
        }
        assert!(
            !output.contains("a test pass phrase") && !output.contains("not the same phrase"),
            "{output}"
        );
    }
    drop(client);

    let user = daemon
        .database()
        .read_async(|db| users::find_by_login(db, "Compiler"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (user.name.as_str(), user.city.as_str(), user.priv_level),
        ("Grace Hopper", "Arlington", 30)
    );
    assert_eq!(user.voice_phone, "555-0101");
    assert_eq!(user.settings.video, 1);
    assert_eq!(user.settings.utf8, Some(true));
    assert_eq!(user.settings.colour_bits, Some(8));
    assert!(user.password.to_stored().starts_with("$argon2id$"));

    let (mut client, _) = telnet_logo(address).await;
    client.write_all(b"Compiler\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"a test pass phrase\r").await.unwrap();
    read_until(&mut client, "Signed in.").await;
    drop(client);
    daemon.shutdown("done", Duration::from_secs(2)).await;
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
        b":global\r\nwhat_first_name=\"Text prompt%s\";\r\n@RIP what_first_name=\"!|T0010RIP prompt%s\\n\";\r\n",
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
    let (_, after_rip_query) = probes.split_once("\x1b[!").unwrap();
    assert!(after_rip_query.ends_with("\r\x1b[K\x1b[c"));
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
    assert!(text.contains(imp_term::rip::RIP_RESET));

    for reply in [b"\x1b[?1;2c".as_slice(), b"RIPSCRIP015400\x1b[?1;2cn"] {
        let mut plain = TcpStream::connect(address).await.unwrap();
        read_until(&mut plain, "\x1b[c").await;
        plain.write_all(reply).await.unwrap();
        let text = read_until(&mut plain, "Text prompt").await;
        assert!(text.contains("Text logo"));
        assert!(!text.contains("!|") && !text.contains("\x01|"));
        plain.write_all(b"\r").await.unwrap();
        assert!(!read_until(&mut plain, "Goodbye!").await.contains("!|"));
    }

    daemon
        .shutdown("test complete", Duration::from_secs(2))
        .await;
}

#[tokio::test]
async fn rip_client_receives_only_missing_or_stale_assets_before_display() {
    const ART: &str = "!|1I000000000CACHED.ICO|1I000000000NEW.ICO|1R00000000SCENE.RIP";
    const ICON: &[u8] = b"\0\xff\r\n\x18icon";
    const SCENE: &[u8] = b"!|T0000Scene contents\r\n";

    let system = system();
    let root = system.path();
    std::fs::write(
        root.join("max.ctl"),
        format!(
            "{MAX_CTL}\nSession Section\n Check RIP\n RIP Path Rip\n Uses Logo logo\n\
             End Session Section\nMenu MAIN\n HeaderFile logo\nEnd Menu\n"
        ),
    )
    .unwrap();
    std::fs::create_dir(root.join("Rip")).unwrap();
    std::fs::write(root.join("Rip").join("cached.ico"), b"cached").unwrap();
    std::fs::write(root.join("Rip").join("new.ico"), ICON).unwrap();
    std::fs::write(root.join("Rip").join("scene.rip"), SCENE).unwrap();
    std::fs::write(root.join("logo.rip"), format!("{ART}\r\n")).unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    add_account(&daemon).await;

    let mut socket = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
        .await
        .unwrap();
    socket.write_all(&[255, 251, 0, 255, 253, 0]).await.unwrap();
    let (reader, mut writer) = tokio::io::split(telnet_data(socket));
    let mut reader = tokio::io::BufReader::new(reader);
    transfer_menu(
        &mut reader,
        &mut writer,
        &[
            ("\x1b[c", "RIPSCRIP015400\x1b[?1;2cy"),
            ("!|1F020000CACHED.ICO\r\n", "1.6\r\n"),
            ("!|1F020000NEW.ICO\r\n", "0\r\n"),
            ("!|1F020000SCENE.RIP\r\n", "1.1\r\n"),
            ("!|0\x1b07040000<>\r\n", ""),
        ],
    )
    .await;
    let assets = imp_xfer::zmodem::receive_batch(
        &mut reader,
        &mut writer,
        2,
        ICON.len() + SCENE.len(),
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    assert_eq!(
        assets
            .iter()
            .map(|asset| (asset.name.as_str(), asset.bytes.as_slice()))
            .collect::<Vec<_>>(),
        [("NEW.ICO", ICON), ("SCENE.RIP", SCENE)]
    );
    let logo = read_until(&mut reader, "Name: ").await;
    assert!(logo.contains(ART), "{logo}");
    writer.write_all(b"Ada Lovelace\r").await.unwrap();
    transfer_menu(
        &mut reader,
        &mut writer,
        &[("Password: ", "analytical-engine\r")],
    )
    .await;
    let menu = read_until(&mut reader, "Select an option: ").await;
    assert!(menu.contains(ART), "{menu}");
    assert!(
        !menu.contains("!|1F") && !menu.contains("!|0\x1b"),
        "{menu}"
    );
    drop((reader, writer));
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
    read_until(&mut stream, "Name: ").await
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
    let mut child = Command::new(env!("CARGO_BIN_EXE_impd"))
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
            eprintln!("impd: {line}");
            let _ = sender.send(line);
        }
    });
    let mut addresses = HashMap::new();
    let mut log = Vec::new();
    loop {
        let line = receiver
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("impd did not become ready:\n{}", log.join("\n")));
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
        assert!(text.contains("Imperator"), "{text}");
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

    telnet.write_all(b"\r").await.unwrap();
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

#[tokio::test]
async fn connection_and_session_activity_reaches_the_system_log() {
    let system = system();
    let root = system.path();
    let config = MAX_CTL.replace(
        "End System Section",
        "    Log File system.log\n    Log Mode Verbose\n    Ban Attempts 3\n    Ban Duration 2s\nEnd System Section",
    );
    std::fs::write(root.join("max.ctl"), config).unwrap();
    let daemon = Daemon::start(root).await.unwrap();
    add_account(&daemon).await;
    let address = daemon.address(Transport::Telnet).unwrap();
    let log = root.join("system.log");

    // A mistyped password, then a login and logoff.
    let (mut client, _) = telnet_logo(address).await;
    client.write_all(b"Enigma\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"first-wrong-secret\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    read_until(&mut client, "Signed in.").await;
    client.write_all(b"\ry").await.unwrap();
    read_until(&mut client, "Goodbye!").await;
    drop(client);
    wait_for_log(&log, "Ada Lovelace logged off: caller logged off").await;

    // A login followed by carrier loss.
    let (mut client, _) = telnet_logo(address).await;
    client.write_all(b"Enigma\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    read_until(&mut client, "Signed in.").await;
    drop(client);
    wait_for_log(&log, "Ada Lovelace logged off: connection lost").await;

    // Failures over SSH and Telnet add up to a temporary ban, which expires.
    let mut ssh = ssh_connect(daemon.address(Transport::Ssh).unwrap()).await;
    assert!(
        !ssh.authenticate_password("Ada Lovelace", "ssh-wrong-secret")
            .await
            .unwrap()
            .success()
    );
    drop(ssh);
    let (mut client, _) = telnet_logo(address).await;
    client.write_all(b"Enigma\r").await.unwrap();
    for secret in ["second-wrong-secret", "third-wrong-secret"] {
        read_until(&mut client, "Password: ").await;
        client
            .write_all(format!("{secret}\r").as_bytes())
            .await
            .unwrap();
    }
    wait_for_log(&log, "Banned 127.0.0.1 for 2s").await;
    let mut refused = TcpStream::connect(address).await.unwrap();
    assert_eq!(refused.read(&mut [0; 1]).await.unwrap_or(0), 0);
    wait_for_log(
        &log,
        "Connection refused: address banned [Telnet, 127.0.0.1]",
    )
    .await;
    wait_for_log(&log, "Ban on 127.0.0.1 expired").await;

    // The console's System log panel reads the same entries.
    let endpoint = imp_admin::Endpoint::for_system(root, None).unwrap();
    let mut admin = imp_admin::connect(&endpoint).await.unwrap();
    let imp_admin::Reply::LogTail(Some(tail)) =
        admin_request(&mut admin, 1, imp_admin::Command::LogTail).await
    else {
        panic!("no system log");
    };
    assert!(tail.last().unwrap().contains("Ban on 127.0.0.1 expired"));

    // A caller still online at shutdown.
    let (mut client, _) = telnet_logo(address).await;
    client.write_all(b"Enigma\r").await.unwrap();
    read_until(&mut client, "Password: ").await;
    client.write_all(b"analytical-engine\r").await.unwrap();
    read_until(&mut client, "Signed in.").await;
    daemon.shutdown("Done", Duration::from_secs(2)).await;

    let text = std::fs::read_to_string(&log).unwrap();
    for expected in [
        "Connection opened [node 1, Telnet, 127.0.0.1]",
        "Connection closed [node 1, Telnet, 127.0.0.1]",
        "Incorrect password for Ada Lovelace (attempt 1) [node 1, Telnet, 127.0.0.1]",
        "Ada Lovelace logged in [node 1, Telnet, 127.0.0.1]",
        "SSH password authentication rejected for \"Ada Lovelace\" [SSH, 127.0.0.1]",
        "Ada Lovelace logged off: system shutdown",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in\n{text}");
    }
    for secret in ["analytical-engine", "wrong-secret"] {
        assert!(!text.contains(secret), "{secret:?} leaked into\n{text}");
    }
}

async fn wait_for_log(path: &Path, expected: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !std::fs::read_to_string(path).is_ok_and(|text| text.contains(expected)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "missing {expected:?} in\n{}",
            std::fs::read_to_string(path).unwrap_or_default()
        )
    });
}
