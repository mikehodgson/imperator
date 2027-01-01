//! Fresh systems created by the CLI are runnable without any Maximus files.
#![allow(clippy::unwrap_used, clippy::unused_async_trait_impl)]

use std::collections::BTreeSet;
use std::fs;
use std::future::{Future, ready};
use std::io;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use imp_config::{
    MadFile, MenuCommand, MenuDefinitions, ReaderSettings, SystemConfig, Transport, V3Platform,
    expand_rle,
};
use imp_core::access::{AccessContext, AccessEvaluator};
use imp_display::files::{self, ArtOptions, Document, Format, Source, Variant};
use imp_display::interpreter::{self, Action, Host, Profile, Response};
use imp_legacy::mecca::Family;
use imp_paths::SysPath;
use imp_store::password::{PasswordHash, Verification};
use imp_store::{files as stored_files, messages, users};
use imp_term::harness::VirtualScreen;
use imp_term::{OutputCharset, TerminalEncoder, VideoMode};
use impd::Daemon;
use russh::{ChannelMsg, client};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

fn impctl() -> Command {
    Command::new(env!("CARGO_BIN_EXE_impctl"))
}

#[test]
fn init_defaults_to_data() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("keep.txt"), b"keep me").unwrap();
    let output = impctl()
        .current_dir(temp.path())
        .args(["init", "--non-interactive", "--sysop-password", "test"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(temp.path().join("data/max.ctl").is_file());
    assert!(temp.path().join("data/Imperator.db").is_file());
    assert!(!temp.path().join("max.ctl").exists());
    assert_eq!(fs::read(temp.path().join("keep.txt")).unwrap(), b"keep me");
}

#[test]
fn init_default_data_preserves_unrelated_contents() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("notes.txt"), b"keep").unwrap();
    let output = impctl()
        .current_dir(temp.path())
        .args(["init", "--non-interactive", "--sysop-password", "test"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(data.join("max.ctl").is_file());
    assert_eq!(fs::read(data.join("notes.txt")).unwrap(), b"keep");
}

#[test]
fn init_allows_the_explicit_current_directory() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("keep.txt"), b"keep me").unwrap();
    fs::create_dir(temp.path().join("Misc")).unwrap();
    fs::write(temp.path().join("Misc/other.txt"), b"other").unwrap();
    let output = impctl()
        .current_dir(temp.path())
        .args([
            "--system",
            ".",
            "init",
            "--non-interactive",
            "--sysop-password",
            "test",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(temp.path().join("max.ctl").is_file());
    assert!(temp.path().join("Imperator.db").is_file());
    assert_eq!(fs::read(temp.path().join("keep.txt")).unwrap(), b"keep me");
    assert_eq!(
        fs::read(temp.path().join("Misc/other.txt")).unwrap(),
        b"other"
    );
}

#[test]
fn init_current_directory_refuses_collisions_without_changes() {
    for (folder, file) in [("Misc", "Logo.mec"), ("M", "ChgDOB.vm")] {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join(folder);
        fs::create_dir(&directory).unwrap();
        let installed = directory.join(file);
        fs::write(&installed, b"existing").unwrap();
        let output = impctl()
            .current_dir(temp.path())
            .args([
                "--system",
                ".",
                "init",
                "--non-interactive",
                "--sysop-password",
                "test",
            ])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert_eq!(fs::read(installed).unwrap(), b"existing");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
        assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
    }
}

#[test]
fn init_current_directory_preserves_existing_system_or_database() {
    for existing in ["MAX.CTL", "imperator.DB"] {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join(existing), b"existing").unwrap();
        let output = impctl()
            .current_dir(temp.path())
            .args([
                "--system",
                ".",
                "init",
                "--non-interactive",
                "--sysop-password",
                "test",
            ])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{output:?}");
        assert_eq!(fs::read(temp.path().join(existing)).unwrap(), b"existing");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }
}

