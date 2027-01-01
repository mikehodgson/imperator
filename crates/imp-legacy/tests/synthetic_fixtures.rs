//! Cross-checks the synthetic Maximus fixtures against the layouts in `docs/v3-reference/`.
//!
//! The fixtures are written by `scripts/fixtures/gen_synthetic.py`. These tests decode them
//! independently, from the reference pages, so that the Python generator and the docs are
//! checked against each other before the real codecs in this crate exist.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use md5::Md5;
use sha2::{Digest, Sha256};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/synthetic")
}

fn read(rel: &str) -> Vec<u8> {
    fs::read(root().join(rel)).unwrap()
}

fn u16_at(b: &[u8], ofs: usize) -> u16 {
    u16::from_le_bytes(b[ofs..ofs + 2].try_into().unwrap())
}

fn u32_at(b: &[u8], ofs: usize) -> u32 {
    u32::from_le_bytes(b[ofs..ofs + 4].try_into().unwrap())
}

fn usize_at(b: &[u8], ofs: usize) -> usize {
    usize::try_from(u32_at(b, ofs)).unwrap()
}

/// A NUL-terminated string inside a fixed-size field.
fn cstr(b: &[u8], ofs: usize, len: usize) -> &[u8] {
    let field = &b[ofs..ofs + len];
    let end = field.iter().position(|&c| c == 0).unwrap_or(len);
    &field[..end]
}

/// The Maximus hash, per `user-file.md`.
fn max_hash(s: &[u8]) -> u32 {
    let mut acc: u32 = 0;
    for &b in s {
        acc = (acc << 4).wrapping_add(u32::from(b.to_ascii_lowercase()));
        let top = acc & 0xF000_0000;
        if top != 0 {
            acc |= top >> 24;
            acc |= top;
        }
    }
    acc & 0x7FFF_FFFF
}

/// Decodes a stamp (date word, then time word) into (y, m, d, hh, mm, ss).
fn stamp(b: &[u8], ofs: usize) -> (u16, u16, u16, u16, u16, u16) {
    let date = u16_at(b, ofs);
    let time = u16_at(b, ofs + 2);
    (
        (date >> 9) + 1980,
        (date >> 5) & 0x0F,
        date & 0x1F,
        time >> 11,
        (time >> 5) & 0x3F,
        (time & 0x1F) * 2,
    )
}

#[test]
fn manifest_lists_every_file_with_matching_size_and_hash() {
    let manifest = fs::read_to_string(root().join("MANIFEST.md")).unwrap();
    let mut listed = BTreeSet::new();
    for line in manifest.lines().filter(|l| l.starts_with("| `")) {
        let cols: Vec<&str> = line.split('|').map(str::trim).collect();
        let rel = cols[1].trim_matches('`');
        let size: usize = cols[2].parse().unwrap();
        let sha = cols[3].trim_matches('`');
        let data = read(rel);
        assert_eq!(data.len(), size, "{rel}: size");
        let digest = Sha256::digest(&data)
            .iter()
            .fold(String::new(), |mut s, b| {
                write!(s, "{b:02x}").unwrap();
                s
            });
        assert_eq!(digest, sha, "{rel}: sha256");
        listed.insert(rel.to_owned());
    }
    let mut on_disk = BTreeSet::new();
    let mut stack = vec![root()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path.strip_prefix(root()).unwrap();
                let rel = rel.to_string_lossy().replace('\\', "/");
                if rel != "MANIFEST.md" {
                    on_disk.insert(rel);
                }
            }
        }
    }
    assert_eq!(listed, on_disk);
}

#[test]
fn user_file_matches_reference_layout() {
    let bbs = read("users/USER.BBS");
    let idx = read("users/USER.IDX");
    assert_eq!(bbs.len() % 460, 0);
    let users: Vec<&[u8]> = bbs.chunks(460).collect();
    assert_eq!(users.len(), 5);
    assert_eq!(idx.len(), users.len() * 8);

    for (n, u) in users.iter().enumerate() {
        assert_eq!(u[161], 23, "struct_len");
        assert_eq!(usize::from(u16_at(u, 108)), n, "lastread_ptr");
        assert_eq!(u32_at(&idx, n * 8), max_hash(cstr(u, 0, 36)), "name hash");
        assert_eq!(
            u32_at(&idx, n * 8 + 4),
            max_hash(cstr(u, 72, 21)),
            "alias hash"
        );
    }

    let sysop = users[0];
    assert_eq!(cstr(sysop, 0, 36), b"Sysop Mike");
    assert_eq!(sysop[135] & 0x40, 0x40, "MD5 bit");
    assert_eq!(&sysop[112..128], Md5::digest(b"secret").as_slice());
    assert_eq!(u16_at(sysop, 404), 100);
    assert_eq!(u32_at(sysop, 196), u32::MAX);

    let alice = users[1];
    assert_eq!(alice[135] & 0x40, 0);
    assert_eq!(cstr(alice, 112, 16), b"wonderland");
    assert_eq!(stamp(alice, 240), (2001, 1, 5, 14, 3, 22));

    assert_eq!(u16_at(users[2], 164) & 0x01, 0x01, "deleted");
    // "Jürgen Müller" in CP437: ü is 0x81.
    assert_eq!(cstr(users[3], 0, 36), b"J\x81rgen M\x81ller");
    // "Grüße" with only ASCII letters lower-cased: ü 0x81, ß 0xE1.
    assert_eq!(&users[3][112..128], Md5::digest(b"gr\x81\xe1e").as_slice());
    assert_eq!(cstr(users[4], 0, 36).len(), 35);
    assert_eq!(u16_at(users[4], 404), 65535);

    let truncated = read("users-truncated/USER.BBS");
    assert_eq!(truncated.len() / 460, 2);
    assert_eq!(truncated.len() % 460, 200);
}

