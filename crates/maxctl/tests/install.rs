//! Fresh systems created by the CLI are runnable without any v3 files.
#![allow(clippy::unwrap_used, clippy::unused_async_trait_impl)]

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use max_config::{MadFile, Transport, V3Platform, expand_rle};
use max_paths::SysPath;
use max_store::password::{PasswordHash, Verification};
use max_store::users;
use maxd::Daemon;
use russh::{ChannelMsg, client};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn maxctl() -> Command {
    Command::new(env!("CARGO_BIN_EXE_maxctl"))
}

#[tokio::test]
async fn fresh_install_creates_a_sysop_and_serves_all_transports() {
    let temp = tempfile::tempdir().unwrap();
    let system = temp.path().join("fresh");
    let secret = "fresh test password";
    let mut setup = maxctl()
        .arg("init")
        .arg(&system)
        .args([
            "--non-interactive",
            "--name",
            "Caf\u{e9} BBS",
            "--sysop",
            "Test Operator",
            "--nodes",
            "4",
            "--telnet",
            "127.0.0.1:0",
            "--rlogin",
            "127.0.0.1:0",
            "--ssh",
            "127.0.0.1:0",
            "--password-stdin",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(setup.stdin.take().unwrap(), "{secret}").unwrap();
    let output = setup.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let check = maxctl()
        .args(["config", "check"])
        .arg(&system)
        .output()
        .unwrap();
    assert!(check.status.success(), "{check:?}");
    check_installed_language(&system);
    for file in [
        "max.ctl",
        "access.ctl",
        "filearea.ctl",
        "msgarea.ctl",
        "menus.ctl",
    ] {
        let text = fs::read_to_string(system.join(file)).unwrap();
        assert!(text.contains("SPDX-License-Identifier: MIT"));
        assert!(!text.contains(secret));
    }

    let daemon = Daemon::start(&system).await.unwrap();
    assert_eq!(daemon.server().nodes().capacity(), 4);
    let user = daemon
        .database()
        .read(|conn| users::find_by_name(conn, "Test Operator"))
        .unwrap()
        .unwrap();
    assert!(user.permanent);
    assert_eq!(user.priv_level, 100);
    assert!(matches!(user.password, PasswordHash::Argon2id(_)));
    assert_eq!(user.password.verify(secret).unwrap(), Verification::Match);
    assert!(
        !fs::read(system.join("Maximus.db"))
            .unwrap()
            .windows(secret.len())
            .any(|bytes| bytes == secret.as_bytes())
    );

    tokio::time::timeout(Duration::from_secs(15), check_transports(&daemon))
        .await
        .unwrap();
    check_key_editor(&system);
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

fn check_installed_language(system: &Path) {
    let paths = SysPath::new(system).unwrap();
    let installed = MadFile::load("Lang/english.mad", &paths, V3Platform::Nt).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system");
    let legacy = MadFile::load(
        "Lang/english.mad",
        &SysPath::new(fixture).unwrap(),
        V3Platform::Nt,
    )
    .unwrap();
    let legacy_symbols: Vec<_> = installed
        .symbols
        .iter()
        .filter(|symbol| !symbol.name.starts_with("v4_"))
        .collect();
    assert_eq!(legacy_symbols.len(), legacy.symbols.len());
    for expected in &legacy.symbols {
        let actual = installed
            .symbols
            .iter()
            .find(|symbol| symbol.name == expected.name)
            .unwrap();
        assert_eq!(
            (
                actual.number,
                actual.heap,
                actual.numeric,
                actual.no_rle,
                actual.mex,
                actual.user_heap,
            ),
            (
                expected.number,
                expected.heap,
                expected.numeric,
                expected.no_rle,
                expected.mex,
                expected.user_heap,
            ),
            "{} ABI metadata differs",
            expected.name
        );
        let installed_text = expand_rle(installed.table.string(actual.number).unwrap());
        let legacy_text = expand_rle(legacy.table.string(expected.number).unwrap());
        assert_eq!(
            format_directives(&installed_text),
            format_directives(&legacy_text),
            "{} parameter format differs",
            expected.name
        );
        if matches!(expected.name.as_str(), "press_enter_c" | "stat_11") {
            assert!(installed.table.alternate(actual.number).is_some());
        }
    }

    for symbol in [
        "wrong_pwd",
        "press_enter_s",
        "usr_pwd",
        "l_invalid_pwd",
        "invalid_pwd",
        "enter_city",
        "enter_phone",
        "enter_name",
        "list_option",
        "press_enter_c",
        "so_and_so_calling",
        "stat_11",
        "log_not_in_ulist",
        "log_applic",
        "bad_uword",
        "what_first_name",
        "what_last_name",
        "s_alias",
        "invalid_punct",
        "pvt_system",
        "get_pwd1",
        "check_pwd2",
        "v4_confirm_application",
        "v4_real_name",
        "v4_data_phone",
        "v4_choose_video",
        "v4_choose_charset",
        "v4_choose_colour",
        "v4_invalid_choice",
        "v4_weak_password",
        "v4_password_mismatch",
        "v4_name_taken",
        "v4_no_account",
        "v4_signed_in",
        "v4_confirm_logoff",
    ] {
        assert!(installed.symbol(symbol).is_some(), "missing {symbol}");
    }
}

fn format_directives(bytes: &[u8]) -> Vec<String> {
    let mut formats = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        if bytes.get(index) == Some(&b'%') {
            index += 1;
            continue;
        }
        while bytes
            .get(index)
            .is_some_and(|byte| b"-+ #0'0123456789.*hlLjzt".contains(byte))
        {
            index += 1;
        }
        if bytes
            .get(index)
            .is_some_and(|byte| b"diuoxXfFeEgGaAcsp".contains(byte))
        {
            index += 1;
            formats.push(String::from_utf8_lossy(&bytes[start..index]).into_owned());
        }
    }
    formats
}

fn check_key_editor(system: &Path) {
    let path = system.join("Keys").join("ssh_host_ed25519_key");
    let key = russh::keys::PrivateKey::read_openssh_file(path).unwrap();
    let fingerprint = key
        .public_key()
        .fingerprint(russh::keys::HashAlg::Sha256)
        .to_string();
    let public = system.join("operator.pub");
    fs::write(&public, key.public_key().to_openssh().unwrap()).unwrap();

    let run = |op| {
        let mut command = maxctl();
        command
            .arg("--system")
            .arg(system)
            .args(["user-keys", op, "Test Operator"]);
        command
    };
    let result = run("add").arg(public).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let result = run("list").output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(String::from_utf8_lossy(&result.stdout).trim(), fingerprint);
    let result = run("remove").arg(&fingerprint).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    let result = run("list").output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, [] as [u8; 0]);
}

async fn check_transports(daemon: &Daemon) {
    for transport in [Transport::Telnet, Transport::RLogin] {
        let mut caller = TcpStream::connect(daemon.address(transport).unwrap())
            .await
            .unwrap();
        if transport == Transport::RLogin {
            caller
                .write_all(b"\0local\0remote\0ansi/38400\0")
                .await
                .unwrap();
        }
        let mut text = Vec::new();
        let mut chunk = [0; 512];
        while !logo_seen(&text) {
            let count = caller.read(&mut chunk).await.unwrap();
            assert_ne!(count, 0, "{text:?}");
            text.extend_from_slice(&chunk[..count]);
        }
    }
    let mut ssh = client::connect(
        Arc::new(client::Config::default()),
        daemon.address(Transport::Ssh).unwrap(),
        TestClient,
    )
    .await
    .unwrap();
    assert!(ssh.authenticate_none("new").await.unwrap().success());
    let mut channel = ssh.channel_open_session().await.unwrap();
    channel
        .request_pty(true, "ansi", 80, 24, 0, 0, &[])
        .await
        .unwrap();
    channel.request_shell(true).await.unwrap();
    let mut text = Vec::new();
    while !logo_seen(&text) {
        match channel.wait().await {
            Some(ChannelMsg::Data { data }) => text.extend_from_slice(&data),
            Some(_) => {}
            None => panic!("SSH closed before the logo: {text:?}"),
        }
    }
}

fn logo_seen(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    text.contains("Name: ")
        && (text.contains("Caf\u{e9} BBS") || bytes.windows(8).any(|s| s == b"Caf\x82 BBS"))
}

struct TestClient;

impl client::Handler for TestClient {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

#[test]
fn init_refuses_nonempty_directories_and_invalid_settings() {
    let temp = tempfile::tempdir().unwrap();
    let existing = temp.path().join("existing");
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("keep.txt"), b"keep me").unwrap();
    let output = maxctl()
        .args(["init", "--non-interactive"])
        .arg(&existing)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not empty"));
    assert_eq!(fs::read(existing.join("keep.txt")).unwrap(), b"keep me");
    assert_eq!(fs::read_dir(existing).unwrap().count(), 1);

    let missing = temp.path().join("missing");
    let output = maxctl()
        .args([
            "init",
            "--non-interactive",
            "--name",
            "Unsafe\nName",
            "--sysop-password",
            "test",
        ])
        .arg(&missing)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("control characters"));
    assert!(!missing.exists());
}