#[test]
fn init_uses_the_system_option_when_the_directory_is_omitted() {
    let temp = tempfile::tempdir().unwrap();
    let system = temp.path().join("board");
    let output = impctl()
        .current_dir(temp.path())
        .arg("--system")
        .arg(&system)
        .args(["init", "--non-interactive", "--sysop-password", "test"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(system.join("max.ctl").is_file());
    assert!(!temp.path().join("max.ctl").exists());
}

#[test]
fn package_setup_preserves_legacy_and_initialized_boards() {
    let temp = tempfile::tempdir().unwrap();
    let system = temp.path();
    let ctl = system.join("max.ctl");
    let database = system.join("Imperator.db");
    let init = || {
        impctl()
            .arg("init")
            .arg(system)
            .args(["--package", "--non-interactive"])
            .output()
            .unwrap()
    };
    fs::write(&ctl, "legacy control file").unwrap();
    let refused = init();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("init --upgrade"));
    assert_eq!(fs::read_to_string(&ctl).unwrap(), "legacy control file");
    assert!(!database.exists());
    fs::remove_file(&ctl).unwrap();
    let installed = init();
    assert!(installed.status.success());
    assert!(String::from_utf8_lossy(&installed.stdout).contains("Installed Imperator"));
    let config = fs::read_to_string(&ctl).unwrap();
    assert!(
        config
            .lines()
            .any(|line| line.trim() == "Name \"Imperator\"")
    );

    let secret = "local package sysop password";
    let mut reset = impctl()
        .arg("--system")
        .arg(system)
        .args(["set-password", "Sysop", "--password-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(reset.stdin.take().unwrap(), "{secret}").unwrap();
    let output = reset.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stdout).contains(secret));

    fs::OpenOptions::new()
        .append(true)
        .open(&ctl)
        .unwrap()
        .write_all(b"\n; local changes\n")
        .unwrap();
    assert!(init().status.success());
    assert!(
        fs::read_to_string(&ctl)
            .unwrap()
            .ends_with("; local changes\n")
    );
    let db = imp_store::Database::open(database).unwrap();
    assert!(users::authenticate(&db, "Sysop", secret).unwrap().is_some());
}

#[tokio::test]
async fn fresh_install_creates_a_sysop_and_serves_all_transports() {
    let temp = tempfile::tempdir().unwrap();
    let system = temp.path().join("fresh");
    let secret = "fresh test password";
    let mut setup = impctl()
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
    let check = impctl()
        .args(["config", "check"])
        .arg(&system)
        .output()
        .unwrap();
    assert!(check.status.success(), "{check:?}");
    let report = String::from_utf8(check.stdout).unwrap();
    assert!(report.contains("OK: 0 error(s), 0 warning(s)"), "{report}");
    check_installed_branding(&system);
    check_stock_inventory(&system);
    check_installed_menus(&system);
    check_stock_menus(&system);
    check_installed_language(&system);
    check_installed_displays(&system);
    check_logo(&system).await;
    for file in [
        "max.ctl",
        "access.ctl",
        "filearea.ctl",
        "msgarea.ctl",
        "menus.ctl",
        "language.ctl",
        "protocol.ctl",
        "M/impv4.mh",
        "M/Class.mex",
        "Misc/Bad_Pwd.mec",
        "Misc/Bad_Pwd.mer",
    ] {
        let text = fs::read_to_string(system.join(file)).unwrap();
        assert!(text.contains("SPDX-License-Identifier: MIT"));
        assert!(!text.contains(secret));
    }

    set_ban_attempts(&system, 10);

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
    daemon
        .database()
        .read(|db| {
            assert!(messages::area_by_tag(db, "GENERAL")?.is_some());
            assert!(messages::area_by_tag(db, "SYSOP")?.is_some());
            assert!(stored_files::area_by_tag(db, "UPLOADS")?.is_some());
            Ok(())
        })
        .unwrap();
    assert!(
        !fs::read(system.join("Imperator.db"))
            .unwrap()
            .windows(secret.len())
            .any(|bytes| bytes == secret.as_bytes())
    );

    tokio::time::timeout(Duration::from_secs(15), check_transports(&daemon))
        .await
        .unwrap();
    check_signup_and_login(&daemon).await;
    check_menu_snapshots(&daemon, secret).await;
    check_stock_menu_commands(&daemon, secret).await;
    check_key_editor(&system);
    check_failed_password_display(&daemon).await;
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

fn set_ban_attempts(system: &Path, attempts: u32) {
    let max_ctl = system.join("max.ctl");
    let contents = fs::read_to_string(&max_ctl).unwrap();
    assert!(contents.contains("    Nodes 4\n"));
    fs::write(
        &max_ctl,
        contents.replace(
            "    Nodes 4\n",
            &format!("    Nodes 4\n    Ban Attempts {attempts}\n"),
        ),
    )
    .unwrap();
}

fn check_stock_inventory(system: &Path) {
    let paths = SysPath::new(system).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system");
    let exceptions = [
        "m/dorinfo.mex",
        "m/forcepwd.mex",
        "m/mexbank.mex",
        "m/pstat.mex",
        "m/regress.mex",
        "misc/callinfo.mec",
        "misc/doorsys.mec",
        "misc/dorinfo.mec",
        "misc/mexbank.mec",
        "misc/mexbank.mer",
        "misc/outside.mec",
        "misc/wwiv.mec",
    ];
    let mut unmatched = Vec::new();
    for folder in ["Hlp", "Misc", "Rip", "M"] {
        for entry in fs::read_dir(fixture.join(folder)).unwrap() {
            let file = entry.unwrap().file_name().into_string().unwrap();
            let Some((base, extension)) = file.rsplit_once('.') else {
                continue;
            };
            let outputs = match extension.to_ascii_lowercase().as_str() {
                "mec" => &["bbs", "gbs"][..],
                "mer" => &["rbs"],
                "mex" => &["vm"],
                _ => continue,
            };
            let relative = format!("{folder}/{file}");
            if !paths.resolve(&relative).unwrap().is_file() {
                unmatched.push(relative.to_ascii_lowercase());
                continue;
            }
            for output in outputs {
                let path = paths.resolve(&format!("{folder}/{base}.{output}")).unwrap();
                let bytes =
                    fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                assert!(!bytes.is_empty(), "{} is empty", path.display());
                if *output == "vm" {
                    imp_mex::Program::parse(&bytes).unwrap();
                }
            }
        }
    }
    unmatched.sort_unstable();
    assert_eq!(unmatched, exceptions);
}

fn check_installed_menus(system: &Path) {
    let (config, _) = SystemConfig::load(system.join("max.ctl")).unwrap();
    let menus = MenuDefinitions::parse(&config).unwrap();
    let matrix = include_str!("../../../docs/compatibility.md")
        .split("## 2. Menu commands")
        .nth(1)
        .unwrap()
        .split("## 3.")
        .next()
        .unwrap();
    let paths = SysPath::new(system).unwrap();
    let variant = Variant {
        mode: VideoMode::Tty,
        rip: false,
        language: None,
    };
    for menu in &menus.menus {
        if let Some(header) = &menu.header_file {
            check_installed_display(
                &paths,
                &header.path,
                Variant {
                    rip: header.levels.rip,
                    ..variant
                },
            );
        }
        for option in &menu.options {
            let keyword = option.keyword.to_ascii_lowercase();
            let row = matrix
                .lines()
                .filter(|row| row.starts_with("| `"))
                .find(|row| {
                    row.split('|')
                        .nth(1)
                        .unwrap()
                        .contains(&format!("`{keyword}`"))
                })
                .unwrap_or_else(|| panic!("missing compatibility row for {keyword}"));
            assert!(row.contains("| IMPLEMENTED |"), "{row}");
            match option.command {
                MenuCommand::DisplayFile => {
                    check_installed_display(&paths, option.argument.as_deref().unwrap(), variant);
                }
                MenuCommand::Mex => {
                    check_mex_image(&paths, option.argument.as_deref().unwrap());
                }
                _ => {}
            }
        }
    }
    assert!(system.join("File").join("Uploads").is_dir());
}

fn check_stock_menus(system: &Path) {
    let load = |root: &Path| {
        let (config, _) = SystemConfig::load(root.join("max.ctl")).unwrap();
        MenuDefinitions::parse(&config).unwrap()
    };
    let stock = load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system"));
    let installed = load(system);
    let mut missing = BTreeSet::new();
    for menu in &stock.menus {
        let name = menu.names[0].to_ascii_uppercase();
        let Some(counterpart) = installed.find(&name) else {
            missing.insert(name);
            continue;
        };
        for option in &menu.options {
            let present = counterpart.options.iter().any(|other| {
                other.command == option.command
                    || option.command == MenuCommand::DisplayMenu
                        && matches!(other.command, MenuCommand::LinkMenu | MenuCommand::Return)
            });
            if !present {
                missing.insert(format!("{name} {}", option.keyword.to_ascii_lowercase()));
            }
        }
    }
    // Explained in docs/v3-reference/install-layout.md.
    let exceptions = [
        "CHANGE chg_alias",
        "CHAT goodbye",
        "EDIT",
        "FILE goodbye",
        "FILE press_enter",
        "MAIN press_enter",
        "MAIN who_is_on",
        "MESSAGE goodbye",
        "SYSOP xtern_run",
    ];
    assert_eq!(missing.into_iter().collect::<Vec<_>>(), exceptions);
}

fn check_installed_display(paths: &SysPath, path: &str, variant: Variant<'_>) {
    match files::resolve(paths, path, variant).unwrap() {
        Source::File(path, Format::Compiled) => assert!(path.is_file()),
        Source::Mex(script) => check_mex_image(paths, &script),
        source @ Source::File(..) => panic!("unexpected source for {path}: {source:?}"),
    }
}

fn check_mex_image(paths: &SysPath, script: &str) {
    let path = paths
        .resolve_with_extensions(script, &[".vm"])
        .unwrap()
        .unwrap_or_else(|| panic!("missing VM image for {script}"));
    imp_mex::Program::parse(&fs::read(path).unwrap()).unwrap();
}

async fn check_menu_snapshots(daemon: &Daemon, secret: &str) {
    let address = daemon.address(Transport::Telnet).unwrap();
    for (mode, reply) in [
        ("tty", b"".as_slice()),
        ("ansi", b"\x1b[?1;2c"),
        ("rip", b"RIPSCRIP015400\x1b[?1;2cy"),
    ] {
        let mut caller = TcpStream::connect(address).await.unwrap();
        read_until(&mut caller, "\x1b[c").await;
        if !reply.is_empty() {
            caller.write_all(reply).await.unwrap();
        }
        read_until(&mut caller, "Name: ").await;
        caller.write_all(b"Test Operator\r").await.unwrap();
        read_until(&mut caller, "Password: ").await;
        caller
            .write_all(format!("{secret}\r").as_bytes())
            .await
            .unwrap();
        let screen = read_until(&mut caller, "Select an option: ").await;
        let title = screen.find("Imperator lobby:").unwrap();
        let start = if mode == "rip" {
            screen.find("!|*|e|c0B|T0010Imperator lobby").unwrap()
        } else {
            screen[..title].rfind('\n').map_or(0, |i| i + 1)
        };
        let menu = &screen[start..];
        assert_eq!(menu.contains('\x1b'), mode != "tty", "{menu:?}");
        let snapshot = menu
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
            .replace('\x1b', "<ESC>");
        insta::assert_snapshot!(format!("fresh-menu-{mode}"), snapshot);
        caller.write_all(b"#\r").await.unwrap();
        let operator = read_until(&mut caller, "Select an option: ").await;
        assert!(operator.contains("Edit an account"), "{operator}");
        if mode == "rip" {
            caller.write_all(b"b\r").await.unwrap();
            read_until(&mut caller, "Select an option: ").await;
            caller.write_all(b"f\r").await.unwrap();
            let file_desk = read_until(&mut caller, "Select an option: ").await;
            assert!(
                file_desk.contains("!|*|e|c0B|T0010Imperator file desk"),
                "{file_desk}"
            );
            assert!(file_desk.contains("Choose a file area"), "{file_desk}");
        }
        caller.shutdown().await.unwrap();
    }
}

async fn check_stock_menu_commands(daemon: &Daemon, secret: &str) {
    let address = daemon.address(Transport::Telnet).unwrap();
    let mut caller = TcpStream::connect(address).await.unwrap();
    read_until(&mut caller, "Name: ").await;
    caller.write_all(b"Test Operator\r").await.unwrap();
    read_until(&mut caller, "Password: ").await;
    caller
        .write_all(format!("{secret}\r").as_bytes())
        .await
        .unwrap();
    read_until(&mut caller, "Select an option: ").await;
    for (key, expected) in [(b"s\r", "Calls:"), (b"b\r", "Board bulletins")] {
        caller.write_all(key).await.unwrap();
        let screen = read_until(&mut caller, "Select an option: ").await;
        assert!(screen.contains(expected), "{screen}");
    }

    check_account_settings(&mut caller).await;

    caller.write_all(b"o\r").await.unwrap();
    let reader = read_until(&mut caller, "Select an option: ").await;
    assert!(reader.contains("Download a QWK packet"), "{reader}");
    caller.write_all(b"?\r").await.unwrap();
    let help = read_until(&mut caller, "Select an option: ").await;
    assert!(help.contains("Tag the message areas"), "{help}");
    daemon
        .database()
        .write(|db| {
            let area = messages::area_by_tag(db, "GENERAL")?.unwrap();
            messages::append(
                db,
                area.id,
                &messages::MessageData {
                    from_name: "Test Operator".into(),
                    to_name: "All".into(),
                    subject: "Fresh packet".into(),
                    body: "Imperator offline reader check.".into(),
                    ..messages::MessageData::default()
                },
            )
        })
        .unwrap();
    caller.write_all(b"d\r").await.unwrap();
    for (prompt, answer) in [
        ("Browse areas", "c"),
        ("Messages [N]", "a"),
        ("Output [L]", "q"),
    ] {
        read_until(&mut caller, prompt).await;
        caller
            .write_all(format!("{answer}\r").as_bytes())
            .await
            .unwrap();
    }
    read_until(
        &mut caller,
        "Start a Zmodem download for IMPERATR.QWK (1 message(s)) now.",
    )
    .await;
    let mut cancel = vec![0x18; 10];
    cancel.extend([0x08; 10]);
    caller.write_all(&cancel).await.unwrap();
    read_until(&mut caller, "Select an option: ").await;
    caller.write_all(b"m\r").await.unwrap();
    read_until(&mut caller, "Select an option: ").await;

    caller.write_all(b"$\r").await.unwrap();
    let samples = read_until(&mut caller, "Select an option: ").await;
    assert!(samples.contains("MEX samples"), "{samples}");
    caller.write_all(b"3\r").await.unwrap();
    read_until(&mut caller, "Birth date").await;
    caller.write_all(b"2000.02.29\r").await.unwrap();
    read_until(&mut caller, "Select an option: ").await;
    caller.write_all(b"d\r").await.unwrap();
    let queue = read_until(&mut caller, "Select an option: ").await;
    assert!(queue.contains("Your download queue is empty."), "{queue}");

    let user = daemon
        .database()
        .read(|conn| users::find_by_name(conn, "Test Operator"))
        .unwrap()
        .unwrap();
    assert_eq!(
        (user.dob_year, user.dob_month, user.dob_day),
        (Some(2000), Some(2), Some(29))
    );
}

async fn check_account_settings(caller: &mut TcpStream) {
    let select = "Select an option: ";
    caller.write_all(b"c\r").await.unwrap();
    let settings = read_until(caller, select).await;
    assert!(settings.contains("Toggle hotkeys"), "{settings}");
    for (keys, expected) in [
        (b"t\r".as_slice(), "Hotkeys on."),
        (b"t", "Hotkeys off."),
        (b"e\r", "Message editor: line editor."),
        (b"e\r", "TTY mode uses the line editor"),
    ] {
        caller.write_all(keys).await.unwrap();
        let screen = read_until(caller, select).await;
        assert!(screen.contains(expected), "{screen}");
    }

    caller.write_all(b"v\r").await.unwrap();
    read_until(caller, "Video [TTY/ANSI/AVATAR]").await;
    caller.write_all(b"ansi\r").await.unwrap();
    read_until(caller, select).await;
    for (preference, expected) in [
        (None, "ImpEd INS"),
        (Some("Message editor: line editor."), "Enter message text"),
        (Some("Message editor: full-screen editor."), "ImpEd INS"),
    ] {
        if let Some(preference) = preference {
            caller.write_all(b"e\r").await.unwrap();
            let screen = read_until(caller, select).await;
            assert!(screen.contains(preference), "{screen}");
        }
        caller.write_all(b"b\r").await.unwrap();
        read_until(caller, select).await;
        caller.write_all(b"m\r").await.unwrap();
        read_until(caller, select).await;
        caller.write_all(b"e\r").await.unwrap();
        read_until(caller, "To (Enter cancels): ").await;
        caller.write_all(b"All\r").await.unwrap();
        read_until(caller, "Subject (Enter cancels): ").await;
        caller.write_all(b"Editor check\r").await.unwrap();
        read_until(caller, expected).await;
        if expected == "ImpEd INS" {
            caller.write_all(b"\x0bq").await.unwrap();
        } else {
            caller.write_all(b".\r").await.unwrap();
            read_until(caller, "Edit command: ").await;
            caller.write_all(b"a\r").await.unwrap();
        }
        read_until(caller, select).await;
        caller.write_all(b"b\r").await.unwrap();
        read_until(caller, select).await;
        caller.write_all(b"c\r").await.unwrap();
        read_until(caller, select).await;
    }
    caller.write_all(b"b\r").await.unwrap();
    read_until(caller, select).await;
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

    let v4_symbols = [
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
    ];
    for symbol in v4_symbols {
        assert!(installed.symbol(symbol).is_some(), "missing {symbol}");
        if symbol.starts_with("v4_") {
            let symbol = installed.symbol(symbol).unwrap();
            assert!(installed.table.alternate(symbol.number).is_some());
        }
    }
}

fn check_product_text(text: &str) {
    for word in text.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_') {
        assert!(
            !["maximus", "maxed", "v3", "v4"].contains(&word.to_ascii_lowercase().as_str()),
            "old product branding in default content: {text}"
        );
    }
}

fn check_installed_branding(system: &Path) {
    let paths = SysPath::new(system).unwrap();
    let (config, _) = SystemConfig::load(system.join("max.ctl")).unwrap();
    let reader = ReaderSettings::parse(&config).unwrap();
    assert_eq!(reader.packet_name.as_deref(), Some("IMPERATR"));
    assert_eq!(reader.diagnostics, []);
    let installed = MadFile::load("Lang/english.mad", &paths, V3Platform::Nt).unwrap();
    for heap in &installed.table.heaps {
        for bytes in heap.strings.iter().chain(&heap.alternates) {
            let text = expand_rle(bytes);
            check_product_text(&String::from_utf8_lossy(&text));
        }
    }
    for folder in ["Hlp", "Misc", "Rip"] {
        for entry in fs::read_dir(system.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("mec" | "mer")
            ) {
                check_product_text(&String::from_utf8_lossy(&fs::read(path).unwrap()));
            }
        }
    }
}