#[test]
fn hash_matches_hand_computed_values() {
    assert_eq!(max_hash(b""), 0);
    // 'a' = 0x61; ('a' << 4) + 'b' = 0x672.
    assert_eq!(max_hash(b"ab"), 0x672);
    assert_eq!(max_hash(b"AB"), max_hash(b"ab"));
}

struct Frame {
    next: usize,
    prev: usize,
    length: usize,
    msg_length: usize,
    clen: usize,
    kind: u16,
}

fn frame(sqd: &[u8], ofs: usize) -> Frame {
    assert_eq!(u32_at(sqd, ofs), 0xAFAE_4453, "frame id at {ofs}");
    Frame {
        next: usize_at(sqd, ofs + 4),
        prev: usize_at(sqd, ofs + 8),
        length: usize_at(sqd, ofs + 12),
        msg_length: usize_at(sqd, ofs + 16),
        clen: usize_at(sqd, ofs + 20),
        kind: u16_at(sqd, ofs + 24),
    }
}

#[test]
fn squish_base_matches_reference_layout() {
    let sqd = read("squish/SYNTH.SQD");
    let sqi = read("squish/SYNTH.SQI");
    let sql = read("squish/SYNTH.SQL");

    assert_eq!(u16_at(&sqd, 0), 256);
    assert_eq!(u16_at(&sqd, 130), 28);
    let num_msg = usize_at(&sqd, 4);
    assert_eq!(num_msg, 5);
    assert_eq!(u32_at(&sqd, 20), 9, "next uid");
    assert_eq!(usize_at(&sqd, 120), sqd.len(), "end_frame");
    assert_eq!(sqi.len(), num_msg * 12);

    // Walk the message chain; it must visit the index entries in order.
    let mut ofs = usize_at(&sqd, 104);
    let mut prev = 0;
    let mut uids = Vec::new();
    for entry in sqi.chunks(12) {
        assert_eq!(usize_at(entry, 0), ofs);
        let f = frame(&sqd, ofs);
        assert_eq!(f.kind, 0);
        assert_eq!(f.prev, prev);
        assert!(f.msg_length <= f.length);
        let x = &sqd[ofs + 28..];
        let uid = u32_at(x, 214);
        assert_eq!(u32_at(entry, 4), uid);
        assert_eq!(u32_at(x, 0) & 0x0002_0000, 0x0002_0000, "UID valid");
        let to_hash = u32_at(entry, 8);
        assert_eq!(to_hash & 0x7FFF_FFFF, max_hash(cstr(x, 40, 36)));
        assert_eq!(to_hash & 0x8000_0000 != 0, uid == 3, "received bit");
        let ctrl = &x[238..238 + f.clen];
        assert_eq!(ctrl[0], 0x01, "kludges start with SOH");
        let text_len = f.msg_length - 238 - f.clen;
        if uid == 5 {
            assert!(text_len > 65_536, "huge message");
        }
        if uid == 3 {
            assert_eq!(u32_at(x, 174), 1, "replyto");
        }
        if uid == 7 {
            assert!(f.length > f.msg_length, "reused frame has slack");
        }
        uids.push(uid);
        prev = ofs;
        ofs = f.next;
    }
    assert_eq!(ofs, 0);
    assert_eq!(prev, usize_at(&sqd, 108), "last_frame");
    assert_eq!(uids, [1, 3, 5, 6, 7]);

    // Free chain.
    let mut ofs = usize_at(&sqd, 112);
    let mut free = 0;
    let mut last = 0;
    while ofs != 0 {
        let f = frame(&sqd, ofs);
        assert_eq!((f.kind, f.msg_length, f.clen), (1, 0, 0));
        free += 1;
        last = ofs;
        ofs = f.next;
    }
    assert_eq!(free, 2);
    assert_eq!(last, usize_at(&sqd, 116));

    let lastread: Vec<u32> = sql.chunks(4).map(|c| u32_at(c, 0)).collect();
    assert_eq!(lastread, [7, 3, 0, 5]);
}

