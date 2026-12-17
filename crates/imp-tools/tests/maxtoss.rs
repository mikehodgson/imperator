//! Real CLI, shared database, and scheduled mail jobs.
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::Duration,
};

use imp_core::ftn_address::FtnAddress;
use imp_ftn::{
    bso::{self, AfterSend, Destination, Flavour},
    packet::{Header, Kind, Message, NetNode, Packet, Password},
};
use imp_paths::SysPath;
use imp_store::{
    Database,
    ftn::{self, ExportKind, NetmailDelivery},
    messages::{self, Attributes, MessageData},
};

const CLI: &str = env!("CARGO_BIN_EXE_imp-tools");

struct Site(tempfile::TempDir);

impl Site {
    fn new(squish: &str, events: &str) -> Self {
        let site = Self(tempfile::tempdir().unwrap());
        fs::write(
            site.at("max.ctl"),
            format!(
                "System Section\n Name Test BBS\n Listen Telnet 127.0.0.1:0\n \
             Path Database data/mail.db\n{events}End System Section\n\
             MsgArea discussion\n Style EchoMail\n Tag TEST\nEnd MsgArea\n",
            ),
        )
        .unwrap();
        fs::write(site.at("squish.cfg"), squish).unwrap();
        for dir in ["data", "inbound"] {
            fs::create_dir(site.at(dir)).unwrap();
        }
        site
    }

    fn at(&self, path: impl AsRef<Path>) -> PathBuf {
        self.0.path().join(path)
    }

    fn db(&self) -> Database {
        Database::open(self.at("data").join("mail.db")).unwrap()
    }

    fn cli(&self, command: &str) -> Output {
        Command::new(CLI)
            .args(["maxtoss", command, "--system"])
            .arg(self.at("max.ctl"))
            .env("MAX_LOG", "info")
            .output()
            .unwrap()
    }

    fn run(&self, command: &str) -> String {
        let result = self.cli(command);
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert!(result.status.success(), "{command}: {stderr}");
        stderr
    }
}

fn address(raw: &str) -> FtnAddress {
    FtnAddress::parse(raw).unwrap()
}

fn inbox_echo() -> Vec<u8> {
    Packet {
        header: Header {
            kind: Kind::Type2Plus,
            origin: address("2:244/1"),
            destination: address("2:244/2"),
            password: Password::new(b"PeerKey").unwrap(),
            timestamp: Some([2026, 0, 3, 10, 0, 0]),
            product: 0,
            revision: [0; 2],
        },
        messages: vec![Message {
            origin: NetNode { net: 244, node: 1 },
            destination: NetNode { net: 244, node: 2 },
            attributes: 0,
            cost: 0,
            date: *b"02 Jan 26  03:04:05",
            to: b"All".to_vec(),
            from: b"Remote writer".to_vec(),
            subject: b"Parent".to_vec(),
            text: b"AREA:TEST\r\x01MSGID: 2:244/1 0000abcd\rACCEPTED\rSEEN-BY: 244/1\r\x01PATH: 244/1\r".to_vec(),
        }],
    }.encode().unwrap()
}

const SQUISH: &str = "Address 2:244/2\nNetFile inbound\nOutbound spool\nSecure\n\
     Password 2:244/1 PeerKey\nEchoArea TEST echo 2:244/1 2:244/4\nNetArea NETMAIL netmail\n";

#[test]
fn scan_uses_edited_subscriptions_and_does_not_restore_removed_links() {
    use imp_store::ftn_links::{self, Link};
    let site = Site::new(SQUISH, " AreaFix Enable On\n");
    fs::write(site.at("inbound").join("parent.pkt"), inbox_echo()).unwrap();
    site.run("in");
    let db = site.db();
    db.write(|tx| {
        ftn_links::subscribe(tx, "TEST", &address("2:244/4"), false)?;
        let mut link = Link::new(address("2:244/7"));
        link.flavour = Flavour::Crash;
        ftn_links::put(tx, &link)?;
        ftn_links::subscribe(tx, "TEST", &link.address, true)?;
        Ok(())
    })
    .unwrap();
    site.run("out");
    assert!(site.at("spool").join("00f40007.clo").is_file());
    assert!(!site.at("spool").join("00f40004.flo").exists());
    assert!(db.read(ftn::pending_echoes).unwrap().is_empty());
}

