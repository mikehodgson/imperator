//! Packet wire compatibility and deterministic mutation fuzzing.
#![allow(clippy::unwrap_used)]

use imp_ftn::packet::{Error, Header, Kind, Message, NetNode, Packet, Password};

fn example(kind: Kind) -> Packet {
    let origin = match kind {
        Kind::Type2 => "2:999/1",
        Kind::Type2Plus => "2:999/1.23",
        Kind::Type22 => "2:999/1.23@fido239a",
    };
    Packet {
        header: Header {
            kind,
            origin: origin.parse().unwrap(),
            destination: "1:222/3".parse().unwrap(),
            password: Password::new(b"12345678").unwrap(),
            timestamp: (kind != Kind::Type22).then_some([2026, 2, 15, 12, 0, 0]),
            product: 254,
            revision: [0; 2],
        },
        messages: vec![Message {
            origin: NetNode { net: 9, node: 5 },
            destination: NetNode { net: 8, node: 7 },
            attributes: 1,
            cost: 0,
            date: *b"15 Mar 26  12:00:00",
            to: b"All".to_vec(),
            from: b"Reader".to_vec(),
            subject: b"Test \x82".to_vec(),
            text: b"AREA:EXAMPLE\r\x01MSGID: 2:9/5 abc\rHello\r\nSEEN-BY: 9/5 6 8/7\r\x01PATH: 9/5 6\r".to_vec(),
        }],
    }
}

#[test]
fn round_trip_all_header_variants_and_expand_routing_lines() {
    for kind in [Kind::Type2, Kind::Type2Plus, Kind::Type22] {
        let original = example(kind);
        let bytes = original.encode().unwrap();
        let decoded = Packet::decode(&bytes).unwrap();
        assert_eq!(decoded, original);
        let metadata = decoded.messages[0].metadata().unwrap();
        assert_eq!(metadata.area.unwrap(), b"EXAMPLE");
        assert_eq!(metadata.kludges[0].value, b"2:9/5 abc");
        assert_eq!(
            metadata.seen_by,
            [
                NetNode { net: 9, node: 5 },
                NetNode { net: 9, node: 6 },
                NetNode { net: 8, node: 7 },
            ]
        );
        assert_eq!(metadata.path, metadata.seen_by[..2]);
    }
}

#[test]
fn distinguishes_valid_and_invalid_capability_copies() {
    let plus = example(Kind::Type2Plus);
    let mut bytes = plus.encode().unwrap();
    assert_eq!(&bytes[20..22], &[255, 255]);
    assert_eq!(&bytes[38..42], &[231, 3, 0, 1]);
    bytes[45] = 0x80;
    assert_eq!(
        Packet::decode(&bytes).unwrap().header.origin,
        plus.header.origin
    );
    bytes[41] = 2;
    let plain = Packet::decode(&bytes).unwrap();
    assert_eq!(plain.header.kind, Kind::Type2);
    assert_eq!(plain.header.origin.point, 0);
}

#[test]
fn accepts_packet_written_by_golded_ftn_packet() {
    // Independent golded-ftn-packet 1.0.0 output with original test data.
    // See the FTN packet reference for the fixture inputs.
    let hex = "
      01 00 03 00 ea 07 02 00 0f 00 0c 00 00 00 00 00 00 00 02 00 ff ff de 00
      fe 00 00 00 00 00 00 00 00 00 02 00 01 00 e7 03 00 01 00 00 01 00 02 00
      01 00 17 00 04 00 00 00 00 00 02 00 01 00 03 00 e7 03 de 00 00 00 00 00
      31 35 20 4d 61 72 20 32 36 20 20 31 32 3a 30 30 3a 30 30 00
      45 78 61 6d 70 6c 65 20 52 65 63 65 69 76 65 72 00
      45 78 61 6d 70 6c 65 20 53 65 6e 64 65 72 00
      49 6e 74 65 72 6f 70 20 66 69 78 74 75 72 65 00
      01 49 4e 54 4c 20 31 3a 32 32 32 2f 33 20 32 3a 39 39 39 2f 31 0d
      01 46 4d 50 54 20 32 33 0d 01 54 4f 50 54 20 34 0d
      01 43 48 52 53 3a 20 43 50 38 35 30 20 32 0d
      41 6e 20 6f 72 69 67 69 6e 61 6c 20 74 65 73 74 20 6d 65 73 73 61 67 65
      2e 0d 00 00 00";
    let bytes: Vec<_> = hex
        .split_ascii_whitespace()
        .map(|pair| u8::from_str_radix(pair, 16).unwrap())
        .collect();
    let packet = Packet::decode(&bytes).unwrap();
    assert_eq!(packet.header.origin, "2:999/1.23".parse().unwrap());
    assert_eq!(packet.header.destination, "1:222/3.4".parse().unwrap());
    assert_eq!(packet.messages[0].subject, b"Interop fixture");
    assert_eq!(packet.messages[0].metadata().unwrap().kludges.len(), 4);
    assert_eq!(packet.encode().unwrap(), bytes);
}

#[test]
fn rejects_truncations_and_fuzzes_near_valid_packets() {
    for kind in [Kind::Type2, Kind::Type2Plus, Kind::Type22] {
        let input = example(kind).encode().unwrap();
        for end in 0..input.len() {
            assert!(
                Packet::decode(&input[..end]).is_err(),
                "accepted prefix {end}"
            );
        }
        let mut mutated = input.clone();
        for i in 0..input.len() {
            for byte in [0, 1, 0x80, 0xff] {
                mutated[i] = byte;
                if let Ok(packet) = Packet::decode(&mutated) {
                    for message in &packet.messages {
                        let _ = message.metadata();
                    }
                    let encoded = packet.encode().unwrap();
                    assert_eq!(Packet::decode(&encoded).unwrap(), packet);
                }
            }
            mutated[i] = input[i];
        }
        mutated.push(1);
        assert!(matches!(Packet::decode(&mutated), Err(Error::Trailing(_))));
    }
}
