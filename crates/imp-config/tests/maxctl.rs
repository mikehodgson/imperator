//! Semantic `max.ctl` parser tests.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::path::{Path, PathBuf};
use std::time::Duration;

use imp_config::{
    DisplayFileKeyword, EventActionKind, LogMode, MaxCtlSettings, NodelistVersion, SessionKeyword,
    SshGuest, SystemConfig, SystemFile, SystemPath, TossDirection, Transport,
};
use imp_core::charset::Charset;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

fn parse_text(text: &str) -> Result<MaxCtlSettings, imp_config::Diagnostic> {
    let temp = tempfile::tempdir().unwrap();
    let entry = temp.path().join("max.ctl");
    fs::write(&entry, text).unwrap();
    let (config, _) = SystemConfig::load(&entry)?;
    MaxCtlSettings::parse(&config)
}

#[test]
fn scheduled_actions_preserve_literal_arguments_and_bind_each_errorlevel() {
    let settings = parse_text(
        r#"
System Section
    Event Action 10 backup shared command "bin/nightly backup" "--name=Daily Copy" "%u"
    Event Action 20 inbound exclusive maxtoss in
    Event Action 21 outbound shared maxtoss out bin/tosser
    Event Action 30 sweep exclusive maintenance
End System Section
"#,
    )
    .unwrap();
    let actions = &settings.v4.event_actions;
    assert_eq!(
        actions
            .iter()
            .map(|action| action.errorlevel)
            .collect::<Vec<_>>(),
        [10, 20, 21, 30]
    );
    assert!(!actions[0].exclusive);
    assert_eq!(
        actions[0].kind,
        EventActionKind::Command {
            program: "bin/nightly backup".into(),
            args: vec!["--name=Daily Copy".into(), "%u".into()],
        }
    );
    assert!(actions[1].exclusive);
    assert_eq!(
        actions[1].kind,
        EventActionKind::Maxtoss {
            direction: TossDirection::In,
            program: None
        }
    );
    assert_eq!(
        actions[2].kind,
        EventActionKind::Maxtoss {
            direction: TossDirection::Out,
            program: Some("bin/tosser".into()),
        }
    );
    assert_eq!(actions[3].kind, EventActionKind::Maintenance);
}

#[test]
fn rejects_ambiguous_or_incomplete_action_mappings() {
    for (directive, expected) in [
        ("0 zero shared command tool", "nonzero errorlevel"),
        (
            "10 other shared command tool",
            "duplicate Event Action errorlevel",
        ),
        (
            "11 BACKUP shared command tool",
            "duplicate Event Action name",
        ),
        ("11 sweep shared maintenance", "exclusive maintenance"),
        ("11 toss exclusive maxtoss both", "maxtoss direction"),
        ("11 missing shared command", "event program"),
    ] {
        let error = parse_text(&format!(
            "System Section\nEvent Action 10 backup shared command tool\n\
             Event Action {directive}\nEnd System Section\n"
        ))
        .unwrap_err();
        assert!(error.message.contains(expected), "{error}");
    }
}

#[test]
fn retains_session_attachment_roots() {
    let settings = parse_text(
        "Session Section\n Attach Base Data\\Att\n Attach Path \"Data\\Attach Files\"\nEnd Session Section\n",
    )
    .unwrap();
    assert_eq!(
        settings
            .session
            .iter()
            .filter(|setting| setting.keyword == SessionKeyword::Attach)
            .map(|setting| setting
                .arguments
                .iter()
                .map(|token| token.text.as_str())
                .collect::<Vec<_>>()
                .join(" "))
            .collect::<Vec<_>>(),
        ["Attach Base Data\\Att", "Attach Path Data\\Attach Files"]
    );
}

