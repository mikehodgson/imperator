//! Importing CALLERS.BBS, BBSTATnn.BBS, and LASTUSnn.BBS.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use imp_import::Step;
use imp_store::callers::{self, CallerFlags};
use imp_store::users;

#[test]
fn imports_the_lab_caller_log_and_statistics() {
    let (_temp, system) = common::lab_system();
    let (report, db, _out) = common::import(&system);

    assert_eq!(
        (
            report.callers.read,
            report.callers.imported,
            report.callers.skipped
        ),
        (4, 4, 0)
    );
    let calls = db.read(|c| callers::recent(c, None, 10)).unwrap();
    assert_eq!(calls.len(), 4);
    let cora = db
        .read(|c| users::find_by_name(c, "Cora Bradley"))
        .unwrap()
        .unwrap();
    let newest = &calls[0].data;
    assert_eq!(newest.name, "Cora Bradley");
    assert_eq!(newest.user_id, Some(cora.id));
    assert_eq!(newest.node, 1);
    assert!(newest.flags.contains(CallerFlags::LOGON));
    assert_eq!((newest.calls, newest.msgs_posted), (3, 2));
    assert!(newest.logoff_at.is_some());
    let posted: u32 = calls.iter().map(|c| c.data.msgs_posted).sum();

    assert_eq!(report.nodes.len(), 1);
    let node = &report.nodes[0];
    assert_eq!((node.node, node.num_callers), (1, 4));
    assert_eq!(node.msgs_written, posted);
    assert_eq!(node.last_user.as_deref(), Some("Cora Bradley"));
    let stats = db.read(|c| callers::node_stats(c, 1)).unwrap();
    assert_eq!((stats.num_callers, stats.msgs_written), (4, 5));
    assert_eq!(
        (stats.today_callers, stats.last_user.as_str()),
        (4, "Cora Bradley")
    );
    assert!(stats.online_since.is_some() && stats.today.is_some());
    assert!(
        report.warnings.iter().all(|w| w.step != Step::Callers),
        "{:?}",
        report.warnings
    );
}

#[test]
fn imports_synthetic_statistics_and_skips_damaged_files() {
    let (_temp, system) = common::lab_system();
    let synthetic = common::fixtures().join("synthetic/callers");
    fs::remove_file(system.join("BBSTAT01.BBS")).unwrap();
    fs::remove_file(system.join("LASTUS01.BBS")).unwrap();
    for name in [
        "CALLERS.BBS",
        "bbstat01.bbs",
        "bbstat0a.bbs",
        "lastus01.bbs",
    ] {
        fs::copy(synthetic.join(name), system.join(name)).unwrap();
    }
    let (report, db, _out) = common::import(&system);

    assert_eq!((report.callers.read, report.callers.imported), (3, 3));
    let calls = db.read(|c| callers::recent(c, None, 10)).unwrap();
    assert!(calls.iter().all(|c| c.data.user_id.is_none()));
    let jurgen = calls
        .iter()
        .find(|c| c.data.name == "J\u{fc}rgen M\u{fc}ller")
        .unwrap();
    assert_eq!(jurgen.data.city, "K\u{f6}ln");
    assert!(jurgen.data.flags.contains(CallerFlags::BARRICADE_FAIL));
    assert_eq!(jurgen.data.minutes_added, -5);

    assert_eq!(report.nodes.len(), 1);
    let node = &report.nodes[0];
    assert_eq!(
        (node.node, node.num_callers, node.msgs_written),
        (1, 4242, 99)
    );
    assert_eq!((node.total_dl, node.total_ul), (5000, 700));
    assert_eq!(node.last_user.as_deref(), Some("Alice Example"));
    let stats = db.read(|c| callers::node_stats(c, 1)).unwrap();
    assert_eq!(stats.quote_pos, 1337);
    assert_eq!(
        stats.online_since.unwrap().to_string(),
        "2001-01-05T19:03:22"
    );
    assert!(
        report
            .skipped
            .iter()
            .any(|s| s.step == Step::Callers && s.item.ends_with("bbstat0a.bbs")),
        "{:?}",
        report.skipped
    );
    assert_eq!(
        db.read(|c| callers::node_stats(c, 10)).unwrap().num_callers,
        0
    );
}

#[test]
fn warns_when_the_last_user_file_disagrees() {
    let (_temp, system) = common::lab_system();
    fs::copy(
        common::fixtures().join("synthetic/callers/lastus01.bbs"),
        system.join("LASTUS01.BBS"),
    )
    .unwrap();
    let (report, _db, _out) = common::import(&system);

    assert_eq!(report.nodes[0].last_user.as_deref(), Some("Alice Example"));
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.step == Step::Callers && w.message.contains("Cora Bradley")),
        "{:?}",
        report.warnings
    );
}

#[test]
fn a_missing_caller_log_is_reported() {
    let (_temp, system) = common::lab_system();
    fs::remove_file(system.join("CALLERS.BBS")).unwrap();
    let (report, db, _out) = common::import(&system);

    assert_eq!(report.callers.read, 0);
    assert_eq!(db.read(|c| callers::recent(c, None, 10)).unwrap().len(), 0);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.step == Step::Callers && w.message.contains("does not exist"))
    );
    assert_eq!(report.nodes.len(), 1);
}