#[test]
fn squish_edge_cases() {
    let empty = read("squish-empty/EMPTY.SQD");
    assert_eq!(empty.len(), 256);
    assert_eq!(u32_at(&empty, 20), 1, "next uid");
    assert_eq!(u32_at(&empty, 104), 0);
    assert_eq!(usize_at(&empty, 120), 256);
    assert_eq!(read("squish-empty/EMPTY.SQI").len(), 0);

    let bad = read("squish-corrupt/BADID.SQD");
    let sqi = read("squish-corrupt/BADID.SQI");
    let uid3 = usize_at(&sqi, 12);
    assert_eq!(u32_at(&bad, uid3), 0xDEAD_BEEF);
}

#[test]
fn sdm_messages_match_reference_layout() {
    let hwm = read("sdm/1.MSG");
    assert_eq!(cstr(&hwm, 0, 36), b"-=|\xFFSquishMail\xFF|=-");
    assert_eq!(cstr(&hwm, 36, 36), cstr(&hwm, 0, 36));
    assert_eq!(u16_at(&hwm, 184), 3, "high-water mark");

    let m2 = read("sdm/2.MSG");
    assert_eq!(cstr(&m2, 0, 36), b"Sysop Mike");
    assert_eq!(u16_at(&m2, 188), 3, "up");
    assert_eq!(stamp(&m2, 176), (2001, 1, 5, 14, 3, 22));
    assert_eq!(m2.last(), Some(&0));

    let m3 = read("sdm/3.MSG");
    assert_eq!(u16_at(&m3, 184), 2, "reply");
    assert_ne!(m3.last(), Some(&0), "no trailing NUL");

    let m5 = read("sdm/5.MSG");
    assert_eq!(u16_at(&m5, 186) & 0x0001, 0x0001, "private");
    assert!(m5[190..].starts_with(b"\x01INTL "));

    assert!(!root().join("sdm/4.MSG").exists());
    assert_eq!(read("sdm/LASTREAD.BBS").len(), 8);
}

fn dmp_string(dmp: &[u8], ofs: usize) -> &[u8] {
    let len = usize::from(u16_at(dmp, ofs));
    let s = &dmp[ofs + 2..ofs + 2 + len];
    assert_eq!(s.last(), Some(&0), "length includes the NUL");
    &s[..len - 1]
}

#[test]
fn file_base_matches_reference_layout() {
    let dat = read("files/FILES.DAT");
    let idx = read("files/FILES.IDX");
    let dmp = read("files/FILES.DMP");
    assert_eq!(&dmp[..3], b"\0\0\0");
    assert_eq!(dat.len(), 4 * 64);
    assert_eq!(idx.len(), 4 * 16);

    let recs: Vec<&[u8]> = dat.chunks(64).collect();
    for r in &recs {
        assert_eq!(r[13], 64, "struct_len");
        assert_ne!(u32_at(r, 42), 0, "desc always set");
    }
    assert_eq!(cstr(recs[0], 0, 13), b"MAXIMUS.ZIP");
    assert_eq!(
        dmp_string(&dmp, usize_at(recs[0], 42)),
        b"Maximus BBS archive"
    );
    assert_eq!(dmp_string(&dmp, usize_at(recs[0], 38)), b"Sysop Mike");
    assert_eq!(u32_at(recs[0], 22), 12, "times_dl");
    assert_eq!(u16_at(recs[0], 14) & 0x40, 0x40, "FF_DLCTR");
    assert_eq!(u16_at(recs[2], 14) & 0x02, 0x02, "FF_OFFLINE");
    assert_eq!(dmp_string(&dmp, usize_at(recs[3], 46)), b"D:\\Archive\\");
    assert_eq!(dmp_string(&dmp, usize_at(recs[3], 16)), b"priv>=100");

    let entries: Vec<&[u8]> = idx.chunks(16).collect();
    assert!(
        entries.windows(2).all(|w| w[0][..12] < w[1][..12]),
        "sorted"
    );
    for e in entries {
        let rec = recs[usize::from(u16_at(e, 14))];
        assert_eq!(cstr(e, 0, 12), cstr(rec, 0, 13));
    }
}

#[test]
fn callers_and_stats_match_reference_layout() {
    let callers = read("callers/CALLERS.BBS");
    assert_eq!(callers.len(), 3 * 128);
    let first = &callers[..128];
    assert_eq!(cstr(first, 0, 36), b"Sysop Mike");
    assert_eq!(stamp(first, 72), (2002, 3, 9, 20, 0, 0));
    assert_eq!(u16_at(first, 82), 0x8000);
    let third = &callers[256..];
    assert_eq!(u16_at(third, 82), 0x0080);
    assert_eq!(i16::from_le_bytes([third[112], third[113]]), -5);

    let stats = read("callers/bbstat01.bbs");
    assert_eq!(stats.len(), 67);
    assert_eq!(stats[0], 1);
    assert_eq!(u32_at(&stats, 1), 4242);
    assert_eq!(cstr(&stats, 31, 36), b"Alice Example");
    assert_eq!(read("callers/bbstat0a.bbs").len(), 61);

    let lastus = read("callers/lastus01.bbs");
    assert_eq!(lastus, read("users/USER.BBS")[460..920]);
}