fn areafix_request(site: &Site, name: &str, subject: &str, packet_password: &str, body: &str) {
    let mut packet = Packet::decode(&inbox_echo()).unwrap();
    packet.header.password = Password::new(packet_password.as_bytes()).unwrap();
    let msg = &mut packet.messages[0];
    msg.to = b"aReAmGr".to_vec();
    msg.from = b"Peer Sysop".to_vec();
    msg.subject = subject.as_bytes().to_vec();
    msg.text = body.as_bytes().to_vec();
    fs::write(site.at("inbound").join(name), packet.encode().unwrap()).unwrap();
}

fn grant_robot(site: &Site) {
    use imp_store::ftn_links::{self, Link};
    site.run("in");
    site.db()
        .write(|tx| {
            let links = ftn_links::list(tx)?;
            let mut link: Link = ftn_links::find(&links, &address("2:244/1"))?
                .unwrap()
                .clone();
            link.credentials.robot = Some("RobotOld".into());
            ftn_links::put(tx, &link)
        })
        .unwrap();
}

#[test]
fn areafix_commands_are_applied_and_a_redacted_report_is_routed_once() {
    let site = Site::new(
        &format!("{SQUISH}EchoArea TEST2 extra\nEchoArea SECRET restricted\n"),
        " AreaFix Enable On\n AreaFix Group SECRET STAFF\n AreaFix Kill-Requests Off\n \
         AreaFix Change-Passwords On\n AreaFix Help afhelp.txt\n",
    );
    fs::write(site.at("afhelp.txt"), "Local subscription help.").unwrap();
    grant_robot(&site);
    areafix_request(
        &site,
        "all.pkt",
        "RobotOld",
        "PeerKey",
        "-TEST\r%UNLINKED\r+SECRET\r+MISSING\r+TE?T*\r%QUERY\r-TEST?\rTEST2\r%LIST\r%HELP\r\
         %PWD RobotNew\r%PKTPWD Packet42\r",
    );
    assert!(!site.run("in").contains("RobotNew"));
    assert!(site.run("in").contains("replayed_packets: 1"));
    site.run("squash");
    let packet = Packet::decode(&fs::read(site.at("spool").join("00f40001.out")).unwrap()).unwrap();
    assert_eq!(packet.header.destination, address("2:244/1"));
    assert_eq!(packet.header.password.as_bytes(), b"Packet42");
    assert_eq!(packet.messages.len(), 1);
    let message = &packet.messages[0];
    assert_eq!(message.to, b"Peer Sysop");
    let body = String::from_utf8_lossy(&message.text);
    for text in [
        "TEST: unlinked.",
        "%UNLINKED\rTEST\rTEST2\r",
        "SECRET: access denied.",
        "Unknown echo area.",
        "TEST: linked.",
        "%QUERY\rTEST\rTEST2\r",
        "TEST2: unlinked.",
        "TEST2: linked.",
        "%LIST\rTEST\rTEST2\r",
        "Local subscription help.",
        "AreaFix password changed.",
        "Packet password changed.",
    ] {
        assert!(body.contains(text), "missing {text:?} in {body}");
    }
    for secret in ["RobotOld", "RobotNew", "Packet42"] {
        assert!(!body.contains(secret));
    }
    site.db()
        .read(|conn| {
            let net = messages::area_by_tag(conn, "NETMAIL")?.unwrap();
            let retained = messages::by_uid(conn, net.id, 2)?.unwrap().data;
            assert_eq!(retained.subject, "AreaFix request (redacted)");
            assert!(retained.body.is_empty() && retained.kludges.is_empty());
            assert!(retained.attributes.contains(Attributes::RECEIVED));
            Ok(())
        })
        .unwrap();
    areafix_request(&site, "old-packet.pkt", "RobotNew", "PeerKey", "-TEST\r");
    let rejected = site.cli("in");
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("packet password did not match"));
}

