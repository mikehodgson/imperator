//! S05: callers, statistics, sessions, bans, login failures, and the audit log.

use std::error::Error as StdError;
use std::net::IpAddr;

use jiff::civil::{DateTime, date};
use max_store::callers::{self, CallerData, CallerFlags, NodeStats, Session};
use max_store::password::PasswordHash;
use max_store::security::{self, AuditEntry, BanData};
use max_store::users::{self, User};
use max_store::{Database, Error};

type TestResult = Result<(), Box<dyn StdError>>;

fn open() -> Result<(tempfile::TempDir, Database), Box<dyn StdError>> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("max.db"))?;
    Ok((dir, db))
}

fn at(day: i8, hour: i8, minute: i8) -> DateTime {
    date(2026, 3, day).at(hour, minute, 0, 0)
}

#[expect(clippy::expect_used, reason = "only called with address literals")]
fn ip(text: &str) -> IpAddr {
    text.parse().expect("valid address literal")
}

#[test]
fn every_callinfo_flag_is_represented() {
    let all = [
        (CallerFlags::LOST_CARRIER, 0x0001),
        (CallerFlags::EJECTED, 0x0002),
        (CallerFlags::PAGED_AFTER_HOURS, 0x0004),
        (CallerFlags::DL_LIMIT, 0x0008),
        (CallerFlags::EXPIRED, 0x0010),
        (CallerFlags::TIME_LIMIT, 0x0020),
        (CallerFlags::NERD, 0x0040),
        (CallerFlags::BARRICADE_FAIL, 0x0080),
        (CallerFlags::LOGON, 0x8000),
    ];
    let mut union = CallerFlags::NONE;
    for (flag, bits) in all {
        assert_eq!(flag.bits(), bits);
        union |= flag;
    }
    assert_eq!(union.bits(), 0x80ff);
    assert!(union.contains(CallerFlags::NERD | CallerFlags::LOGON));
}

#[test]
fn caller_log_round_trips_and_finds_last_callers() -> TestResult {
    let (_dir, db) = open()?;
    let user = User::new("Caller One", PasswordHash::legacy_md5([0; 16]), at(1, 0, 0));
    let user_id = db.write(|tx| users::insert(tx, &user))?;

    let full = CallerData {
        user_id: Some(user_id),
        city: "Halifax, NS".into(),
        logoff_at: Some(at(2, 10, 45)),
        flags: CallerFlags::LOGON | CallerFlags::TIME_LIMIT | CallerFlags(0x0100),
        logon_priv: 30,
        logoff_priv: 100,
        logon_xkeys: 0x0000_0001,
        logoff_xkeys: 0x8000_0001,
        files_up: 2,
        files_down: 70_000,
        kb_up: 512,
        kb_down: 100_000,
        calls: 123,
        msgs_read: 45,
        msgs_posted: 6,
        paged: 1,
        minutes_added: -15,
        remote_addr: Some("203.0.113.7:51234".into()),
        transport: Some("ssh".into()),
        ..CallerData::new("Caller One", 1, at(2, 10, 0))
    };
    let id = db.write(|tx| {
        callers::record(tx, &CallerData::new("Early", 2, at(1, 9, 0)))?;
        let id = callers::record(tx, &full)?;
        callers::record(tx, &CallerData::new("Node Two", 2, at(2, 11, 0)))?;
        callers::record(tx, &CallerData::new("Old", 1, at(1, 8, 0)))?;
        Ok(id)
    })?;

    let last_one = db
        .read(|c| callers::last_caller(c, Some(1)))?
        .ok_or("none")?;
    assert_eq!((last_one.id, &last_one.data), (id, &full));
    let global = db.read(|c| callers::last_caller(c, None))?.ok_or("none")?;
    assert_eq!(global.data.name, "Node Two");
    assert!(db.read(|c| callers::last_caller(c, Some(9)))?.is_none());

    let names: Vec<String> = db
        .read(|c| callers::recent(c, None, 3))?
        .into_iter()
        .map(|caller| caller.data.name)
        .collect();
    assert_eq!(names, ["Node Two", "Caller One", "Early"]);
    assert_eq!(db.read(|c| callers::for_user(c, user_id, 10))?.len(), 1);

    assert_eq!(db.write(|tx| callers::prune(tx, at(2, 0, 0)))?, 2);
    db.write(|tx| {
        tx.execute("DELETE FROM users WHERE id = ?1", [user_id])?;
        Ok(())
    })?;
    let orphan = db
        .read(|c| callers::last_caller(c, Some(1)))?
        .ok_or("none")?;
    assert_eq!(orphan.data.user_id, None);
    Ok(())
}

