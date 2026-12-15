//! Byte-level interoperability and lifecycle tests for drop files.

use std::fs;
use std::num::{NonZeroU8, NonZeroU32};
use std::process::Command;

use jiff::tz::TimeZone;
use max_door::dropfile::{
    Board, Caller, Disclosure, DoorIo, DropFile, Encoding, Format, Preferences, Role, Session,
    Terminal, Transport, Video,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn sample() -> Result<Session<'static>, jiff::Error> {
    Ok(Session {
        board: Board {
            software: "Maximus 4",
            name: "Retro Board",
            sysop: "Pat Operator",
            nodes: Some(12),
            qwk_id: Some("RETRO"),
            door_code: Some("game"),
            door_name: Some("A game"),
        },
        caller: Caller {
            alias: "J\u{f6}rg",
            number: 42,
            key: "u-179",
            access: 90,
            role: Role::User,
            language: Some("de-DE"),
            calls: 8,
            last_call: None,
            expires: None,
            disclosure: Disclosure::default(),
            preferences: Preferences {
                expert: Some(true),
                ..Preferences::default()
            },
        },
        terminal: Terminal {
            size: (132, 37),
            video: Video::Rip,
            cterm: Some("1.332"),
            rip: Some("1.54"),
            ..Terminal::default()
        },
        node: 2,
        transport: Some(Transport::Ssh),
        now: "2026-03-20T12:00:00Z".parse()?,
        zone: TimeZone::UTC,
        deadline: Some("2026-03-20T12:01:01Z".parse()?),
        idle_limit: None,
        local_display: false,
    })
}

#[test]
fn positional_legacy_formats() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut s = sample()?;
    s.caller.disclosure.real_name = Some("Joe Test");
    s.caller.disclosure.location = Some("Toronto");
    let com = DoorIo::LegacyCom {
        port: NonZeroU8::new(1).ok_or("COM1")?,
        rate: NonZeroU32::new(9600).ok_or("baud")?,
        fossil: true,
    };
    let door_sys = DropFile::create(temp.path(), Format::DoorSys, com, &s)?;
    assert_eq!(
        fs::read(door_sys.path())?,
        b"COM1:\r\n9600\r\n8\r\n2\r\nN\r\nN\r\nN\r\nN\r\nN\r\nJoe Test\r\nToronto\r\n\r\n\r\n\r\n90\r\n8\r\n00/00/00\r\n61\r\n2\r\nGR\r\n37\r\nY\r\n1\r\n1\r\n00/00/00\r\n42\r\nX\r\n0\r\n0\r\n0\r\n0\r\n"
    );
    let dorinfo = DropFile::create(temp.path(), Format::Dorinfo, com, &s)?;
    assert!(dorinfo.path().ends_with("DORINFO2.DEF"));
    assert_eq!(
        fs::read(dorinfo.path())?,
        b"Retro Board\r\nPat\r\nOperator\r\nCOM1\r\n9600 BAUD,N,8,1\r\n 0\r\nJOE\r\nTEST\r\nToronto\r\n1\r\n90\r\n2\r\n-1\r\n"
    );
    let chain = DropFile::create(temp.path(), Format::Chain, DoorIo::Stdio, &s)?;
    assert_eq!(
        fs::read(chain.path())?,
        b"42\r\nJ\x94rg\r\nJoe Test\r\n\r\n0\r\n\r\n0.0\r\n00/00/00\r\n132\r\n37\r\n90\r\n0\r\n0\r\n1\r\n1\r\n61\r\n.\\\r\n.\\\r\nMAX.LOG\r\n0\r\n0\r\nMaximus 4\r\nPat Operator\r\n0\r\n0\r\n0\r\n0\r\n0\r\n0\r\n8N1\r\n0\r\n"
    );
    Ok(())
}