#[test]
fn parses_the_v3_system_matrix_and_session_sections() {
    let (config, _) = SystemConfig::load(fixture_root().join("max.ctl")).unwrap();
    let settings = MaxCtlSettings::parse(&config).unwrap();

    assert_eq!(settings.system.name.as_deref(), Some("New Maximus System"));
    assert_eq!(
        settings.system.sysop.as_deref(),
        Some("New System Operator")
    );
    assert!(settings.system.snoop);
    assert_eq!(settings.system.log_file.as_deref(), Some("Max.Log"));
    assert_eq!(settings.system.log_mode, LogMode::Trace);
    assert_eq!(settings.system.task, 1);
    assert!(settings.system.password_encryption);
    assert!(
        settings
            .system
            .paths
            .contains(&(SystemPath::System, r"C:\Max\".to_owned()))
    );
    assert!(
        settings
            .system
            .files
            .contains(&(SystemFile::Password, "User".to_owned()))
    );
    assert_eq!(settings.matrix.len(), 26);
    assert_eq!(settings.nodelist_version, NodelistVersion::V7);
    assert_eq!(settings.session.len(), 70);
    assert_eq!(settings.logon_time_limit_minutes, 15);
    assert_eq!(settings.diagnostics.len(), 0);
    assert!(
        settings
            .session
            .iter()
            .all(|setting| !matches!(setting.keyword, SessionKeyword::Unknown(_)))
    );
    assert!(settings.session.iter().any(|setting| {
        setting.keyword == SessionKeyword::DisplayFile(DisplayFileKeyword::BadLogon)
    }));
    assert_eq!(
        settings.v4.listener(Transport::Telnet),
        Some(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 23)))
    );
    assert_eq!(settings.v4.listener(Transport::RLogin), None);
    assert_eq!(settings.v4.listener(Transport::Ssh), None);
    assert_eq!(settings.v4.database_path, "Imperator.db");
    assert_eq!(settings.v4.nodes, 32);
    assert_eq!(settings.v4.idle_timeout, Duration::from_mins(15));
    assert_eq!(settings.v4.charset_default, Charset::Cp437);
}

#[test]
fn applies_documented_v3_defaults_and_preserves_paths_with_spaces() {
    let defaults = parse_text("System Section\nEnd System Section\n").unwrap();
    assert_eq!(defaults.system.log_mode, LogMode::Terse);
    assert_eq!(defaults.system.task, 0);
    assert!(!defaults.system.snoop);
    assert!(defaults.system.password_encryption);
    assert_eq!(defaults.nodelist_version, NodelistVersion::V6);
    assert_eq!(defaults.logon_time_limit_minutes, 10);
    assert_eq!(defaults.v4.listener(Transport::Telnet).unwrap().port(), 23);
    assert_eq!(defaults.v4.listener(Transport::RLogin), None);
    assert_eq!(defaults.v4.listener(Transport::Ssh), None);

    let settings = parse_text(
        "System Section\n Path Misc New Folder\\\n File Password My User File\nEnd System Section\n",
    )
    .unwrap();
    assert!(
        settings
            .system
            .paths
            .contains(&(SystemPath::Misc, "New Folder\\".to_owned()))
    );
    assert!(
        settings
            .system
            .files
            .contains(&(SystemFile::Password, "My User File".to_owned()))
    );
}

#[test]
fn parses_v4_network_path_security_and_charset_settings() {
    let settings = parse_text(
        r"
System Section
    Listen Telnet 127.0.0.1:2323
    Listen RLogin off
    Listen SSH [::]:2222
    SSH HostKey Misc\ssh_host_ed25519_key
    SSH Guest new
    SSH AutoLogin off
    RLogin AutoLogin on
    Path Database data\max.db
    Path Remap C:\Max\ /opt/max
    Nodes 16
    Idle Timeout 45s
    Ban Rate 4
    Ban RateWindow 30s
    Ban Attempts 3
    Ban Window 2m
    Ban Duration 1h
    Ban Deny 192.0.2.0/24
    Ban Allow 2001:db8::1
    Proxy Allow 192.0.2.0/24
    Proxy Allow 2001:db8::1
    Admin Socket /tmp/imp-admin.sock
    Charset Default UTF-8
End System Section
",
    )
    .unwrap();

    assert_eq!(
        settings.v4.listener(Transport::Telnet),
        Some("127.0.0.1:2323".parse().unwrap())
    );
    assert_eq!(settings.v4.listener(Transport::RLogin), None);
    assert_eq!(
        settings.v4.listener(Transport::Ssh),
        Some(SocketAddr::V6(SocketAddrV6::new(
            Ipv6Addr::UNSPECIFIED,
            2222,
            0,
            0
        )))
    );
    assert_eq!(
        settings.v4.ssh_host_key.as_deref(),
        Some(r"Misc\ssh_host_ed25519_key")
    );
    assert_eq!(settings.v4.ssh_guest, Some(SshGuest::NewUser));
    assert!(!settings.v4.ssh_auto_login);
    assert!(settings.v4.rlogin_auto_login);
    assert_eq!(settings.v4.database_path, r"data\max.db");
    assert_eq!(settings.v4.path_remaps.len(), 1);
    assert_eq!(settings.v4.nodes, 16);
    assert_eq!(settings.v4.idle_timeout, Duration::from_secs(45));
    assert_eq!(settings.v4.ban_rate, 4);
    assert_eq!(settings.v4.ban_rate_window, Duration::from_secs(30));
    assert_eq!(settings.v4.ban_attempts, 3);
    assert_eq!(settings.v4.ban_window, Duration::from_secs(120));
    assert_eq!(settings.v4.ban_duration, Duration::from_secs(3600));
    assert_eq!(settings.v4.ban_deny, ["192.0.2.0/24"]);
    assert_eq!(settings.v4.ban_allow, ["2001:db8::1"]);
    assert_eq!(settings.v4.proxy_allow, ["192.0.2.0/24", "2001:db8::1"]);
    assert_eq!(
        settings.v4.admin_socket.as_deref(),
        Some("/tmp/imp-admin.sock")
    );
    assert_eq!(settings.v4.charset_default, Charset::Utf8);
}