fn check_installed_displays(system: &Path) {
    let paths = SysPath::new(system).unwrap();
    for (name, folder) in [
        ("Logo", "Misc"),
        ("Welcome", "Misc"),
        ("Application", "Misc"),
        ("NewUser1", "Misc"),
        ("NewUser2", "Misc"),
        ("ByeBye", "Misc"),
        ("Busy", "Misc"),
        ("TimeWarn", "Misc"),
        ("DayLimit", "Misc"),
        ("NotFound", "Misc"),
        ("BadLogon", "Misc"),
        ("Bad_Pwd", "Misc"),
        ("Contents", "Hlp"),
        ("Main", "Hlp"),
    ] {
        let base = format!("{folder}\\{name}");
        for extension in ["mec", "mer", "bbs", "gbs", "rbs"] {
            assert!(
                system
                    .join(folder)
                    .join(format!("{name}.{extension}"))
                    .is_file()
            );
        }
        for (variant, expected_file) in [
            (
                Variant {
                    mode: VideoMode::Tty,
                    rip: false,
                    language: Some("english"),
                },
                format!("{name}.bbs"),
            ),
            (
                Variant {
                    mode: VideoMode::Ansi,
                    rip: false,
                    language: Some("english"),
                },
                format!("{name}.gbs"),
            ),
            (
                Variant {
                    mode: VideoMode::Ansi,
                    rip: true,
                    language: Some("english"),
                },
                format!("{name}.rbs"),
            ),
        ] {
            let Source::File(path, Format::Compiled) =
                files::resolve(&paths, &base, variant).unwrap()
            else {
                panic!("{base} did not resolve to a compiled display");
            };
            assert_eq!(path.file_name().unwrap().to_string_lossy(), expected_file);
        }
    }
}

