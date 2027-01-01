//! `USER.BBS` and `USER.IDX` decoding against synthetic and authentic fixtures (M2-E02-S01).

#![allow(clippy::unwrap_used)]

mod common;

use imp_legacy::lastread::{self, read_squish_lastread};
use imp_legacy::users::{
    Password, User, check_user_index, delflag, read_user_file, read_user_index,
};
use imp_legacy::{Diagnostic, max_hash, max_hash_str};
use md5::{Digest, Md5};

fn md5(text: &[u8]) -> [u8; 16] {
    Md5::digest(text).into()
}

#[test]
fn synthetic_users_decode_every_field() {
    let file = read_user_file(&common::synthetic("users/USER.BBS"));
    assert!(file.diagnostics.is_empty(), "{:?}", file.diagnostics);
    assert_eq!(file.users.len(), 5);

    let sysop = &file.users[0];
    assert_eq!(sysop.name, "Sysop Mike");
    assert_eq!(sysop.alias, "Sysop");
    assert_eq!(sysop.city, "Ottawa, ON");
    assert_eq!(sysop.phone, "613-555-0100");
    assert_eq!(sysop.data_phone, "613-555-0199");
    assert_eq!(sysop.password, Password::Md5(md5(b"secret")));
    assert_eq!(sysop.privilege, 100);
    assert_eq!(sysop.xkeys, 0xFFFF_FFFF);
    assert_eq!(
        (sysop.times, sysop.msgs_posted, sysop.msgs_read),
        (412, 88, 1024)
    );
    assert_eq!(sysop.lastread_ptr, 0);
    assert_eq!(sysop.struct_len, 23);
    assert_eq!((sysop.help, sysop.video, sysop.bits), (2, 1, 0x41));
    assert_eq!(sysop.bits2, 0x00D2);
    assert_eq!(sysop.dob_year, 1970);
    assert_eq!((sysop.dob_day, sysop.dob_month), (15, 6));
    assert_eq!(sysop.time, 12);
    assert_eq!((sysop.width, sysop.len), (80, 24));
    assert_eq!(sysop.def_proto, -1);
    assert_eq!((sysop.up, sysop.down, sysop.downtoday), (1234, 5678, 0));
    assert_eq!((sysop.nup, sysop.ndown), (3, 7));
    assert_eq!(sysop.call, 1);
    assert_eq!(
        (sysop.msg_area.as_str(), sysop.file_area.as_str()),
        ("1", "1")
    );
    assert_eq!(common::stamp(sysop.date_1stcall), "2001-01-05 14:03:22");
    assert_eq!(common::stamp(sysop.date_pwd_chg), "2001-01-05 14:03:22");
    assert_eq!(common::stamp(sysop.ludate), "2002-03-09 21:15:40");
    assert_eq!(common::stamp(sysop.date_newfile), "2002-03-09 21:15:40");
    assert!(!sysop.is_deleted());

    let alice = &file.users[1];
    assert_eq!(alice.password, Password::Plain("wonderland".into()));
    assert_eq!(
        (alice.privilege, alice.xkeys, alice.lastread_ptr),
        (30, 0x101, 1)
    );

    let deleted = &file.users[2];
    assert!(deleted.is_deleted());
    assert_eq!(deleted.delflag, delflag::DELETED);
    assert_eq!(file.users.iter().filter(|u| u.is_deleted()).count(), 1);

    let cp437 = &file.users[3];
    assert_eq!(cp437.name, "J\u{fc}rgen M\u{fc}ller");
    assert_eq!(cp437.alias, "\u{c7}a\u{e7}a");
    assert_eq!(cp437.city, "K\u{f6}ln");
    // Maximus lower-cases ASCII only before hashing, so the umlauts stay as CP437 bytes.
    assert_eq!(cp437.password, Password::Md5(md5(b"gr\x81\xe1e")));
    assert_eq!(cp437.video, 2);

    let longest = &file.users[4];
    assert_eq!(longest.name, "A".repeat(35));
    assert_eq!(longest.alias, "B".repeat(20));
    assert_eq!(longest.city, "C".repeat(35));
    assert_eq!(longest.phone, "D".repeat(14));
    assert_eq!(longest.password, Password::Plain("E".repeat(15)));
    assert_eq!(longest.msg_area, "M".repeat(63));
    assert_eq!(longest.file_area, "F".repeat(63));
    assert_eq!(longest.privilege, 65535);
}

