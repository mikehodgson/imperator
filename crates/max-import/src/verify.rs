//! The post-import invariant check: the database agrees with the report, every link points at
//! something that exists, and SQLite's own integrity and foreign-key checks pass.

use anyhow::Result;
use max_store::Database;
use max_store::rusqlite::Connection;

use crate::Importer;
use crate::report::Report;

pub(crate) fn import(imp: &mut Importer<'_>) -> Result<()> {
    imp.report.invariant_failures = check(imp.db, imp.report)?;
    Ok(())
}

/// Every invariant `db` violates, compared with what `report` says was imported.
pub(crate) fn check(db: &Database, report: &Report) -> Result<Vec<String>> {
    Ok(db.read(|conn| Ok(check_conn(conn, report)?))?)
}

fn check_conn(conn: &Connection, report: &Report) -> max_store::rusqlite::Result<Vec<String>> {
    let mut failures = Vec::new();
    let mut expect = |what: String, actual: i64, expected: usize| {
        if usize::try_from(actual).ok() != Some(expected) {
            failures.push(format!(
                "{what}: database has {actual}, report says {expected}"
            ));
        }
    };

    expect(
        "users".into(),
        count(conn, "SELECT count(*) FROM users", [])?,
        report.users.imported,
    );
    expect(
        "message areas".into(),
        count(conn, "SELECT count(*) FROM msg_areas", [])?,
        report.message_areas.len(),
    );
    for area in &report.message_areas {
        expect(
            format!("messages in {}", area.tag),
            count(
                conn,
                "SELECT count(*) FROM messages m JOIN msg_areas a ON a.id = m.area_id
                 WHERE a.tag = ?1",
                [&area.tag],
            )?,
            area.imported_messages,
        );
    }
    expect(
        "file areas".into(),
        count(conn, "SELECT count(*) FROM file_areas", [])?,
        report.file_areas.len(),
    );
    for area in &report.file_areas {
        expect(
            format!("listing entries in {}", area.tag),
            count(
                conn,
                "SELECT count(*) FROM files f JOIN file_areas a ON a.id = f.area_id
                 WHERE a.tag = ?1",
                [&area.tag],
            )?,
            area.imported_files + area.comments,
        );
    }
    expect(
        "calls".into(),
        count(conn, "SELECT count(*) FROM callers", [])?,
        report.callers.imported,
    );
    expect(
        "node statistics".into(),
        count(conn, "SELECT count(*) FROM node_stats", [])?,
        report.nodes.len(),
    );

    for (what, sql) in LINK_CHECKS {
        let bad = count(conn, sql, [])?;
        if bad != 0 {
            failures.push(format!("{bad} {what}"));
        }
    }

    let integrity: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        failures.push(format!("SQLite integrity check: {integrity}"));
    }
    let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
    let orphans = stmt.query_map([], |r| {
        Ok(format!(
            "row {} of {} references a missing {} row",
            r.get::<_, i64>(1)?,
            r.get::<_, String>(0)?,
            r.get::<_, String>(2)?
        ))
    })?;
    for orphan in orphans {
        failures.push(orphan?);
    }
    Ok(failures)
}

/// Counts of rows that break a link invariant; each must be zero.
const LINK_CHECKS: &[(&str, &str)] = &[
    (
        "message(s) with a uid at or above the area's next uid",
        "SELECT count(*) FROM messages m JOIN msg_areas a ON a.id = m.area_id
         WHERE m.uid >= a.next_uid",
    ),
    (
        "message(s) replying to a uid the area has not issued",
        "SELECT count(*) FROM messages m JOIN msg_areas a ON a.id = m.area_id
         WHERE m.reply_to_uid >= a.next_uid",
    ),
    (
        "reply link(s) to a uid the area has not issued",
        "SELECT count(*) FROM message_replies r JOIN messages m ON m.id = r.message_id
         JOIN msg_areas a ON a.id = m.area_id WHERE r.reply_uid >= a.next_uid",
    ),
    (
        "area(s) with a high-water mark above the last issued uid",
        "SELECT count(*) FROM msg_areas WHERE high_water_uid >= next_uid",
    ),
    (
        "last-read pointer(s) past the area's last issued uid",
        "SELECT count(*) FROM last_read l JOIN msg_areas a ON a.id = l.area_id
         WHERE l.last_read_uid >= a.next_uid OR l.high_read_uid >= a.next_uid",
    ),
    (
        "message area(s) with duplicate message numbers",
        "SELECT count(*) FROM (SELECT 1 FROM messages GROUP BY area_id, number
         HAVING count(*) > 1)",
    ),
];

fn count(
    conn: &Connection,
    sql: &str,
    params: impl max_store::rusqlite::Params,
) -> max_store::rusqlite::Result<i64> {
    conn.query_row(sql, params, |r| r.get(0))
}