async fn check_logo(system: &Path) {
    let source = fs::read(system.join("Misc/Logo.mec")).unwrap();
    assert_eq!(source, include_bytes!("../src/content/Misc/Logo.mec"));
    let paths = SysPath::new(system).unwrap();
    let compiled = imp_display::compiler::compile(
        &paths,
        "Misc/Logo.mec",
        imp_display::compiler::SourceKind::Mec,
    )
    .unwrap();
    assert_eq!(fs::read(system.join("Misc/Logo.bbs")).unwrap(), compiled);
    assert_eq!(fs::read(system.join("Misc/Logo.gbs")).unwrap(), compiled);

    let caller = AccessContext {
        privilege: 0,
        real_privilege: 0,
        keys: 0,
        name: String::new(),
        alias: String::new(),
    };
    let access = AccessEvaluator::default();
    let rip = files::read(system.join("Misc").join("Logo.rbs"), Format::Compiled)
        .await
        .unwrap();
    let mut host = DisplayTestHost::new();
    let profile = Profile {
        access: &access,
        caller: &caller,
        class_keys: &[],
        rip: true,
        columns: 80,
        art: ArtOptions::default(),
    };
    interpreter::render(
        rip.bytes,
        TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8),
        &profile,
        &mut host,
    )
    .await
    .unwrap();
    insta::assert_snapshot!(
        "fresh-logo-rip",
        String::from_utf8_lossy(host.screen.raw()).into_owned()
    );
}

