//! Outbound echomail and retry integration.
#![allow(clippy::unwrap_used)]

use std::{fs, path::Path};

use max_config::{ArchiverDefinitions, squish::SquishConfig};
use max_core::ftn_address::FtnAddress;
use max_ftn::{
    bso::{self, AfterSend, Destination, Flavour},
    bundle,
    packet::{self, Packet},
    scan::Scanner,
    toss::Tosser,
};
use max_paths::SysPath;
use max_store::{
    Database,
    ftn::{self, ExportKind},
    messages::{self, MessageData},
};

fn address(text: &str) -> FtnAddress {
    FtnAddress::parse(text).unwrap()
}

async fn deliveries(paths: &SysPath, archivers: &ArchiverDefinitions, node: u16) -> Vec<Packet> {
    let dest = Destination::new(paths, "spool", 2, &address(&format!("2:244/{node}"))).unwrap();
    let flow = fs::read_to_string(dest.flow(Flavour::Normal).unwrap()).unwrap();
    let mut result = Vec::new();
    for entry in bso::parse_flow(&flow).unwrap() {
        assert_eq!(entry.after_send, AfterSend::Delete);
        assert!(Path::new(&entry.path).is_absolute());
        let bundle_path = paths.resolve_existing(&entry.path).unwrap();
        assert!(bundle::is_bundle_name(
            bundle_path.file_name().unwrap().to_str().unwrap()
        ));
        for member in bundle::unpack(&fs::read(bundle_path).unwrap(), archivers, paths)
            .await
            .unwrap()
        {
            result.push(Packet::decode(&member.bytes).unwrap());
        }
    }
    result
}

fn seed_echoes(db: &Database, config: &SquishConfig) {
    let incoming = Packet {
        header: packet::Header {
            kind: packet::Kind::Type2Plus,
            origin: address("2:244/1"),
            destination: address("2:244/2"),
            password: packet::Password::new(b"One").unwrap(),
            timestamp: Some([2026, 0, 3, 10, 0, 0]),
            product: 0,
            revision: [0; 2],
        },
        messages: vec![packet::Message {
            origin: packet::NetNode { net: 453, node: 5 },
            destination: packet::NetNode { net: 244, node: 2 },
            attributes: 0,
            cost: 0,
            date: *b"02 Jan 26  03:04:05",
            to: b"All".to_vec(),
            from: b"Writer".to_vec(),
            subject: b"Forwarded".to_vec(),
            text: b"AREA:TEST\r\x01MSGID: 2:453/5 0000abcd\rUpstream\r--- Other BBS\r * Origin: Upstream (2:453/5)\rSEEN-BY: 244/1 3\r\x01PATH: 453/5 244/1\r".to_vec(),
        }],
    };
    let counts = Tosser::new(db, config)
        .toss_packet(&incoming.encode().unwrap())
        .unwrap();
    assert_eq!(counts.accepted, 1);
    db.write(|tx| {
        let area = messages::ensure_area(tx, "TEST")?;
        let local = messages::append(
            tx,
            area,
            &MessageData {
                from_name: "Local writer".into(),
                to_name: "All".into(),
                subject: "Local reply".into(),
                body: "A new reply \u{2603}".into(),
                reply_to_uid: Some(1),
                ..MessageData::default()
            },
        )?;
        ftn::queue_local_export(tx, local.id, "TEST", ExportKind::Echo)
    })
    .unwrap();
}

#[tokio::test]
async fn exports_local_posts_and_forwards_only_to_unseen_links_after_retry() {
    let temp = tempfile::tempdir().unwrap();
    let paths = SysPath::new(temp.path()).unwrap();
    let db = Database::open(temp.path().join("site.db")).unwrap();
    let config = SquishConfig::parse(
        Path::new("squish.cfg"),
        b"Address 2:244/2\nOutbound spool\nOrigin Test board\nSecure\n\
          EchoArea TEST echo 2:244/1 2:244/3 2:244/4\n\
          Password 2:244/1 One\nPassword 2:244/4 Four\n",
    )
    .unwrap();
    seed_echoes(&db, &config);
    let archivers = ArchiverDefinitions::default();
    let scanner = Scanner::new(&db, &config, &paths, &archivers);
    let destination = Destination::new(&paths, "spool", 2, &address("2:244/4")).unwrap();
    let busy = destination.lock().unwrap();
    let first = scanner.scan_echoes().await.unwrap();
    assert_eq!(
        (first.deliveries, first.completed, first.failures.len()),
        (2, 0, 2)
    );
    assert!(
        first
            .failures
            .iter()
            .all(|failure| failure.link == Some(address("2:244/4")))
    );
    assert_eq!(db.read(ftn::pending_echoes).unwrap().len(), 2);
    busy.release().unwrap();

    let retried = scanner.scan_echoes().await.unwrap();
    assert_eq!((retried.deliveries, retried.completed), (2, 2));
    assert!(retried.failures.is_empty());
    assert!(db.read(ftn::pending_echoes).unwrap().is_empty());
    assert_eq!(db.read(ftn::local_exports).unwrap(), []);
    assert_eq!(db.write(ftn::unlogged_tags).unwrap(), ["TEST"]);
    assert_eq!(scanner.scan_echoes().await.unwrap().deliveries, 0);

    for node in [1, 3] {
        let packets = deliveries(&paths, &archivers, node).await;
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].messages[0].subject, b"Local reply");
    }
    let packets = deliveries(&paths, &archivers, 4).await;
    assert_eq!(packets.len(), 2);
    assert!(
        packets
            .iter()
            .all(|pkt| pkt.header.origin == address("2:244/2")
                && pkt.header.destination == address("2:244/4")
                && pkt.header.password.as_bytes() == b"Four")
    );
    let forwarded = &packets[0].messages[0];
    let reply = &packets[1].messages[0];
    assert_eq!(forwarded.subject, b"Forwarded");
    assert_eq!(reply.subject, b"Local reply");
    let metadata = forwarded.metadata().unwrap();
    let net_node = |node| packet::NetNode { net: 244, node };
    assert_eq!(metadata.area, Some(b"TEST".as_slice()));
    assert_eq!(
        metadata.seen_by,
        [net_node(1), net_node(2), net_node(3), net_node(4)]
    );
    assert_eq!(
        metadata.path,
        [
            packet::NetNode { net: 453, node: 5 },
            net_node(1),
            net_node(2)
        ]
    );
    assert!(String::from_utf8_lossy(&forwarded.text).contains(" * Origin: Upstream (2:453/5)"));
    let reply_metadata = reply.metadata().unwrap();
    assert_eq!(reply_metadata.path, [net_node(2)]);
    assert!(
        reply_metadata
            .kludges
            .iter()
            .any(|k| k.name == b"MSGID" && k.value.starts_with(b"2:244/2 "))
    );
    assert!(
        reply_metadata
            .kludges
            .iter()
            .any(|k| k.name == b"REPLY" && k.value == b"2:453/5 0000abcd")
    );
    let body = std::str::from_utf8(&reply.text).unwrap();
    assert!(body.contains(
        "\x01CHRS: UTF-8 4\rA new reply \u{2603}\r--- Maximus v4\r * Origin: Test board (2:244/2)\r"
    ));
}