#[test]
fn areafix_rejects_bad_credentials_without_bouncing_spoofed_mail() {
    let site = Site::new(SQUISH, " AreaFix Enable On\n");
    grant_robot(&site);
    areafix_request(&site, "bad-secret.pkt", "Wrong", "PeerKey", "-TEST\r");
    areafix_request(
        &site,
        "spoof.pkt",
        "Wrong",
        "PeerKey",
        "\x01INTL 2:244/2 2:244/4\r-TEST\r",
    );
    areafix_request(
        &site,
        "policy.pkt",
        "RobotOld",
        "PeerKey",
        "%PWD Nope\r%PKTPWD Nope\r",
    );
    site.run("in");
    site.run("squash");
    let packet = Packet::decode(&fs::read(site.at("spool").join("00f40001.out")).unwrap()).unwrap();
    assert_eq!(packet.messages.len(), 2);
    assert_eq!(packet.header.password.as_bytes(), b"PeerKey");
    assert!(String::from_utf8_lossy(&packet.messages[0].text).contains("authentication failed"));
    assert!(
        String::from_utf8_lossy(&packet.messages[1].text).contains("password changes are disabled")
    );
    assert!(!site.at("spool").join("00f40004.out").exists());
    site.db()
        .read(|conn| {
            let net = messages::area_by_tag(conn, "NETMAIL")?.unwrap();
            assert!(messages::by_uid(conn, net.id, 3)?.is_none());
            assert!(imp_store::ftn_links::subscribed(
                conn,
                "TEST",
                &address("2:244/1")
            )?);
            Ok(())
        })
        .unwrap();
}

#[test]
fn cli_reports_partial_input_failures_and_completes_squash_and_link() {
    let site = Site::new(SQUISH, "");
    let inbox = site.at("inbound");
    fs::write(inbox.join("parent.pkt"), inbox_echo()).unwrap();
    fs::write(inbox.join("broken.pkt"), b"broken").unwrap();
    assert_eq!(site.cli("not-a-verb").status.code(), Some(2));
    let failed = site.cli("in");
    assert_eq!(failed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&failed.stderr).contains("broken.pkt"));
    assert!(inbox.join("parent.pkt").is_file() && inbox.join("broken.pkt").is_file());
    fs::remove_file(inbox.join("broken.pkt")).unwrap();
    assert!(site.run("in").contains("replayed_packets: 1"));
    let db = site.db();
    let area = db
        .write(|tx| {
            let area = messages::area_by_tag(tx, "discussion")?.unwrap().id;
            messages::append(
                tx,
                area,
                &MessageData {
                    subject: "Reply".into(),
                    kludges: vec!["REPLY: 2:244/1   0000ABCD".into()],
                    ..MessageData::default()
                },
            )?;
            messages::append(
                tx,
                area,
                &MessageData {
                    kludges: vec!["MSGID: SELF".into(), "REPLY: SELF".into()],
                    ..MessageData::default()
                },
            )?;
            let net = messages::ensure_area(tx, "NETMAIL")?;
            let msg = messages::append(
                tx,
                net,
                &MessageData {
                    orig: Some(address("2:244/2")),
                    dest: Some(address("2:244/3")),
                    from_name: "Sysop".into(),
                    to_name: "Friend".into(),
                    body: "A private note".into(),
                    ..MessageData::default()
                },
            )?;
            ftn::queue_local_export(tx, msg.id, "NETMAIL", ExportKind::Netmail)?;
            Ok(area)
        })
        .unwrap();
    site.run("link");
    site.run("link");
    db.read(|conn| {
        assert_eq!(messages::by_uid(conn, area, 1)?.unwrap().data.replies, [2]);
        assert_eq!(
            messages::by_uid(conn, area, 2)?.unwrap().data.reply_to_uid,
            Some(1)
        );
        assert_eq!(
            messages::by_uid(conn, area, 3)?.unwrap().data.reply_to_uid,
            None
        );
        Ok(())
    })
    .unwrap();
    site.run("squash");
    assert!(site.at("spool").join("00f40003.out").is_file());
    assert!(!site.at("spool").join("00f40004.flo").exists());
    site.run("out");
    assert!(site.at("spool").join("00f40004.flo").is_file());
}