#[test]
fn node_and_system_statistics() -> TestResult {
    let (_dir, db) = open()?;
    let imported = NodeStats {
        num_callers: 1000,
        quote_pos: 77,
        msgs_written: 50,
        online_since: Some(at(1, 0, 0)),
        total_dl: 300,
        total_ul: 20,
        today_callers: 4,
        today: Some(date(2026, 3, 1)),
        last_user: "Imported".into(),
    };
    db.write(|tx| callers::set_node_stats(tx, 1, &imported))?;
    assert_eq!(db.read(|c| callers::node_stats(c, 1))?, imported);
    assert_eq!(
        db.read(|c| callers::node_stats(c, 5))?,
        NodeStats::default()
    );
    let system = db.read(|c| callers::system_stats(c, date(2026, 3, 1)))?;
    assert_eq!(system.last_user, "Imported");

    let same_day = db.write(|tx| callers::count_call(tx, 1, "Alice", at(1, 12, 0)))?;
    assert_eq!((same_day.num_callers, same_day.today_callers), (1001, 5));
    let next_day = db.write(|tx| callers::count_call(tx, 1, "Bob", at(2, 0, 5)))?;
    assert_eq!((next_day.num_callers, next_day.today_callers), (1002, 1));
    assert_eq!(next_day.last_user, "Bob");
    assert_eq!(next_day.online_since, Some(at(1, 0, 0)));

    let fresh = db.write(|tx| callers::count_call(tx, 2, "Carol", at(2, 1, 0)))?;
    assert_eq!(fresh.online_since, Some(at(2, 1, 0)));
    db.write(|tx| callers::add_activity(tx, 2, 3, 4, 5))?;
    db.write(|tx| callers::count_call(tx, 3, "Dave", at(1, 23, 0)).map(drop))?;

    let system = db.read(|c| callers::system_stats(c, date(2026, 3, 2)))?;
    assert_eq!(system.num_callers, 1002 + 1 + 1);
    assert_eq!(system.msgs_written, 53);
    assert_eq!((system.total_dl, system.total_ul), (304, 25));
    assert_eq!(system.today_callers, 2, "node 3's count is for yesterday");
    assert_eq!(system.online_since, Some(at(1, 0, 0)));
    assert_eq!(system.quote_pos, 77);

    db.write(|tx| callers::record(tx, &CallerData::new("Logged", 2, at(2, 2, 0))).map(drop))?;
    let system = db.read(|c| callers::system_stats(c, date(2026, 3, 2)))?;
    assert_eq!(system.last_user, "Logged");
    Ok(())
}

#[test]
fn sessions_track_who_is_online() -> TestResult {
    let (_dir, db) = open()?;
    let session = |node, name: &str| Session {
        node,
        user_id: None,
        name: name.into(),
        started_at: at(1, 12, 0),
        remote_addr: Some("[2001:db8::1]:2222".into()),
        transport: Some("telnet".into()),
        activity: String::new(),
    };
    db.write(|tx| {
        callers::begin_session(tx, &session(2, "stale"))?;
        callers::begin_session(tx, &session(2, ""))?;
        callers::begin_session(tx, &session(1, ""))?;
        callers::set_session_user(tx, 2, None, "Mike")?;
        callers::set_activity(tx, 2, "Reading messages")
    })?;
    let online = db.read(callers::online)?;
    assert_eq!(online.len(), 2);
    assert_eq!(online[0].node, 1);
    assert_eq!(
        (online[1].name.as_str(), online[1].activity.as_str()),
        ("Mike", "Reading messages")
    );

    assert!(db.write(|tx| callers::end_session(tx, 2))?);
    assert!(!db.write(|tx| callers::end_session(tx, 2))?);
    assert!(matches!(
        db.write(|tx| callers::set_activity(tx, 2, "x")),
        Err(Error::NotFound(_))
    ));
    assert_eq!(db.read(callers::online)?.len(), 1);
    Ok(())
}