#[test]
fn door32_records_only_actual_local_or_telnet_io() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut s = sample()?;
    let path = temp.path();
    let io = DoorIo::Socket {
        handle: 484,
        telnet: true,
    };
    let socket = DropFile::create(path, Format::Door32, io, &s)?;
    assert!(socket.path().ends_with("door32.sys"));
    assert_eq!(
        fs::read(socket.path())?,
        b"2\r\n484\r\n38400\r\nMaximus 4\r\n42\r\nJ\x94rg\r\nJ\x94rg\r\n90\r\n2\r\n3\r\n2\r\n"
    );
    assert!(DropFile::create(path, Format::Ini { utf8: false }, io, &s).is_err());
    assert!(DropFile::create(path, Format::Bbsdev, io, &s).is_err());
    assert!(DropFile::create(path, Format::Door32, DoorIo::Stdio, &s).is_err());
    assert!(DropFile::create(path, Format::Door32, DoorIo::Local, &s).is_err());
    s.transport = None;
    let local = DropFile::create(path, Format::Door32, DoorIo::Local, &s)?;
    assert!(fs::read(local.path())?.starts_with(b"0\r\n0\r\n0\r\n"));
    Ok(())
}

#[test]
fn bbsdev_utf8_fields_deadline_and_clean_socket() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut s = sample()?;
    s.caller.disclosure.real_name = Some("Do Not Send");
    s.caller.alias = " \tJ\u{f6}rg\r\nOne\u{85} ";
    let io = DoorIo::Socket {
        handle: 0x1234,
        telnet: false,
    };
    let file = DropFile::create(temp.path(), Format::Bbsdev, io, &s)?;
    assert_eq!(
        fs::read(file.path())?,
        "1.0\r\nsocket\r\n4660\r\n?J\u{f6}rg??One?\r\nu-179\r\n132\r\n37\r\nY\r\nY\r\n1.332\r\n2026-03-20T12:01:01Z\r\nIBM437\r\nde-DE\r\nMaximus 4\r\nRetro Board\r\nPat Operator\r\n90\r\n2\r\nN\r\n".as_bytes()
    );
    s.deadline = None;
    s.terminal.cterm = Some("not a revision");
    s.caller.language = Some("invalid language");
    let file = DropFile::create(temp.path(), Format::Bbsdev, DoorIo::Stdio, &s)?;
    let text = fs::read_to_string(file.path())?;
    assert!(text.starts_with("1.0\r\nstdio\r\n\r\n"));
    assert!(text.contains("Y\r\nY\r\n\r\n\r\nIBM437\r\nund\r\n"));
    assert_eq!(text.lines().count(), 19);
    Ok(())
}

#[test]
fn ini_cp437_disclosure_optional_fields_and_key_order() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut s = sample()?;
    s.caller.alias = " \u{a0}J\u{f6}rg\u{1a}\u{2603}\u{a0}";
    s.terminal.encoding = Encoding::Utf8;
    let file = DropFile::create(temp.path(), Format::Ini { utf8: false }, DoorIo::Stdio, &s)?;
    assert_eq!(
        fs::read(file.path())?,
        b"[file]\r\nFILE_TIME=2026-03-20T12:00:00+00:00\r\n[system]\r\nSYS_SOFTWARE=Maximus 4\r\nSYS_NAME=Retro Board\r\nSYS_OP=Pat Operator\r\nSYS_NODE_NUM=2\r\nSYS_NODE_COUNT=12\r\nSYS_QWKID=RETRO\r\n[comm]\r\nCOMM_TYPE=stdio\r\nCOMM_CHARSET=UTF-8\r\n[user]\r\nUSER_ALIAS=J\x94rg??\r\nUSER_NUMBER=42\r\nUSER_KEY=u-179\r\nUSER_PROTOCOL=ssh\r\nUSER_LANG=de-DE\r\n[terminal]\r\nTERM_TYPE=ansi\r\nTERM_COLS=132\r\nTERM_ROWS=37\r\nTERM_CHARSET=UTF-8\r\nTERM_RIP=1.54\r\nTERM_CTERM=1.332\r\n[session]\r\nTIME_LEFT=61\r\nLOCAL_DISPLAY=0\r\n[door]\r\nDOOR_CODE=game\r\nDOOR_NAME=A game\r\n[preferences]\r\nPREF_EXPERT=1\r\n"
    );
    Ok(())
}

