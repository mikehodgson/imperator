//! Squish decoding against synthetic and authentic fixtures (M2-E02-S02).

#![allow(clippy::unwrap_used)]

mod common;

use imp_legacy::Diagnostic;
use imp_legacy::squish::{NetAddr, SquishBase, frame_type, read_squish, text_string};

fn synthetic(base: &str) -> SquishBase {
    read_squish(
        &common::synthetic(&format!("{base}.SQD")),
        &common::synthetic(&format!("{base}.SQI")),
    )
    .unwrap()
}

fn lab(name: &str) -> SquishBase {
    read_squish(
        &common::lab(&format!("MSG/{name}.SQD")),
        &common::lab(&format!("MSG/{name}.SQI")),
    )
    .unwrap()
}

#[test]
fn synthetic_base_reads_every_live_message() {
    let base = synthetic("squish/SYNTH");
    assert_eq!(base.diagnostics, Vec::<Diagnostic>::new());
    assert_eq!(base.header.sz_sqhdr, 28);
    assert_eq!(base.header.num_msg, 5);
    assert_eq!(base.messages.len(), base.header.num_msg as usize);
    assert_eq!((base.header.next_uid, base.header.high_water), (9, 2));
    assert_eq!((base.header.max_msg, base.header.keep_days), (500, 90));
    assert_eq!(base.header.base, "Msg\\Synth\\SYNTH");
    assert_eq!(base.free_frames.len(), 2);

    let uids: Vec<u32> = base.messages.iter().map(|m| m.uid).collect();
    assert_eq!(uids, [1, 3, 5, 6, 7]);
    let numbers: Vec<u32> = base.messages.iter().map(|m| m.number).collect();
    assert_eq!(numbers, [1, 2, 3, 4, 5]);

    let first = &base.messages[0];
    assert_eq!(first.header.from, "Sysop Mike");
    assert_eq!(first.header.to, "All");
    assert_eq!(first.header.subject, "Welcome to the synthetic echo");
    assert_eq!(
        first.header.orig,
        NetAddr {
            zone: 1,
            net: 249,
            node: 106,
            point: 0
        }
    );
    assert_eq!(first.header.dest.to_string(), "1:249/0");
    assert_eq!(first.header.utc_ofs, -300);
    assert_eq!(first.header.replies[0], 3);
    assert_eq!(first.header.umsgid, Some(1));
    assert_eq!(first.header.ftsc_date, "09 Mar 02  20:00:00");
    assert_eq!(
        common::stamp(first.header.date_written),
        "2002-03-09 20:00:00"
    );
    assert_eq!(
        common::stamp(first.header.date_arrived),
        "2002-03-09 20:00:02"
    );
    assert_eq!(
        first.kludges,
        ["MSGID: 1:249/106 5d000001", "PID: Max4-synth"]
    );
    assert_eq!(
        text_string(first),
        "Hello, world.\r\rThis base was written by gen_synthetic.py.\r"
    );
    assert!(!first.received);

    let reply = &base.messages[1];
    assert_eq!(reply.header.reply_to, 1);
    assert!(reply.received);
    assert_eq!(reply.kludges[2], "REPLY: 1:249/106 5d000001");
    assert!(text_string(reply).contains("\u{2554}\u{2550}\u{2550}\u{2557}"));

    let large = &base.messages[2];
    assert_eq!(large.header.from, "J\u{fc}rgen M\u{fc}ller");
    assert!(large.text.len() > 64 * 1024);
    assert!(!large.text.contains(&0));

    assert_eq!(base.messages[3].header.attr & 1, 1);

    // uid 7 sits in a reused frame; its slack must not leak into the text.
    let reused = &base.messages[4];
    assert!(reused.frame < large.frame);
    assert_eq!(
        text_string(reused),
        "Short text in a frame that once held a longer message.\r"
    );
}

#[test]
fn bad_frame_id_is_reported_and_skipped() {
    let base = synthetic("squish-corrupt/BADID");
    let uids: Vec<u32> = base.messages.iter().map(|m| m.uid).collect();
    assert_eq!(uids, [1, 5, 6, 7]);
    let messages: Vec<&str> = base
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        messages
            .iter()
            .any(|m| m.starts_with("message 2:") && m.contains("bad id 0xdeadbeef")),
        "{messages:?}"
    );
    assert!(
        messages.iter().any(|m| m.contains("message chain")),
        "{messages:?}"
    );
}

#[test]
fn empty_base_has_no_messages() {
    let base = synthetic("squish-empty/EMPTY");
    assert_eq!(base.diagnostics, Vec::<Diagnostic>::new());
    assert_eq!(base.messages.len(), 0);
    assert_eq!(base.header.next_uid, 1);
    assert_eq!(base.header.end_frame, 256);
}

