//! Route selection and netmail BSO publication.
#![allow(clippy::unwrap_used)]

use std::{fs, path::Path};

use imp_config::{ArchiverDefinitions, squish::SquishConfig};
use imp_core::ftn_address::{FtnAddress, FtnFlavour};
use imp_ftn::{
    bso::{self, Destination},
    packet::{Header, Kind, Message, NetNode, Packet, Password},
    route,
    scan::{Error, Scanner},
    toss::Tosser,
};
use imp_paths::SysPath;
use imp_store::{
    Database,
    ftn::{self, ExportKind, NetmailDelivery},
    messages::{self, Attributes, MessageData},
};

fn address(raw: &str) -> FtnAddress {
    FtnAddress::parse(raw).unwrap()
}

#[test]
fn selects_direct_hub_host_and_gate_with_exclusions_and_flavours() {
    use FtnFlavour::{Crash, Direct, Hold, Normal};
    let config = SquishConfig::parse(
        Path::new("squish.cfg"),
        b"Address 2:244/2\n\
          Send Direct 2:244/3\n\
          Route Hold NoArc 2:244/8 2:244/All Except 2:244/9\n\
          HostRoute Crash 2:244/8 2:555/All\n\
          GateRoute Crash 2:244/19 3:All/All\n\
          ZoneGate 2:244/20 4:All/All\n",
    )
    .unwrap();
    for (recipient, attributes, hop, flavour, no_arc) in [
        ("2:244/3", Attributes::NONE, "2:244/3", Direct, false),
        ("2:244/7.1", Attributes::NONE, "2:244/8", Hold, true),
        ("2:244/9", Attributes::NONE, "2:244/9", Normal, false),
        ("2:555/4.2", Attributes::NONE, "2:555/0", Crash, false),
        ("3:555/9", Attributes::NONE, "2:244/19", Crash, false),
        ("3:555/9", Attributes::HOLD, "3:555/9", Hold, false),
        ("4:555/9", Attributes::CRASH, "2:244/20", Crash, false),
    ] {
        assert_eq!(
            route::resolve(&config.routes, &address(recipient), attributes),
            route::Delivery {
                hop: address(hop),
                flavour,
                no_arc
            },
            "{recipient}"
        );
    }
}

fn toss_transit(db: &Database, config: &SquishConfig) -> i64 {
    let bytes = Packet {
        header: Header {
            kind: Kind::Type2Plus,
            origin: address("2:244/1"),
            destination: address("2:244/2"),
            password: Password::default(),
            timestamp: Some([2026, 0, 3, 10, 0, 0]),
            product: 0,
            revision: [0; 2],
        },
        messages: vec![Message {
            origin: NetNode { net: 244, node: 1 },
            destination: NetNode { net: 555, node: 9 },
            attributes: u16::try_from(Attributes::CRASH.bits()).unwrap(),
            cost: 0,
            date: *b"02 Jan 26  03:04:05",
            to: b"Remote sysop".to_vec(),
            from: b"Upstream writer".to_vec(),
            subject: b"Transit".to_vec(),
            text: b"\x01INTL 4:555/9@other 2:244/1\r\x01TOPT 7\rHello\r".to_vec(),
        }],
    }
    .encode()
    .unwrap();
    assert_eq!(
        Tosser::new(db, config)
            .toss_packet(&bytes)
            .unwrap()
            .transit_netmail,
        1
    );
    db.read(ftn::pending_netmail).unwrap()[0]
}