#[test]
fn synthetic_index_matches_user_hashes() {
    let users = common::synthetic("users/USER.BBS");
    let index = read_user_index(&common::synthetic("users/USER.IDX"));
    assert_eq!(index.len(), 5);
    assert_eq!(check_user_index(&users, &index), Vec::<Diagnostic>::new());
    for (user, entry) in read_user_file(&users).users.iter().zip(&index) {
        assert_eq!(user.index_entry(), *entry);
    }
    assert_eq!(index[3].name_hash, max_hash(b"J\x81rgen M\x81ller"));
    assert_eq!(index[3].name_hash, max_hash_str("J\u{fc}rgen M\u{fc}ller"));
}

#[test]
fn index_check_reports_mismatches_and_count() {
    let users = common::synthetic("users/USER.BBS");
    let mut index = read_user_index(&common::synthetic("users/USER.IDX"));
    index[1].alias_hash ^= 1;
    index.pop();
    let diagnostics = check_user_index(&users, &index);
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
}

#[test]
fn truncated_user_file_keeps_whole_records() {
    let file = read_user_file(&common::synthetic("users-truncated/USER.BBS"));
    assert_eq!(file.users.len(), 2);
    assert_eq!(file.diagnostics.len(), 1);
    assert_eq!(file.diagnostics[0].offset, Some(920));
    let users = common::synthetic("users-truncated/USER.BBS");
    let index = read_user_index(&common::synthetic("users-truncated/USER.IDX"));
    assert_eq!(check_user_index(&users, &index), Vec::<Diagnostic>::new());
}

#[test]
fn authentic_users_decode() {
    let file = read_user_file(&common::lab("USER.BBS"));
    assert!(file.diagnostics.is_empty(), "{:?}", file.diagnostics);
    assert_eq!(file.users.len(), 2);
    for user in &file.users {
        assert_eq!(user.struct_len, 23);
        assert!(!user.is_deleted());
    }
    let [sysop, caller] = file.users.as_slice() else {
        unreachable!()
    };
    assert_eq!(sysop.name, "New Sysop");
    assert_eq!(caller.name, "Cora Bradley");
    assert_eq!(caller.city, "Milltown, Elsewhere");
    assert_eq!(caller.lastread_ptr, 1);
    assert_eq!((sysop.privilege, caller.privilege), (100, 100));
    assert_eq!((sysop.times, caller.times), (1, 3));
    assert_eq!((sysop.bits, caller.bits), (0x65, 0x65));
    for user in &file.users {
        let expected = if user.bits & imp_legacy::users::bits::ENCRYPTED == 0 {
            Password::Plain("lab".into())
        } else {
            Password::Md5(md5(b"lab"))
        };
        assert_eq!(user.password, expected);
    }
}

#[test]
fn authentic_index_matches_user_hashes() {
    let users = common::lab("USER.BBS");
    let index = read_user_index(&common::lab("USER.IDX"));
    assert_eq!(index.len(), 2);
    assert_eq!(check_user_index(&users, &index), Vec::<Diagnostic>::new());
}

#[test]
fn authentic_lastus_is_a_user_record() {
    let last = User::parse(&common::lab("LASTUS01.BBS")).unwrap();
    let users = read_user_file(&common::lab("USER.BBS")).users;
    assert!(users.iter().any(|u| u.name == last.name));
}

#[test]
fn authentic_squish_lastread_follows_the_user_slot() {
    let users = read_user_file(&common::lab("USER.BBS")).users;
    let muffin = read_squish_lastread(&common::lab("MSG/MUFFIN.SQL"));
    assert_eq!(muffin, [0, 2]);
    // The second caller read both MUFFIN messages; the sysop never opened the area.
    assert_eq!(lastread::entry(&muffin, users[1].lastread_ptr), 2);
    assert_eq!(lastread::entry(&muffin, users[0].lastread_ptr), 0);
    let private = read_squish_lastread(&common::lab("MSG/PRIVATE.SQL"));
    assert_eq!(lastread::entry(&private, users[1].lastread_ptr), 0);
}

#[test]
fn synthetic_sdm_lastread_uses_the_legacy_file_for_slot_zero() {
    assert_eq!(lastread::sdm_lastread_file(0), "LASTREAD");
    assert_eq!(lastread::sdm_lastread_file(3), "LASTREAD.BBS");
    let pointers = lastread::read_sdm_lastread(&common::synthetic("sdm/LASTREAD.BBS"));
    assert_eq!(pointers, [3, 2, 0, 5]);
    assert_eq!(lastread::entry(&pointers, 9), 0);
}
