//! Golden packet members and a fixture for checking independent readers.

#![allow(clippy::unwrap_used)]

use std::{collections::BTreeMap, io::Read as _};

use max_session::qwk::{self, Conference, Control};
use max_store::messages::{Attributes, Message, MessageData};

#[test]
fn qwk_members_match_golden_packet() {
    let message = Message {
        id: 1,
        area_id: 42,
        number: 3,
        uid: 87,
        data: MessageData {
            to_name: "Ada Lovelace".into(),
            from_name: "Grace Hopper".into(),
            subject: "Offline test".into(),
            written_at: Some("2026-12-13T20:09:00".parse().unwrap()),
            body: "First line\rSecond line".into(),
            attributes: Attributes::PRIVATE,
            reply_to_uid: Some(66),
            ..MessageData::default()
        },
    };
    let mut second = message.clone();
    second.uid = 90;
    second.data.body = "1234567890".repeat(17);
    second.data.attributes = Attributes::RECEIVED;
    let messages = [(message, true), (second, false)];
    let conference = [Conference {
        number: 7,
        name: "GENERAL",
        messages: &messages,
    }];
    let control = Control {
        id: "MAXIMUS",
        bbs: "Sample BBS",
        city: "",
        phone: "555-0100",
        sysop: "Operator",
        caller: "Ada Lovelace",
        created: "2026-12-13T20:09:00".parse().unwrap(),
    };
    let files = qwk::build(
        &control,
        &conference,
        BTreeMap::from([("HELLO".into(), b"Welcome".to_vec())]),
        0,
    )
    .unwrap();
    assert_eq!(
        files["CONTROL.DAT"],
        b"Sample BBS\r\n\r\n555-0100\r\nOperator\r\n0 ,MAXIMUS\r\n12-13-2026,20:09:00\r\nAda Lovelace\r\n\r\n0\r\n0\r\n0\r\n7\r\nGENERAL\r\nHELLO\r\n\r\n\r\n",
    );
    assert_eq!(files["007.NDX"], [0, 0, 0, 130, 7, 0, 0, 0, 131, 7]);
    assert_eq!(files["PERSONAL.NDX"], [0, 0, 0, 130, 7]);
    let header = concat!(
        "*87     12-13-2620:09",
        "Ada Lovelace             ",
        "Grace Hopper             ",
        "Offline test             ",
        "            66      2     ",
    );
    let mut expected = b"Produced by Maximus v4".to_vec();
    expected.resize(128, b' ');
    expected.extend_from_slice(header.as_bytes());
    expected.extend_from_slice(b"\xe1\x07\x00   First line\xe3Second line");
    expected.resize(384, b' ');
    assert_eq!(&files["MESSAGES.DAT"][..384], expected);
    let second = &files["MESSAGES.DAT"][384..];
    assert_eq!(&second[..8], b"-90     ");
    assert_eq!(&second[116..122], b"3     ");
    assert_eq!(&second[128..298], b"1234567890".repeat(17));
    assert_eq!(&second[298..], [b' '; 86]);
    assert!(qwk::build(&control, &conference, BTreeMap::new(), 1).is_err());

    let bytes = qwk::archive(&files).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    assert_eq!(archive.len(), files.len());
    for (name, expected) in files {
        let mut entry = archive.by_name(&name).unwrap();
        let mut contents = Vec::new();
        entry.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, expected, "{name}");
    }
    if let Some(path) = std::env::var_os("MAXIMUS_QWK_FIXTURE") {
        std::fs::write(path, bytes).unwrap();
    }
}

#[test]
fn rep_validates_identity_and_framing_before_returning_records() {
    let mut body = vec![b' '; 384];
    body[..7].copy_from_slice(b"MAXIMUS");
    body[129..136].copy_from_slice(b"  7    ");
    body[149..152].copy_from_slice(b"All");
    body[199..204].copy_from_slice(b"Reply");
    body[244..250].copy_from_slice(b"2     ");
    body[256..267].copy_from_slice(b"Line 1\xe3Caf\x82");
    let archive =
        |entry: Vec<u8>| qwk::archive(&qwk::Files::from([("maximus.msg".into(), entry)])).unwrap();
    let bytes = archive(body.clone());
    let replies = qwk::replies(&bytes, "MAXIMUS").unwrap();
    let reply = replies[0].as_ref().unwrap();
    assert_eq!(reply.conference, 7);
    assert_eq!(reply.body, "Line 1\rCaf\u{e9}");
    assert_eq!(reply.parent, None);

    let mut wrong = body.clone();
    wrong[0] = b'X';
    assert!(qwk::replies(&archive(wrong), "MAXIMUS").is_err());
    body[244] = b'3';
    assert!(qwk::replies(&archive(body), "MAXIMUS").is_err());
}