#[test]
fn short_index_falls_back_to_the_message_chain() {
    let sqd = common::synthetic("squish/SYNTH.SQD");
    let sqi = common::synthetic("squish/SYNTH.SQI");
    let base = read_squish(&sqd, &sqi[..24]).unwrap();
    assert_eq!(base.messages.len(), 5);
    assert_eq!(base.diagnostics.len(), 1, "{:?}", base.diagnostics);
    assert_eq!(base.messages[4].uid, 7);
}

#[test]
fn cycles_and_wild_offsets_are_diagnosed() {
    let mut sqd = common::synthetic("squish/SYNTH.SQD");
    let sqi = common::synthetic("squish/SYNTH.SQI");
    let first = u32::from_le_bytes(sqd[104..108].try_into().unwrap()) as usize;
    // Point the first frame's next link back at itself.
    sqd[first + 4..first + 8].copy_from_slice(&u32::try_from(first).unwrap().to_le_bytes());
    let base = read_squish(&sqd, &sqi).unwrap();
    assert!(base.diagnostics.iter().any(|d| d.message.contains("cycle")));
    assert_eq!(base.messages.len(), 5);

    let mut sqi_bad = sqi.clone();
    sqi_bad[12..16].copy_from_slice(&0x7FFF_0000_u32.to_le_bytes());
    let base = read_squish(&common::synthetic("squish/SYNTH.SQD"), &sqi_bad).unwrap();
    assert_eq!(base.messages.len(), 4);
    assert!(
        base.diagnostics
            .iter()
            .any(|d| d.message.contains("outside the file"))
    );
}

#[test]
fn index_pointing_at_a_free_frame_is_diagnosed() {
    let sqd = common::synthetic("squish/SYNTH.SQD");
    let mut sqi = common::synthetic("squish/SYNTH.SQI");
    let base = read_squish(&sqd, &sqi).unwrap();
    let free = base.free_frames[0];
    sqi[0..4].copy_from_slice(&free.to_le_bytes());
    let base = read_squish(&sqd, &sqi).unwrap();
    assert_eq!(base.messages.len(), 4);
    assert!(
        base.diagnostics
            .iter()
            .any(|d| d.message.contains("is free"))
    );
    let head_type = sqd[free as usize + 24];
    assert_eq!(u16::from(head_type), frame_type::FREE);
}

#[test]
fn authentic_echo_area_decodes() {
    let base = lab("MUFFIN");
    assert_eq!(base.diagnostics, Vec::<Diagnostic>::new());
    assert_eq!(base.header.sz_sqhdr, 28);
    assert_eq!(base.header.len, 256);
    assert_eq!(base.messages.len(), base.header.num_msg as usize);
    assert_eq!(base.header.next_uid, 3);
    assert_eq!(base.header.max_msg, 100);

    let [first, reply] = base.messages.as_slice() else {
        unreachable!()
    };
    assert_eq!((first.uid, reply.uid), (1, 2));
    assert_eq!(first.header.from, "Cora Bradley");
    assert_eq!(first.header.to, "All");
    assert_eq!(first.header.subject, "Test");
    assert_eq!(first.header.attr, 0x0002_0100);
    assert_eq!(first.header.replies[0], 2);
    assert_eq!(first.kludges, ["MSGID: 0:0/0.0 6b1d6614"]);
    assert_eq!(
        text_string(first),
        "This is a TEST TO ALL\r\r--- Maximus 3.01\r * Origin: New Maximus System (0:0/0)\rSEEN-BY: 0/0\r\r"
    );
    assert_eq!(reply.header.reply_to, 1);
    assert_eq!(
        reply.kludges,
        ["MSGID: 0:0/0.0 6b1d67ee", "REPLY: 0:0/0.0 6b1d6614"]
    );
    assert!(reply.received);
    assert!(!first.received);
    assert!(first.header.date_written.to_datetime().is_some());
}

#[test]
fn authentic_private_area_decodes() {
    let base = lab("PRIVATE");
    assert_eq!(base.diagnostics, Vec::<Diagnostic>::new());
    let [message] = base.messages.as_slice() else {
        unreachable!()
    };
    assert_eq!(message.header.to, "New Sysop");
    assert_eq!(message.header.attr & 1, 1);
    assert_eq!(text_string(message), "This is a test\r\r");
}

#[test]
fn authentic_empty_areas_decode() {
    for name in ["NET", "PUBLIC"] {
        let base = lab(name);
        assert_eq!(base.diagnostics, Vec::<Diagnostic>::new(), "{name}");
        assert_eq!(base.messages.len(), 0);
        assert_eq!((base.header.next_uid, base.header.end_frame), (1, 256));
        assert_eq!(base.header.sz_sqhdr, 28);
    }
}
