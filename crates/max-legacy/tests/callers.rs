//! Caller log and node statistics against synthetic and authentic fixtures (M2-E02-S05).

#![allow(clippy::unwrap_used)]

mod common;

use max_legacy::callers::{
    Bbstat, bbstat_file_name, call_flags, lastus_file_name, read_callers, read_last_user,
};
use max_legacy::users::read_user_file;
use max_legacy::{Diagnostic, LegacyError};

#[test]
fn synthetic_caller_log() {
    let log = read_callers(&common::synthetic("callers/CALLERS.BBS"));
    assert_eq!(log.diagnostics, Vec::<Diagnostic>::new());
    assert_eq!(log.calls.len(), 3);
    let first = &log.calls[0];
    assert_eq!(first.name, "Sysop Mike");
    assert_eq!(first.flags, call_flags::LOGGED_ON);
    assert_eq!(common::stamp(first.login), "2002-03-09 20:00:00");
    assert_eq!(common::stamp(first.logoff), "2002-03-09 20:45:10");
    assert_eq!(
        (first.logon_xkeys, first.kb_down, first.calls),
        (0x101, 400, 412)
    );
    assert_eq!(
        log.calls[1].flags,
        call_flags::LOGGED_ON | call_flags::LOST_CARRIER
    );
    let third = &log.calls[2];
    assert_eq!(third.name, "J\u{fc}rgen M\u{fc}ller");
    assert_eq!(third.city, "K\u{f6}ln");
    assert_eq!((third.flags, third.added), (call_flags::BARRICADE, -5));
}

#[test]
fn truncated_caller_log_keeps_whole_records() {
    let data = common::synthetic("callers/CALLERS.BBS");
    let log = read_callers(&data[..300]);
    assert_eq!(log.calls.len(), 2);
    assert_eq!(log.diagnostics.len(), 1);
    assert_eq!(log.diagnostics[0].offset, Some(256));
}

#[test]
fn synthetic_node_statistics() {
    assert_eq!(bbstat_file_name(10), "bbstat0a.bbs");
    let stats = Bbstat::parse(&common::synthetic("callers/bbstat01.bbs")).unwrap();
    assert_eq!(
        (
            stats.version,
            stats.num_callers,
            stats.quote_pos,
            stats.msgs_written
        ),
        (1, 4242, 1337, 99)
    );
    assert_eq!(
        (stats.online_date, stats.total_dl, stats.total_ul),
        (978_721_402, 5000, 700)
    );
    assert_eq!(stats.today_callers, 3);
    assert_eq!(common::stamp(stats.date), "2002-03-09 00:00:00");
    assert_eq!(stats.last_user, "Alice Example");
    assert!(matches!(
        Bbstat::parse(&common::synthetic(&format!(
            "callers/{}",
            bbstat_file_name(10)
        ))),
        Err(LegacyError::Truncated { .. })
    ));
}

#[test]
fn synthetic_last_user_is_a_user_record() {
    let users = read_user_file(&common::synthetic("users/USER.BBS"));
    let path = format!("callers/{}", lastus_file_name(1));
    assert_eq!(
        read_last_user(&common::synthetic(&path)).unwrap(),
        users.users[1]
    );
}

#[test]
fn authentic_logs_agree_with_each_other() {
    let log = read_callers(&common::lab("CALLERS.BBS"));
    assert_eq!(log.diagnostics, Vec::<Diagnostic>::new());
    assert_eq!(log.calls.len(), 3);
    for call in &log.calls {
        assert_eq!(call.task, 1);
        assert_ne!(call.flags & call_flags::LOGGED_ON, 0);
        assert!(
            common::stamp(call.logoff) >= common::stamp(call.login),
            "{call:?}"
        );
    }

    let stats = Bbstat::parse(&common::lab("BBSTAT01.BBS")).unwrap();
    assert_eq!(stats.version, 1);
    let posted: u32 = log.calls.iter().map(|c| u32::from(c.posted)).sum();
    assert_eq!(stats.msgs_written, posted);
    assert_eq!(stats.last_user, log.calls[2].name);

    let users = read_user_file(&common::lab("USER.BBS"));
    let last = read_last_user(&common::lab("LASTUS01.BBS")).unwrap();
    assert!(users.users.iter().any(|u| u.name == last.name));
    assert_eq!(last.name, log.calls[2].name);
}