fn queue_local(db: &Database) {
    db.write(|tx| {
        let area = messages::ensure_area(tx, "NETMAIL")?;
        for node in [6, 7] {
            let local = messages::append(
                tx,
                area,
                &MessageData {
                    orig: Some(address("2:244/2")),
                    dest: Some(address(&format!("2:244/{node}"))),
                    from_name: "Local writer".into(),
                    to_name: "Remote reader".into(),
                    subject: format!("Local to {node}"),
                    body: "Hello from here.".into(),
                    ..MessageData::default()
                },
            )?;
            ftn::queue_local_export(tx, local.id, "NETMAIL", ExportKind::Netmail)?;
        }
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn routes_local_and_transit_netmail_through_spool_and_retries_damaged_queue() {
    let temp = tempfile::tempdir().unwrap();
    let paths = SysPath::new(temp.path()).unwrap();
    let db = Database::open(temp.path().join("site.db")).unwrap();
    let config = SquishConfig::parse(
        Path::new("squish.cfg"),
        b"Address 2:244/2\nOutbound spool\nNetArea NETMAIL netmail\n\
          Route Hold NoArc 2:244/8 2:244/All\nZoneGate 2:244/20 4:All/All\n\
          Password 2:244/8 ToHub\nPassword 2:244/20 ToGate\n",
    )
    .unwrap();
    let inbound = toss_transit(&db, &config);
    queue_local(&db);
    let hub = Destination::new(&paths, "spool", 2, &address("2:244/8")).unwrap();
    hub.lock().unwrap().release().unwrap();
    let hold = hub.packet(FtnFlavour::Hold).unwrap();
    fs::write(&hold, b"damaged").unwrap();

    let archivers = ArchiverDefinitions::default();
    let scanner = Scanner::new(&db, &config, &paths, &archivers);
    let report = scanner.route_netmail().await.unwrap();
    assert_eq!((report.completed, report.failures.len()), (1, 2));
    assert!(
        report
            .failures
            .iter()
            .all(|failure| matches!(failure.error, Error::Bso(bso::Error::Packet { .. })))
    );
    assert_eq!(fs::read(&hold).unwrap(), b"damaged");
    assert_eq!(db.read(ftn::local_exports).unwrap().len(), 2);
    assert_eq!(db.read(ftn::pending_netmail).unwrap(), Vec::<i64>::new());
    assert_eq!(
        db.read(|conn| ftn::netmail_delivery(conn, inbound))
            .unwrap(),
        Some(NetmailDelivery::Transit)
    );
    let gate = Destination::new(&paths, "spool", 2, &address("2:244/20")).unwrap();
    let crash =
        Packet::decode(&fs::read(gate.packet(FtnFlavour::Crash).unwrap()).unwrap()).unwrap();
    assert_eq!(crash.header.destination, address("2:244/20"));
    assert_eq!(crash.header.password.as_bytes(), b"ToGate");
    let packed = &crash.messages[0];
    assert_eq!(packed.destination, NetNode { net: 555, node: 9 });
    assert!(
        String::from_utf8_lossy(&packed.text)
            .contains("\x01INTL 4:555/9@other 2:244/1\r\x01TOPT 7\r")
    );

    fs::remove_file(&hold).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER pause_export BEFORE UPDATE OF exported ON ftn_local_exports
            BEGIN SELECT RAISE(ABORT, 'after publishing packet'); END",
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(scanner.route_netmail().await.unwrap().failures.len(), 2);
    let bytes = fs::read(&hold).unwrap();
    db.write(|tx| {
        tx.execute_batch("DROP TRIGGER pause_export")?;
        Ok(())
    })
    .unwrap();
    let retried = scanner.route_netmail().await.unwrap();
    assert_eq!((retried.completed, retried.failures.len()), (2, 0));
    assert_eq!(fs::read(hold).unwrap(), bytes);
    let queued = Packet::decode(&bytes).unwrap();
    assert_eq!(queued.header.destination, address("2:244/8"));
    assert_eq!(queued.header.password.as_bytes(), b"ToHub");
    assert_eq!(
        queued
            .messages
            .iter()
            .map(|message| message.destination.node)
            .collect::<Vec<_>>(),
        [6, 7]
    );
    assert_eq!(scanner.route_netmail().await.unwrap().deliveries, 0);
}
