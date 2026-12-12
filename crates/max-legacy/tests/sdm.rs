//! `*.MSG` area decoding against synthetic and authentic fixtures (M2-E02-S03).

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use max_legacy::Diagnostic;
use max_legacy::sdm::{SdmMessage, is_high_water_marker, read_sdm_area};
use max_legacy::text::cp437;

#[test]
fn synthetic_area_with_gaps() {
    let area = read_sdm_area(&common::synthetic_dir("sdm")).unwrap();
    assert_eq!(area.diagnostics, Vec::<Diagnostic>::new());
    assert_eq!(area.high_water, 3);
    let numbers: Vec<u32> = area.messages.iter().map(|m| m.number).collect();
    assert_eq!(numbers, [2, 3, 5]);

    let first = &area.messages[0];
    assert_eq!(first.header.from, "Sysop Mike");
    assert_eq!(first.header.to, "All");
    assert_eq!(first.header.subject, "First *.MSG message");
    assert_eq!(first.header.date, "05 Jan 01  14:03:22");
    assert_eq!(
        common::stamp(first.header.date_written),
        "2001-01-05 14:03:22"
    );
    assert_eq!(
        common::stamp(first.header.date_arrived),
        "2001-01-05 14:03:24"
    );
    assert_eq!((first.header.orig_net, first.header.orig_node), (249, 106));
    assert_eq!(first.header.up, 3);
    assert_eq!(first.kludges, ["MSGID: 1:249/106 5e000002"]);
    assert_eq!(
        cp437(&first.text),
        "Hello from SDM.\rCP437: \u{c9}t\u{e9} \u{2592}\u{2593}\u{2588}\r"
    );

    let reply = &area.messages[1];
    assert_eq!(reply.header.reply, 2);
    assert_eq!(cp437(&reply.text), "Reply body without a trailing NUL\r");

    let netmail = &area.messages[2];
    assert_eq!(netmail.header.attr & 1, 1);
    assert_eq!((netmail.header.dest_net, netmail.header.dest_node), (1, 1));
    assert_eq!(
        netmail.kludges,
        ["INTL 2:1/1 1:249/106", "FMPT 3", "TOPT 0"]
    );
    assert_eq!(cp437(&netmail.text), "Routed netmail.\r");

    assert_eq!(area.last_read, [3, 2, 0, 5]);
    assert_eq!(area.legacy_last_read, None);
    assert_eq!(area.last_read(1), 2);
    assert_eq!(area.last_read(0), 3);
    assert_eq!(area.last_read(40), 0);
}

#[test]
fn marker_is_recognised_only_in_one_msg() {
    let marker = common::synthetic("sdm/1.MSG");
    assert!(is_high_water_marker(&marker));
    assert!(!is_high_water_marker(&common::synthetic("sdm/2.MSG")));
    // Outside 1.MSG the marker is an ordinary (odd) message.
    let parsed = SdmMessage::parse(9, &marker).unwrap();
    assert_eq!(parsed.header.reply, 3);
    assert_eq!(parsed.header.subject, "High wadda' mark");
}

#[test]
fn lower_case_names_truncated_files_and_legacy_lastread() {
    let dir = std::env::temp_dir().join(format!("max-legacy-sdm-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("4.msg"), common::synthetic("sdm/2.MSG")).unwrap();
    fs::write(dir.join("10.MSG"), [0_u8; 50]).unwrap();
    fs::write(dir.join("notes.txt"), b"ignored").unwrap();
    fs::write(dir.join("lastread"), 7_u16.to_le_bytes()).unwrap();
    fs::write(dir.join("LastRead.Bbs"), [9, 0, 4, 0]).unwrap();
    let area = read_sdm_area(&dir).unwrap();
    fs::remove_dir_all(&dir).unwrap();

    assert_eq!(area.messages.len(), 1);
    assert_eq!(area.messages[0].number, 4);
    assert_eq!(area.high_water, 0);
    assert_eq!(area.diagnostics.len(), 1);
    assert!(area.diagnostics[0].message.contains("10.MSG"));
    assert_eq!(area.last_read(0), 7);
    assert_eq!(area.last_read(1), 4);
}

#[test]
fn missing_directory_is_an_error() {
    assert!(read_sdm_area(&common::synthetic_dir("no-such-area")).is_err());
}

#[test]
fn authentic_area_written_by_maximus() {
    let area = read_sdm_area(&common::lab_dir("MSG/SDM")).unwrap();
    assert_eq!(area.diagnostics, Vec::<Diagnostic>::new());
    // Maximus numbers a new local area from 1.MSG and writes no high-water marker.
    assert_eq!(area.high_water, 0);
    let numbers: Vec<u32> = area.messages.iter().map(|m| m.number).collect();
    assert_eq!(numbers, [1, 2]);

    let first = &area.messages[0];
    assert_eq!(
        (first.header.from.as_str(), first.header.to.as_str()),
        ("Cora Bradley", "All")
    );
    assert_eq!(first.header.subject, "Test MSG");
    assert_eq!(first.header.date, "12 Dec 26  14:58:46");
    assert_eq!(
        common::stamp(first.header.date_written),
        "2026-12-12 14:58:46"
    );
    assert_eq!(first.header.date_written, first.header.date_arrived);
    assert_eq!(
        (first.header.attr, first.header.reply, first.header.up),
        (0x0100, 0, 0)
    );
    assert_eq!(first.kludges, ["MSGID: 0:0/0.0 6b1da776"]);
    assert_eq!(
        cp437(&first.text),
        "This is a test in a *.MSG type area\r\r"
    );

    let second = &area.messages[1];
    assert_eq!(second.header.to, "Cora");
    assert_eq!(second.header.subject, "Test");
    assert_eq!(cp437(&second.text), "This is a test reply\r");

    assert_eq!(area.last_read, Vec::<u16>::new());
    assert_eq!(area.legacy_last_read, None);
    assert_eq!(area.last_read(0), 0);
}
