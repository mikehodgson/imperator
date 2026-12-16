//! Inbox and transaction integration tests.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::Path;

use max_config::{ArchiverDefinitions, squish::SquishConfig};
use max_core::ftn_address::FtnAddress;
use max_ftn::bundle::{self, Member};
use max_ftn::packet::{Header, Kind, Message, NetNode, Packet, Password};
use max_ftn::toss::{Counts, Error, Tosser};
use max_paths::SysPath;
use max_store::Database;
use max_store::ftn::{self, NetmailDelivery};
use max_store::messages::{self, Attributes};

fn config() -> SquishConfig {
    let mut config = SquishConfig::parse(
        Path::new("squish.cfg"),
        b"Address 2:244/2\nNetFile inbound\nSecure\nPassword 2:244/1 LinkKey\nEchoArea TEST echo 2:244/1\nBadArea BROKEN bad\nDupeArea COPIES dupes\n",
    ).unwrap();
    config.areas[0].message_area = Some("bbs.discussion".into());
    config
}

fn message(tag: &str, subject: &str, id: &str) -> Message {
    Message {
        origin: NetNode { net: 453, node: 5 },
        destination: NetNode { net: 244, node: 2 },
        attributes: 0,
        cost: 0,
        date: *b"02 Jan 26  03:04:05",
        to: b"All".to_vec(),
        from: b"An upstream writer".to_vec(),
        subject: subject.as_bytes().to_vec(),
        text: format!("AREA:{tag}\r\x01MSGID: 2:453/5 {id}\r\x01CHRS: UTF-8 4\rFirst\r\ncaf\u{e9}\rSEEN-BY: 244/1 2\r\x01PATH: 453/5 244/1\r").into_bytes(),
    }
}

fn packet(password: &[u8], messages: Vec<Message>) -> Vec<u8> {
    Packet {
        header: Header {
            kind: Kind::Type2Plus,
            origin: FtnAddress::parse("2:244/1").unwrap(),
            destination: FtnAddress::parse("2:244/2").unwrap(),
            password: Password::new(password).unwrap(),
            timestamp: Some([2026, 0, 3, 10, 0, 0]),
            product: 0,
            revision: [0; 2],
        },
        messages,
    }
    .encode()
    .unwrap()
}

#[tokio::test]
async fn tosses_packets_and_zip_and_reports_duplicate_bad_and_rejected_mail() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let inbound = root.join("inbound");
    fs::create_dir(&inbound).unwrap();
    let paths = SysPath::new(root).unwrap();
    let db = Database::open(root.join("test.db")).unwrap();
    let config = config();
    let tosser = Tosser::new(&db, &config);
    fs::write(
        inbound.join("01.pkt"),
        packet(b"linkkey", vec![message("test", "Original", "00001")]),
    )
    .unwrap();
    let zip = bundle::pack(
        &[
            Member {
                name: "valid.pkt".into(),
                bytes: packet(
                    b"linkkey",
                    vec![
                        message("test", "Different header", "00001"),
                        message("test", "Re: ORIGINAL", "00002"),
                        message("unknown", "unknown area", "00003"),
                        message("test", "Second", "00004"),
                    ],
                ),
            },
            Member {
                name: "broken.pkt".into(),
                bytes: b"Not a packet".to_vec(),
            },
        ],
        None,
        &paths,
    )
    .await
    .unwrap();
    fs::write(inbound.join("02.MO0"), zip).unwrap();
    fs::write(
        inbound.join("03.pkt"),
        packet(b"badpass", vec![message("test", "Rejected", "00005")]),
    )
    .unwrap();
    let report = tosser
        .toss_inbound(&paths, &ArchiverDefinitions::default())
        .await;
    assert_eq!(
        report.counts,
        Counts {
            accepted: 2,
            duplicates: 2,
            bad: 1,
            ..Counts::default()
        }
    );
    assert_eq!(report.failures.len(), 2);
    assert_eq!(report.failures[0].member.as_deref(), Some("broken.pkt"));
    assert!(matches!(report.failures[1].error, Error::Password(_)));
    assert_eq!(fs::read_dir(&inbound).unwrap().count(), 3);

    db.read(|conn| {
        let area = messages::area_by_tag(conn, "bbs.discussion")?.unwrap();
        let data = messages::by_uid(conn, area.id, 1)?.unwrap().data;
        assert_eq!(data.body, "First\rcaf\u{e9}\r");
        assert_eq!(data.orig.unwrap().display_v3(), "2:453/5");
        assert_eq!(data.seen_by, ["244/1 2"]);
        assert_eq!(data.path, ["453/5 244/1"]);
        assert_eq!(data.kludges[0], "MSGID: 2:453/5 00001");
        assert_eq!(messages::area_by_tag(conn, "COPIES")?.unwrap().next_uid, 3);
        assert_eq!(messages::area_by_tag(conn, "BROKEN")?.unwrap().next_uid, 2);
        Ok(())
    })
    .unwrap();
}

