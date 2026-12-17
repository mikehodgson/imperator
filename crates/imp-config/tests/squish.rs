//! Squish site configuration, sidecar files, and BBS area linkage tests.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use imp_config::squish::{AreaKind, DupeCheck, LoadError, RouteAction, SquishConfig, SquishOption};
use imp_config::{AreaDefinitions, MessageBaseFormat, Severity, SystemConfig};
use imp_core::ftn_address::{FtnAddress, FtnFlavour};
use imp_paths::SysPath;

const SQUISH: &[u8] = br"
; Synthetic migration example
Address 2:244/22.4 321/17@othernet
NetFile NoPkt NoEcho Spool\Incoming
Outbound Spool\Outbound 2
Outbound Spool\Private 14
AreasBBS conf\Areas.BBS
Routing conf\Route.Cfg
Compress Compress.Cfg
Origin Default station
DupeCheck MsgId
Duplicates 2500
KillDupes
DupeLongHeader
Secure
Password 2:244/8 pass123
DefaultPacker ZIP
Pack TAR 8 9
GateRoute Express 2:244/8 2:244/All Except 2:244/9
ZoneGate 2:244/8 3:All/All
EchoArea Crossroads Message\Crossroads -$ -p2:244/22.4 8 9.1 0
NetArea MATRIX Message\Matrix
BadArea BAD Message\Bad
DupeArea DUPES Message\Dupes
ObsoleteThing No
";

#[test]
fn loads_sidecars_and_links_local_echoes_by_tag() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("CONF")).unwrap();
    fs::write(root.join("squish.cfg"), SQUISH).unwrap();
    fs::write(
        root.join("CONF").join("areas.bbs"),
        b"; old comment \0\r\nCrossroads Station!Some Sysop\r\n$ Message\\MixedCase crossroads 2:244/11 8\r\n#$Message\\Transit TRANSIT 244/23\r\nMessage\\Unknown UNKNOWN 244/24\r\nMessage\\Duplicate DUAL 244/25\r\n\x1a",
    )
    .unwrap();
    fs::write(
        root.join("CONF").join("route.cfg"),
        b"Send Direct 2:244/9\nRoute Normal File NoArc 2:244/8 2:244/All\nHostRoute Hold 2:244/8 2:321/All\nDOS echo not executed\n",
    )
    .unwrap();
    let control = root.join("msgarea.ctl");
    fs::write(
        &control,
        "
MsgDivisionBegin network Normal menu Network
MsgArea general
 Style EchoMail
 Tag cROSSROADS
End MsgArea
MsgDivisionEnd
MsgArea a
 Tag DUAL
End MsgArea
MsgArea b
 Tag dual
End MsgArea
",
    )
    .unwrap();
    let paths = SysPath::new(root).unwrap();
    let mut config = SquishConfig::load(&paths, "squish.cfg").unwrap();
    let (ctl, _) = SystemConfig::load(&control).unwrap();
    config.link_message_areas(&AreaDefinitions::parse(&ctl).unwrap());

    assert_eq!(config.addresses[0].point, 4);
    assert_eq!(
        config.addresses[1],
        FtnAddress::parse("2:321/17@othernet").unwrap()
    );
    assert_eq!(config.inbound[0].path, r"Spool\Incoming");
    assert!(config.inbound[0].no_pkt && config.inbound[0].no_echo && !config.inbound[0].no_arc);
    assert_eq!(config.outbound[1].zone, Some(14));
    assert_eq!(config.origin.as_deref(), Some("Crossroads Station"));
    assert_eq!(config.duplicates.limit, 2500);
    assert_eq!(config.duplicates.check, DupeCheck::MsgId);
    assert!(config.duplicates.kill && config.duplicates.long_header);
    assert!(config.options.contains(&SquishOption::Secure));

    let echo = &config.areas[0];
    assert_eq!(echo.path, r"Message\MixedCase");
    assert_eq!(echo.message_area.as_deref(), Some("network.general"));
    assert_eq!(echo.format, MessageBaseFormat::Squish);
    assert_eq!(echo.primary.point, 4);
    assert_eq!(
        echo.links
            .iter()
            .map(FtnAddress::display_v3)
            .collect::<Vec<_>>(),
        ["2:244/8", "2:244/9.1", "2:244/0", "2:244/11",]
    );
    assert_eq!(config.areas[1].kind, AreaKind::Net);
    assert!(config.areas[4].passthrough);
    assert!(config.areas[6].message_area.is_none());

    let gate = &config.routes[0];
    assert_eq!(gate.flavour, Some(FtnFlavour::Crash));
    assert!(gate.destinations[0].matches(&FtnAddress::parse("2:244/9.1").unwrap()));
    assert!(gate.except[0].matches(&FtnAddress::parse("2:244/9").unwrap()));
    assert!(matches!(config.routes[1].action, RouteAction::ZoneGate(_)));
    assert!(matches!(config.routes[2].action, RouteAction::Send));
    assert!(matches!(config.routes[3].action, RouteAction::Route(_)));
    assert!(config.routes[3].files && config.routes[3].no_arc);
    assert!(matches!(config.routes[4].action, RouteAction::HostRoute(_)));
    assert_eq!(config.pack[0].destinations.len(), 2);
    assert_eq!(config.passwords[0].1.as_str(), "pass123");
    assert!(!format!("{config:?}").contains("pass123"));

    assert_eq!(config.diagnostics.len(), 4);
    for diagnostic in &config.diagnostics {
        assert_eq!(diagnostic.severity, Severity::Warning);
    }
    let unsupported = &config.diagnostics[0];
    assert_eq!(unsupported.location.line, 25);
    assert!(unsupported.location.file.ends_with("squish.cfg"));
    assert!(unsupported.message.contains("ObsoleteThing"));
    assert!(config.diagnostics[2].message.contains("missing"));
    assert!(config.diagnostics[3].message.contains("ambiguous"));
}

#[test]
fn rejects_malformed_recognized_statements_and_confines_sidecar_access() {
    let file = Path::new("squish.cfg");
    let error = SquishConfig::parse(file, b"Address 2:244/1\nDupeArea tag\n").unwrap_err();
    assert_eq!(error.location.line, 2);
    assert_eq!(error.severity, Severity::Error);
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join(file), b"AreasBBS ../outside.bbs\n").unwrap();
    let paths = SysPath::new(temp.path()).unwrap();
    assert!(matches!(
        SquishConfig::load(&paths, "squish.cfg"),
        Err(LoadError::Path(_))
    ));
}

#[test]
#[ignore = "set MAXIMUS_TEST_SQUISH_CFG to the published legacy sample"]
fn parses_published_squish_sample() {
    let file = std::env::var_os("MAXIMUS_TEST_SQUISH_CFG").unwrap();
    let file = Path::new(&file);
    let config = SquishConfig::parse(file, &fs::read(file).unwrap()).unwrap();
    assert_eq!(config.addresses.len(), 2);
    assert_eq!(config.inbound.len(), 1);
    assert_eq!(config.outbound.len(), 1);
    assert_eq!(config.duplicates.limit, 2000);
    assert_eq!(config.areas.len(), 3);
    assert_eq!(config.areas[0].kind, AreaKind::Net);
    assert_eq!(config.areas[1].kind, AreaKind::Bad);
    assert_eq!(config.areas[2].kind, AreaKind::Dupe);
    assert!(
        config
            .diagnostics
            .iter()
            .any(|d| d.message.contains("ArcmailAttach"))
    );
}