#[test]
fn ini_utf8_bounds_rejects_bad_metadata_and_honors_opt_in() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut s = sample()?;
    let long = "\u{2603}".repeat(120);
    s.board.name = &long;
    s.board.sysop = " ";
    s.board.door_code = Some(&long);
    s.caller.disclosure.ip = Some("192.0.2.1".parse()?);
    s.terminal.cterm = Some("a.b");
    s.terminal.rip = None;
    s.transport = Some(Transport::Telnet);
    let mode = DoorIo::Socket {
        handle: 8192,
        telnet: true,
    };
    let format = Format::Ini { utf8: true };
    let file = DropFile::create(temp.path(), format, mode, &s)?;
    let text = fs::read_to_string(file.path())?;
    assert!(text.starts_with("[file]\r\nFILE_UTF8=1\r\n"));
    assert!(text.contains(&format!("SYS_NAME={}\r\n", "\u{2603}".repeat(74))));
    assert!(text.lines().all(|line| line.len() <= 255));
    assert!(text.contains("SYS_OP=?\r\n"));
    assert!(text.contains("COMM_TYPE=telnet\r\nCOMM_CHARSET=CP437\r\nCOMM_HANDLE=8192\r\n"));
    assert!(text.contains("TERM_RIP=unknown\r\n"));
    assert!(text.contains("USER_IP=192.0.2.1\r\n"));
    assert!(!text.contains("DOOR_CODE="));
    assert!(!text.contains("TERM_CTERM="));
    s.caller.key = "../not-an-id";
    assert!(DropFile::create(temp.path(), format, mode, &s).is_err());
    Ok(())
}

#[test]
fn private_workspaces_discover_closed_files_and_clean_up_failed_launches() -> TestResult {
    let temp = tempfile::tempdir()?;
    let parent = temp.path().join("node workspaces");
    let mut s = sample()?;
    let good = DropFile::create(&parent.join("2"), Format::Bbsdev, DoorIo::Stdio, &s)?;
    s.node = 3;
    let bad = DropFile::create(
        &parent.join("3"),
        Format::Ini { utf8: true },
        DoorIo::Stdio,
        &s,
    )?;
    let good_path = good.path().to_owned();
    let bad_path = bad.path().to_owned();
    assert_ne!(good_path.parent(), bad_path.parent());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            good_path
                .parent()
                .ok_or("parent")?
                .metadata()?
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }

    let mut child = Command::new(std::env::current_exe()?);
    child
        .args(["--exact", "discovery_child"])
        .arg("--nocapture");
    child.env("MAX_DOOR_DISCOVERY_TEST", &good_path);
    good.configure(&mut child);
    assert!(child.output()?.status.success());

    let mut unopened = Command::new(parent.join("does not exist"));
    bad.configure(&mut unopened);
    assert_eq!(
        unopened
            .get_envs()
            .find(|(k, _)| *k == "DOORDROP_INI")
            .and_then(|(_, v)| v),
        Some(bad_path.as_os_str())
    );
    assert!(unopened.spawn().is_err());
    drop(bad);
    assert!(!bad_path.exists());
    let renamed = good_path.with_extension("read");
    assert!(renamed.is_file());
    drop(good);
    assert!(!renamed.exists());
    Ok(())
}

#[test]
fn discovery_child() -> TestResult {
    if let Some(expected) = std::env::var_os("MAX_DOOR_DISCOVERY_TEST") {
        let path = std::path::PathBuf::from(std::env::var_os("BBSDEV_DRP").ok_or("missing path")?);
        assert_eq!(path, std::path::PathBuf::from(expected));
        assert!(path.is_absolute());
        assert!(std::env::var_os("DOORDROP_INI").is_none());
        assert!(fs::read(&path)?.ends_with(b"\r\nN\r\n"));
        // A child using exclusive file semantics can take ownership of the closed file.
        fs::rename(&path, path.with_extension("read"))?;
    }
    Ok(())
}