#[test]
fn bans_match_addresses_and_networks_until_they_expire() -> TestResult {
    let (_dir, db) = open()?;
    let now = at(10, 12, 0);
    let mut network = BanData::address(ip("198.51.100.77"), now);
    network.prefix_len = 24;
    network.reason = "abuse".into();
    network.created_by = "Sysop".into();
    let mut single = BanData::address(ip("198.51.100.5"), now);
    single.expires_at = Some(at(10, 13, 0));
    single.created_by = "auto".into();
    let v6 = BanData {
        prefix_len: 32,
        ..BanData::address(ip("2001:db8:1234::1"), now)
    };
    let (net_id, single_id) = db.write(|tx| {
        let net_id = security::add_ban(tx, &network)?;
        let single_id = security::add_ban(tx, &single)?;
        security::add_ban(tx, &v6)?;
        Ok((net_id, single_id))
    })?;

    let stored = db.read(|c| security::active_bans(c, now))?;
    let net = stored
        .iter()
        .find(|ban| ban.id == net_id)
        .ok_or("missing")?;
    assert_eq!(net.data.network, ip("198.51.100.0"), "host bits cleared");

    let hit = db
        .read(|c| security::ban_for(c, ip("198.51.100.5"), now))?
        .ok_or("none")?;
    assert_eq!(hit.id, single_id, "the most specific ban wins");
    let hit = db.read(|c| security::ban_for(c, ip("::ffff:198.51.100.200"), now))?;
    assert_eq!(
        hit.map(|ban| ban.id),
        Some(net_id),
        "IPv4-mapped addresses match"
    );
    assert!(
        db.read(|c| security::ban_for(c, ip("198.51.101.1"), now))?
            .is_none()
    );
    assert!(
        db.read(|c| security::ban_for(c, ip("2001:db8:ffff::9"), now))?
            .is_some()
    );
    assert!(
        db.read(|c| security::ban_for(c, ip("2001:db9::1"), now))?
            .is_none()
    );

    let later = at(10, 14, 0);
    let hit = db.read(|c| security::ban_for(c, ip("198.51.100.5"), later))?;
    assert_eq!(hit.map(|ban| ban.id), Some(net_id), "the short ban expired");
    assert_eq!(db.write(|tx| security::prune_expired_bans(tx, later))?, 1);

    let replaced = db.write(|tx| {
        security::add_ban(
            tx,
            &BanData {
                reason: "updated".into(),
                ..network.clone()
            },
        )
    })?;
    assert_eq!(replaced, net_id);
    assert_eq!(db.read(|c| security::active_bans(c, later))?.len(), 2);
    assert!(db.write(|tx| security::remove_ban(tx, net_id))?);

    let mut too_long = BanData::address(ip("10.0.0.1"), now);
    too_long.prefix_len = 33;
    assert!(matches!(
        db.write(|tx| security::add_ban(tx, &too_long)),
        Err(Error::Invalid { .. })
    ));
    Ok(())
}

#[test]
fn login_failures_count_within_a_window() -> TestResult {
    let (_dir, db) = open()?;
    let addr = ip("192.0.2.9");
    db.write(|tx| {
        for minute in [0, 5, 10, 11, 12] {
            security::record_login_failure(tx, addr, at(1, 12, minute), Some("guess"))?;
        }
        security::record_login_failure(tx, ip("192.0.2.10"), at(1, 12, 12), None)?;
        Ok(())
    })?;
    assert_eq!(
        db.read(|c| security::login_failures_since(c, addr, at(1, 12, 10)))?,
        3
    );
    assert_eq!(
        db.read(|c| security::login_failures_since(c, ip("::ffff:192.0.2.9"), at(1, 12, 0)))?,
        5
    );
    assert_eq!(
        db.write(|tx| security::prune_login_failures(tx, at(1, 12, 10)))?,
        2
    );
    db.write(|tx| security::clear_login_failures(tx, addr))?;
    assert_eq!(
        db.read(|c| security::login_failures_since(c, addr, at(1, 0, 0)))?,
        0
    );
    assert_eq!(
        db.read(|c| security::login_failures_since(c, ip("192.0.2.10"), at(1, 0, 0)))?,
        1
    );
    Ok(())
}

#[test]
fn audit_log_lists_newest_first() -> TestResult {
    let (_dir, db) = open()?;
    let entry = |minute, action: &str| AuditEntry {
        at: at(1, 12, minute),
        actor: "Sysop".into(),
        action: action.into(),
        target: "user:42".into(),
        detail: "via WFC".into(),
    };
    db.write(|tx| {
        security::audit(tx, &entry(0, "user.edit"))?;
        security::audit(tx, &entry(5, "user.delete"))?;
        security::audit(tx, &entry(9, "ban.add"))
    })?;
    let all = db.read(|c| security::audit_entries(c, None, 10))?;
    let actions: Vec<&str> = all.iter().map(|(_, e)| e.action.as_str()).collect();
    assert_eq!(actions, ["ban.add", "user.delete", "user.edit"]);
    assert_eq!(all[2].1, entry(0, "user.edit"));
    assert_eq!(
        db.read(|c| security::audit_entries(c, Some(at(1, 12, 5)), 10))?
            .len(),
        2
    );
    assert_eq!(db.read(|c| security::audit_entries(c, None, 1))?.len(), 1);
    Ok(())
}