#[test]
fn rolls_back_failed_packet_and_replays_committed_packet_only_once() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let config = config();
    let bytes = packet(
        b"linkkey",
        vec![
            message("test", "First", "00001"),
            message("test", "Second", "00002"),
        ],
    );

    let db = Database::open(&path).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER interrupt_toss BEFORE INSERT ON messages
             WHEN NEW.subject = 'Second' BEGIN SELECT RAISE(ABORT, 'simulated interruption'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        Tosser::new(&db, &config).toss_packet(&bytes),
        Err(Error::Store(_))
    ));
    assert!(
        db.read(|conn| messages::area_by_tag(conn, "bbs.discussion"))
            .unwrap()
            .is_none()
    );
    db.write(|tx| {
        tx.execute_batch("DROP TRIGGER interrupt_toss")?;
        Ok(())
    })
    .unwrap();
    drop(db);

    let db = Database::open(&path).unwrap();
    assert_eq!(
        Tosser::new(&db, &config)
            .toss_packet(&bytes)
            .unwrap()
            .accepted,
        2
    );
    drop(db);
    let db = Database::open(path).unwrap();
    assert_eq!(
        Tosser::new(&db, &config).toss_packet(&bytes).unwrap(),
        Counts {
            replayed_packets: 1,
            ..Counts::default()
        }
    );
    assert_eq!(
        db.read(|conn| messages::area_by_tag(conn, "bbs.discussion"))
            .unwrap()
            .unwrap()
            .next_uid,
        3
    );
}

#[test]
fn delivers_to_local_akas_and_durably_queues_transit_using_message_addresses() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let config = SquishConfig::parse(
                Path::new("squish.cfg"),
                b"Address 2:244/2 3:500/12.3@fidonet\nPassword 2:244/1 LinkKey\nNetArea MATRIX net\nNetArea ZONE4 net4 -p4:200/1\n",
            ).unwrap();
    let make_netmail = |subject, text: &str| Message {
        text: text.as_bytes().to_vec(),
        // A sender cannot make incoming mail look like a local post.
        attributes: u16::try_from(Attributes::LOCAL.bits()).unwrap(),
        ..message("unused", subject, "unused")
    };
    let bytes = packet(
        b"linkkey",
        vec![
            make_netmail(
                "secondary AKA",
                "\x01TOPT 3\r\x01INTL 3:500/12@fidonet 4:200/9\r\x01FMPT 7\rHello\r",
            ),
            make_netmail(
                "transit",
                "\x01INTL 3:500/12@fidonet 4:200/9\r\x01TOPT: 4\rForward\r",
            ),
            make_netmail("local 2D", "No addressing kludges\r"),
            make_netmail("invalid", "\x01INTL\rBroken address\r"),
            make_netmail("incomplete", "\x01INTL 3:500/ 4:200/9\rMissing node\r"),
        ],
    );

    let db = Database::open(&path).unwrap();
    let counts = Tosser::new(&db, &config).toss_packet(&bytes).unwrap();
    assert_eq!(
        counts,
        Counts {
            accepted: 3,
            local_netmail: 2,
            transit_netmail: 1,
            bad: 2,
            ..Counts::default()
        }
    );
    drop(db);

    let db = Database::open(path).unwrap();
    assert_eq!(
        Tosser::new(&db, &config)
            .toss_packet(&bytes)
            .unwrap()
            .replayed_packets,
        1
    );
    db.read(|conn| {
        let zone4 = messages::area_by_tag(conn, "ZONE4")?.unwrap();
        let local = messages::by_uid(conn, zone4.id, 1)?.unwrap();
        let transit = messages::by_uid(conn, zone4.id, 2)?.unwrap();
        assert_eq!(
            local.data.dest,
            Some(FtnAddress::parse("3:500/12.3@fidonet").unwrap())
        );
        assert_eq!(
            local.data.orig,
            Some(FtnAddress::parse("4:200/9.7").unwrap())
        );
        assert!(
            !local
                .data
                .attributes
                .intersects(Attributes::LOCAL | Attributes::IN_TRANSIT)
        );
        assert_eq!(transit.data.dest.unwrap().point, 4);
        assert!(transit.data.attributes.contains(Attributes::IN_TRANSIT));
        assert_eq!(
            ftn::netmail_delivery(conn, local.id)?,
            Some(NetmailDelivery::Local)
        );
        assert_eq!(ftn::pending_netmail(conn)?, [transit.id]);
        let default = messages::area_by_tag(conn, "MATRIX")?.unwrap();
        let plain = messages::by_uid(conn, default.id, 1)?.unwrap();
        assert_eq!(
            ftn::netmail_delivery(conn, plain.id)?,
            Some(NetmailDelivery::Local)
        );
        assert_eq!(
            messages::area_by_tag(conn, "BAD_MSGS")?.unwrap().next_uid,
            3
        );
        Ok(())
    })
    .unwrap();
}