#[tokio::test]
async fn daemon_event_invokes_the_actual_tosser_and_scanner() {
    let name = format!("imp-tools{}", std::env::consts::EXE_SUFFIX);
    let site = Site::new(
        SQUISH,
        &format!(
            " Event Action 20 inbound shared maxtoss in {name}\n\
         Event Action 30 outbound shared maxtoss out {name}\n",
        ),
    );
    fs::copy(CLI, site.at(&name)).unwrap();
    fs::write(
        site.at("events00.bbs"),
        "Event All 00:00 24:00 exit=20\nEvent All 00:00 24:00 exit=30\n",
    )
    .unwrap();
    fs::write(site.at("inbound").join("scheduled.pkt"), inbox_echo()).unwrap();
    let daemon = impd::Daemon::start(&site.at("max.ctl")).await.unwrap();
    let forwarded = site.at("spool").join("00f40004.flo");
    let completed = tokio::time::timeout(Duration::from_secs(15), async {
        while !forwarded.is_file()
            || !daemon
                .database()
                .read(ftn::pending_echoes)
                .unwrap()
                .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    daemon
        .shutdown("test complete", Duration::from_secs(2))
        .await;
    completed.unwrap();
    site.db()
        .read(|conn| {
            let area = messages::area_by_tag(conn, "discussion")?.unwrap();
            let message = messages::by_uid(conn, area.id, 1)?.unwrap();
            assert_eq!(message.data.body, "ACCEPTED\r");
            Ok(())
        })
        .unwrap();
}

fn post_exchange(site: &Site, orig: &str, dest: &str, subject: &str, reply: Option<u32>) {
    site.db()
        .write(|tx| {
            let echo = messages::ensure_area(tx, "discussion")?;
            let net = messages::ensure_area(tx, "NETMAIL")?;
            let mut data = MessageData {
                from_name: "Sysop".into(),
                to_name: "All".into(),
                subject: subject.into(),
                orig: Some(address(orig)),
                body: format!("{subject} with caf\u{e9}.\r"),
                reply_to_uid: reply,
                ..MessageData::default()
            };
            let msg = messages::append(tx, echo, &data)?;
            ftn::queue_local_export(tx, msg.id, "TEST", ExportKind::Echo)?;
            data.dest = Some(address(dest));
            data.to_name = "Other sysop".into();
            data.body = format!("Private: {subject}.\r");
            data.attributes = Attributes::PRIVATE;
            data.reply_to_uid = None;
            let msg = messages::append(tx, net, &data)?;
            ftn::queue_local_export(tx, msg.id, "NETMAIL", ExportKind::Netmail)
        })
        .unwrap();
}

fn deliver_spool(source: &Site, receiver: &Site, hop: &str, flavour: Flavour) {
    let paths = SysPath::new(source.0.path()).unwrap();
    let dest = Destination::new(&paths, "spool", 2, &address(hop)).unwrap();
    let busy = dest.lock().unwrap();
    let flow = dest.flow(Flavour::Normal).unwrap();
    let entries = bso::parse_flow(&fs::read_to_string(&flow).unwrap()).unwrap();
    assert_eq!(entries.len(), 1, "one echo and no bounce");
    for entry in entries {
        assert_eq!(entry.after_send, AfterSend::Delete);
        let archive = paths.resolve_existing(&entry.path).unwrap();
        let inbound = receiver.at("inbound").join(archive.file_name().unwrap());
        fs::copy(&archive, inbound).unwrap();
        fs::remove_file(archive).unwrap();
    }
    let queue = dest.packet(flavour).unwrap();
    let pkt = Packet::decode(&fs::read(&queue).unwrap()).unwrap();
    assert_eq!(pkt.header.destination, address(hop));
    assert_eq!(pkt.messages.len(), 1);
    fs::copy(&queue, receiver.at("inbound").join("direct.pkt")).unwrap();
    fs::remove_file(queue).unwrap();
    fs::remove_file(flow).unwrap();
    busy.release().unwrap();
}

fn exchanged_mail(site: &Site, uid: u32, orig: &str, dest: &str, subject: &str) -> MessageData {
    site.db()
        .read(|conn| {
            let area = messages::area_by_tag(conn, "NETMAIL")?.unwrap();
            let message = messages::by_uid(conn, area.id, uid)?.unwrap();
            assert_eq!(message.data.orig, Some(address(orig)));
            assert_eq!(message.data.dest, Some(address(dest)));
            assert_eq!(message.data.body, format!("Private: {subject}.\r"));
            assert_eq!(message.data.attributes, Attributes::PRIVATE);
            assert_eq!(
                ftn::netmail_delivery(conn, message.id)?,
                Some(NetmailDelivery::Local)
            );
            let area = messages::area_by_tag(conn, "discussion")?.unwrap();
            let echo = messages::by_uid(conn, area.id, uid)?.unwrap().data;
            assert_eq!(echo.subject, subject);
            assert!(
                echo.body
                    .starts_with(&format!("{subject} with caf\u{e9}.\r"))
            );
            assert_eq!(echo.seen_by, ["244/1 244/2"]);
            Ok(echo)
        })
        .unwrap()
}

#[test]
fn two_sites_exchange_echomail_replies_and_netmail_through_bso() {
    let first = Site::new(
        "Address 2:244/1\nNetFile inbound\nOutbound spool\nSecure\n\
                 Password 2:244/2 Shared\nEchoArea TEST echo 2:244/2\nNetArea NETMAIL netmail\n\
                 Route Hold NoArc 2:244/2 2:244/9.3\n",
        "",
    );
    let second = Site::new(
        "Address 2:244/2 2:244/9.3\nNetFile inbound\nOutbound spool\nSecure\n\
                 Password 2:244/1 Shared\nEchoArea TEST echo 2:244/1\nNetArea NETMAIL netmail\n\
                 Send Direct NoArc 2:244/1\n",
        "",
    );
    post_exchange(&first, "2:244/1", "2:244/9.3", "First post", None);
    first.run("out");
    deliver_spool(&first, &second, "2:244/2", Flavour::Hold);
    assert!(second.run("in").contains("accepted: 2"));
    let sent = exchanged_mail(&second, 1, "2:244/1", "2:244/9.3", "First post");
    assert_eq!(sent.path, ["244/1"]);
    assert!(sent.kludges[0].starts_with("MSGID: 2:244/1 "));

    post_exchange(&second, "2:244/2", "2:244/1", "Second replies", Some(1));
    second.run("out");
    deliver_spool(&second, &first, "2:244/1", Flavour::Direct);
    assert!(first.run("in").contains("accepted: 2"));
    first.run("link");
    let reply = exchanged_mail(&first, 2, "2:244/2", "2:244/1", "Second replies");
    assert_eq!(reply.path, ["244/2"]);
    assert_eq!(reply.reply_to_uid, Some(1));
    assert!(
        reply
            .kludges
            .contains(&sent.kludges[0].replace("MSGID:", "REPLY:"))
    );

    assert!(first.run("in").contains("replayed_packets: 2"));
    assert!(first.run("out").contains("deliveries=0"));
    assert!(!first.at("spool").join("00f40002.flo").exists());
    assert!(!first.at("spool").join("00f40002.hut").exists());
    assert_eq!(
        first.db().read(ftn::pending_netmail).unwrap(),
        Vec::<i64>::new()
    );
}

#[test]
fn areafix_forwards_an_unknown_echo_then_creates_and_relays_it() {
    use imp_store::{ftn_echoes, ftn_links};

    let hub = Site::new(
        &format!("{SQUISH}Password 2:244/9 Shared\n"),
        " AreaFix Enable On\n AreaFix Auto-Create On\n AreaFix Include areas-auto.ctl\n \
         AreaFix Uplink 2:244/9 offered.txt\n",
    );
    let uplink = Site::new(
        "Address 2:244/9\nNetFile inbound\nOutbound spool\nSecure\n\
         Password 2:244/2 Shared\nEchoArea NEW.TEST newecho\nNetArea NETMAIL netmail\n",
        " AreaFix Enable On\n",
    );
    fs::write(
        hub.at("offered.txt"),
        "new.test Available from the uplink\r\n",
    )
    .unwrap();
    grant_robot(&hub);
    uplink.run("in");
    for (site, address, auto_create) in [
        (&hub, address("2:244/9"), true),
        (&uplink, address("2:244/2"), false),
    ] {
        site.db()
            .write(|tx| {
                let links = ftn_links::list(tx)?;
                let mut link = ftn_links::find(&links, &address)?.unwrap().clone();
                link.credentials.robot = Some("UpRobot".into());
                link.auto_create = auto_create;
                ftn_links::put(tx, &link)
            })
            .unwrap();
    }

    areafix_request(
        &hub,
        "start.pkt",
        "RobotOld",
        "PeerKey",
        "+NEW.TEST\r+NOT.OFFERED\r",
    );
    areafix_request(&hub, "retry.pkt", "RobotOld", "PeerKey", "+new.test\r");
    let mut untrusted = Packet::decode(&inbox_echo()).unwrap();
    untrusted.messages[0].text = b"AREA:NEW.TEST\rUnapproved injection\r".to_vec();
    fs::write(
        hub.at("inbound").join("untrusted.pkt"),
        untrusted.encode().unwrap(),
    )
    .unwrap();
    let tossed = hub.run("in");
    assert!(tossed.contains("bad: 1"));
    hub.db()
        .read(|conn| {
            assert!(ftn_echoes::list(conn, None)?.is_empty());
            assert_eq!(
                ftn_echoes::requested_from(conn, "NEW.TEST")?,
                Some(address("2:244/9"))
            );
            assert_eq!(ftn_echoes::requested_from(conn, "NOT.OFFERED")?, None);
            Ok(())
        })
        .unwrap();
    hub.run("squash");
    let queue = hub.at("spool").join("00f40009.out");
    let request = Packet::decode(&fs::read(&queue).unwrap()).unwrap();
    assert_eq!(request.messages.len(), 1);
    assert_eq!(request.messages[0].subject, b"UpRobot");
    assert!(String::from_utf8_lossy(&request.messages[0].text).contains("+NEW.TEST\r"));
    fs::copy(&queue, uplink.at("inbound").join("forwarded.pkt")).unwrap();
    fs::remove_file(queue).unwrap();
    uplink.run("in");
    uplink
        .db()
        .write(|tx| {
            assert!(ftn_links::subscribed(tx, "NEW.TEST", &address("2:244/2"))?);
            let area = messages::ensure_area(tx, "NEW.TEST")?;
            let msg = messages::append(
                tx,
                area,
                &MessageData {
                    from_name: "Uplink Sysop".into(),
                    to_name: "All".into(),
                    subject: "First auto-created echo".into(),
                    body: "Welcome aboard.\r".into(),
                    orig: Some(address("2:244/9")),
                    ..MessageData::default()
                },
            )?;
            ftn::queue_local_export(tx, msg.id, "NEW.TEST", ExportKind::Echo)
        })
        .unwrap();
    uplink.run("out");
    deliver_spool(&uplink, &hub, "2:244/2", Flavour::Normal);
    hub.run("in");
    verify_created_echo(&hub);
}

fn verify_created_echo(hub: &Site) {
    use imp_config::{AreaDefinitions, AreaEntry, MessageStyleFlag, SystemConfig};
    use imp_store::{ftn_echoes, ftn_links};

    let name = hub
        .db()
        .read(|conn| {
            let echoes = ftn_echoes::list(conn, Some("NEW.TEST"))?;
            assert_eq!(echoes.len(), 1);
            let echo = &echoes[0];
            let area = messages::area_by_tag(conn, &echo.area)?.unwrap();
            let msg = messages::by_uid(conn, area.id, 1)?.unwrap();
            assert!(msg.data.body.starts_with("Welcome aboard.\r"));
            assert!(ftn_links::subscribed(
                conn,
                "NEW.TEST",
                &address("2:244/1")
            )?);
            assert!(ftn_links::subscribed(
                conn,
                "NEW.TEST",
                &address("2:244/9")
            )?);
            assert!(ftn_echoes::requested_from(conn, "NEW.TEST")?.is_none());
            Ok(echo.area.clone())
        })
        .unwrap();
    hub.run("out");
    assert!(hub.at("spool").join("00f40001.flo").is_file());
    assert!(!hub.at("spool").join("00f40009.flo").exists());
    assert!(!hub.at("spool").join("00f40009.out").exists());
    let include = hub.at("areas-auto.ctl");
    let expected = fs::read(&include).unwrap();
    fs::remove_file(&include).unwrap();
    hub.run("in");
    assert_eq!(fs::read(&include).unwrap(), expected);
    let (control, _) = SystemConfig::load(&include).unwrap();
    let definitions = AreaDefinitions::parse(&control).unwrap();
    assert!(
        matches!(definitions.message.as_slice(), [AreaEntry::Area(area)]
        if area.name == name && area.tag.as_deref() == Some("NEW.TEST")
            && area.style.flags.contains(&MessageStyleFlag::EchoMail))
    );
    assert_eq!(definitions.diagnostics, []);
}

#[test]
fn areafix_does_not_replace_an_operator_owned_include() {
    let site = Site::new(
        SQUISH,
        " AreaFix Enable On\n AreaFix Auto-Create On\n AreaFix Include custom.ctl\n",
    );
    let path = site.at("custom.ctl");
    fs::write(&path, "; existing user include\n").unwrap();
    let result = site.cli("in");
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("refusing to overwrite an unmanaged AreaFix include")
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "; existing user include\n"
    );
}