struct DisplayTestHost {
    screen: VirtualScreen,
}

impl DisplayTestHost {
    fn new() -> Self {
        Self {
            screen: VirtualScreen::new(24, 80, OutputCharset::Utf8),
        }
    }
}

impl Host for DisplayTestHost {
    fn write(&mut self, bytes: &[u8]) -> impl Future<Output = io::Result<()>> + Send {
        self.screen.feed(bytes);
        ready(Ok(()))
    }

    fn load(&mut self, name: &str) -> impl Future<Output = io::Result<Document>> + Send {
        ready(Err(io::Error::other(name.to_owned())))
    }

    fn action(&mut self, _action: Action<'_>) -> impl Future<Output = io::Result<Response>> + Send {
        ready(Ok(Response::Continue))
    }

    fn value(&self, family: Family, code: u8, _fixed: &[u8]) -> Option<String> {
        (family == Family::Maximus && code == 3).then(|| "Snapshot BBS".to_owned())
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

async fn check_signup_and_login(daemon: &Daemon) {
    let address = daemon.address(Transport::Telnet).unwrap();
    let secret = "fresh signup password";
    let mut caller = TcpStream::connect(address).await.unwrap();
    read_until(&mut caller, "Name: ").await;
    caller.write_all(b"Fresh Caller\r").await.unwrap();
    let application = read_until(&mut caller, "Apply for an account").await;
    assert!(application.contains("Account not found"));
    caller.write_all(b"y\r").await.unwrap();
    let city = read_until(&mut caller, "City or location: ").await;
    assert!(city.contains("Create your Imperator account"));
    caller.write_all(b"Seattle\r").await.unwrap();
    let password = read_until(&mut caller, "Choose a password: ").await;
    assert!(password.contains("A little about you"));
    caller
        .write_all(format!("{secret}\r").as_bytes())
        .await
        .unwrap();
    read_until(&mut caller, "Repeat the password: ").await;
    caller
        .write_all(format!("{secret}\r").as_bytes())
        .await
        .unwrap();
    read_until(&mut caller, "Video [").await;
    caller.write_all(b"ANSI\r").await.unwrap();
    read_until(&mut caller, "Charset [").await;
    caller.write_all(b"UTF-8\r").await.unwrap();
    read_until(&mut caller, "Colours [").await;
    caller.write_all(b"256\r").await.unwrap();
    let created = read_until(&mut caller, "Select an option: ").await;
    assert!(created.contains("Your display preferences"));
    assert!(created.contains("Welcome to "));
    drop(caller);

    let mut caller = TcpStream::connect(address).await.unwrap();
    read_until(&mut caller, "Name: ").await;
    caller.write_all(b"Fresh Caller\r").await.unwrap();
    read_until(&mut caller, "Password: ").await;
    caller
        .write_all(format!("{secret}\r").as_bytes())
        .await
        .unwrap();
    let signed_in = read_until(&mut caller, "Select an option: ").await;
    assert!(signed_in.contains("Welcome to "));
    assert!(!signed_in.contains(secret));
    assert!(signed_in.contains("Imperator lobby:"));
    assert!(!signed_in.contains("Operator desk"));
    assert!(!signed_in.contains("MEX samples"));
    caller.write_all(b"m\r").await.unwrap();
    let message = read_until(&mut caller, "Select an option: ").await;
    assert!(message.contains("Leave a private comment"), "{message:?}");
    caller.write_all(b"c\r").await.unwrap();
    read_until(&mut caller, "Comment subject").await;
    caller.write_all(b"Hello operator\r").await.unwrap();
    read_until(&mut caller, "Enter your private comment.").await;
    caller
        .write_all(b"Thanks for the board.\r.\r")
        .await
        .unwrap();
    let message = read_until(&mut caller, "Select an option: ").await;
    assert!(message.contains("Saved."), "{message}");
    daemon
        .database()
        .read(|db| {
            let area = messages::area_by_tag(db, "SYSOP")?.unwrap();
            let message = messages::by_number(db, area.id, 1)?.unwrap().data;
            assert_eq!(message.to_name, "Test Operator");
            assert!(message.attributes.contains(messages::Attributes::PRIVATE));
            Ok(())
        })
        .unwrap();
    caller.write_all(b"b\r").await.unwrap();
    read_until(&mut caller, "Select an option: ").await;
    caller.write_all(b"f\r").await.unwrap();
    let files = read_until(&mut caller, "Select an option: ").await;
    for option in ["About file areas", "Download files", "Upload files"] {
        assert!(files.contains(option), "{files}");
    }
    caller.write_all(b"b\r").await.unwrap();
    read_until(&mut caller, "Select an option: ").await;
    caller.write_all(b"/\r").await.unwrap();
    let help = read_until(&mut caller, "Select an option: ").await;
    assert!(help.contains("Access classes"), "{help}");
    caller.write_all(b"l\r").await.unwrap();
    let classes = read_until(&mut caller, "Select an option: ").await;
    for class in ["Normal", "Sysop"] {
        assert!(
            classes.contains(&format!(
                "{class}: 45 minutes per call, 60 minutes per day."
            )),
            "{classes}"
        );
    }
}

async fn check_failed_password_display(daemon: &Daemon) {
    let address = daemon.address(Transport::Telnet).unwrap();
    let mut caller = TcpStream::connect(address).await.unwrap();
    read_until(&mut caller, "Name: ").await;
    caller.write_all(b"Test Operator\r").await.unwrap();
    read_until(&mut caller, "Password: ").await;
    for _ in 0..4 {
        caller.write_all(b"incorrect-password\r").await.unwrap();
        read_until(&mut caller, "Password: ").await;
    }
    caller.write_all(b"incorrect-password\r").await.unwrap();
    let mut output = Vec::new();
    tokio::time::timeout(Duration::from_secs(15), caller.read_to_end(&mut output))
        .await
        .unwrap()
        .unwrap();
    let output = String::from_utf8_lossy(&output);
    assert!(output.contains("Sign-in attempts exhausted."), "{output}");
    assert!(
        output.contains("Never include your current or proposed password"),
        "{output}"
    );
    assert!(!output.contains("incorrect-password"), "{output}");
    assert!(!output.contains("Select an option: "), "{output}");
}

async fn read_until(stream: &mut TcpStream, needle: &str) -> String {
    tokio::time::timeout(Duration::from_secs(15), async {
        let mut bytes = Vec::new();
        let mut chunk = [0; 512];
        loop {
            let count = stream.read(&mut chunk).await.unwrap();
            assert_ne!(count, 0, "connection ended before {needle:?}: {bytes:?}");
            bytes.extend_from_slice(&chunk[..count]);
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if text.contains(needle) {
                return text;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {needle:?}"))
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
        let mut command = impctl();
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
        read_until_login(&mut caller).await;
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
    while !String::from_utf8_lossy(&text).contains("Name: ") {
        match channel.wait().await {
            Some(ChannelMsg::Data { data }) => {
                text.extend_from_slice(&data);
                if String::from_utf8_lossy(&text).contains("Enable RIP graphics? [Y/n] ") {
                    channel.data(&b"n"[..]).await.unwrap();
                    text.clear();
                }
            }
            Some(_) => {}
            None => panic!("SSH closed before the login prompt: {text:?}"),
        }
    }
}

async fn read_until_login(stream: &mut TcpStream) {
    let mut text = Vec::new();
    let mut chunk = [0; 512];
    while !String::from_utf8_lossy(&text).contains("Name: ") {
        let count = stream.read(&mut chunk).await.unwrap();
        assert_ne!(
            count, 0,
            "connection ended before the login prompt: {text:?}"
        );
        text.extend_from_slice(&chunk[..count]);
        if String::from_utf8_lossy(&text).contains("Enable RIP graphics? [Y/n] ") {
            stream.write_all(b"n").await.unwrap();
            text.clear();
        }
    }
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
    let output = impctl()
        .args(["init", "--non-interactive"])
        .arg(&existing)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not empty"));
    assert_eq!(fs::read(existing.join("keep.txt")).unwrap(), b"keep me");
    assert_eq!(fs::read_dir(existing).unwrap().count(), 1);

    let missing = temp.path().join("missing");
    let output = impctl()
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
