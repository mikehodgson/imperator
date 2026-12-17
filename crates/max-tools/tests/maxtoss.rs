//! Real CLI, shared database, and scheduled mail jobs.
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::Duration,
};

use max_core::ftn_address::FtnAddress;
use max_ftn::packet::{Header, Kind, Message, NetNode, Packet, Password};
use max_store::{
    Database,
    ftn::{self, ExportKind},
    messages::{self, MessageData},
};

const CLI: &str = env!("CARGO_BIN_EXE_max-tools");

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
    let name = format!("max-tools{}", std::env::consts::EXE_SUFFIX);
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
    let daemon = maxd::Daemon::start(&site.at("max.ctl")).await.unwrap();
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