#[test]
fn star_listener_binds_every_address() {
    let settings = parse_text(
        "System Section\n Listen Telnet *:2323\n Binkp Listen *:24554\nEnd System Section\n",
    )
    .unwrap();
    assert_eq!(
        settings.v4.listener(Transport::Telnet),
        Some("[::]:2323".parse().unwrap())
    );
    assert_eq!(
        settings.v4.binkp.listen,
        Some("[::]:24554".parse().unwrap())
    );
}

#[test]
fn debug_log_takes_a_path_and_optional_filter() {
    let parse = |line: &str| {
        parse_text(&format!("System Section\n {line}\nEnd System Section\n"))
            .unwrap()
            .v4
            .debug_log
    };
    assert_eq!(parse("Listen Telnet off"), None);
    let log = parse("Debug Log debug.log").unwrap();
    assert_eq!(
        (log.path.as_str(), log.filter.as_str()),
        ("debug.log", "info,imp=debug")
    );
    let log = parse("Debug Log \"logs/binkp trace.log\" info,imp_ftn=trace").unwrap();
    assert_eq!(
        (log.path.as_str(), log.filter.as_str()),
        ("logs/binkp trace.log", "info,imp_ftn=trace")
    );
    assert_eq!(parse("Debug Log off"), None);
    let temp = tempfile::tempdir().unwrap();
    let entry = temp.path().join("max.ctl");
    fs::write(
        &entry,
        "System Section\n Debug Log debug.log\nEnd System Section\n",
    )
    .unwrap();
    let (_, diagnostics) = SystemConfig::load(&entry).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn reports_invalid_v4_values_at_their_source_location() {
    for (directive, expected) in [
        ("Listen Telnet not-an-address", "invalid listener address"),
        ("Nodes 0", "Nodes must be greater than zero"),
        ("Ban Rate 0", "Ban Rate must be greater than zero"),
        ("Ban Deny 192.0.2.0/99", "invalid CIDR prefix length"),
        ("Proxy Allow 192.0.2.0/99", "invalid CIDR prefix length"),
        ("Charset Default KOI8-R", "unsupported Charset Default"),
        (
            "Binkp Auto-Toss maybe",
            "expected Binkp Auto-Toss On or Off",
        ),
    ] {
        let error = parse_text(&format!(
            "System Section\n {directive}\nEnd System Section\n"
        ))
        .unwrap_err();
        assert_eq!(error.location.line, 2);
        assert_eq!(error.message, expected);
    }

    let error =
        parse_text("System Section\n Listen SSH [::]:22\nEnd System Section\n").unwrap_err();
    assert_eq!(error.location.line, 2);
    assert_eq!(error.message, "Listen SSH requires SSH HostKey");
}

#[test]
fn retains_unknown_legacy_settings_without_failing_and_validates_known_values() {
    let settings =
        parse_text("System Section\n Path Unknown value\n No Password\nEnd System Section\n")
            .unwrap();
    assert_eq!(settings.system.other.len(), 2);
    assert_eq!(settings.diagnostics.len(), 2);
    assert_eq!(
        settings
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>(),
        ["unknown keyword: Unknown", "unknown keyword: Password"]
    );

    let settings =
        parse_text("Session Section\n Uses UnknownFile misc\\unknown\nEnd Session Section\n")
            .unwrap();
    assert_eq!(
        settings.diagnostics[0].message,
        "unknown display-file keyword: UnknownFile"
    );

    let error = parse_text("System Section\n Log Mode extremely-verbose\nEnd System Section\n")
        .unwrap_err();
    assert_eq!(error.message, "invalid Log Mode");
}

#[test]
fn accepts_v3_file_date_styles_and_locates_invalid_values() {
    for style in ["mm-dd-yy", "dd-mm-yy", "yy-mm-dd", "yymmdd"] {
        parse_text(&format!(
            "Session Section\n File Date Automatic {style}\nEnd Session Section\n"
        ))
        .unwrap();
    }

    let error =
        parse_text("Session Section\n File Date Automatic mm-dd-yy extra\nEnd Session Section\n")
            .unwrap_err();
    assert_eq!(error.location.line, 2);
    assert_eq!(error.location.column, 31);
    assert_eq!(error.message, "too many File Date values");
}
