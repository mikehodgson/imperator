//! Callers and statistics: `CALLERS.BBS` into `callers`, `BBSTATnn.BBS` into `node_stats`, and
//! `LASTUSnn.BBS` cross-checked against the statistics.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use max_config::SystemFile;
use max_legacy::callers::{self as v3, Bbstat, CallRecord};
use max_store::callers::{self, CallerData, CallerFlags, NodeStats};
use max_store::rusqlite::Connection;
use max_store::users::{self, UserId};

use crate::Importer;
use crate::report::{NodeReport, Step};

pub(crate) fn import(imp: &mut Importer<'_>) -> Result<()> {
    import_log(imp)?;
    import_stats(imp)
}

/// Imports the caller log named by `File Callers`.
fn import_log(imp: &mut Importer<'_>) -> Result<()> {
    let Some(name) = imp.system.system_file(SystemFile::Callers, ".BBS") else {
        return Ok(());
    };
    let path = match imp.system.resolve(&name) {
        Ok(path) if path.is_file() => path,
        _ => {
            imp.report
                .warn(Step::Callers, name, "the caller log does not exist");
            return Ok(());
        }
    };
    let item = path.display().to_string();
    let log = v3::read_callers(&fs::read(&path)?);
    imp.report.callers.read = log.calls.len();
    for d in &log.diagnostics {
        imp.report.callers.skipped += 1;
        imp.report.skip(Step::Callers, &item, d.to_string());
    }

    let mut calls = Vec::with_capacity(log.calls.len());
    for (record, call) in log.calls.iter().enumerate() {
        if let Some(data) = convert(call) {
            calls.push(data);
        } else {
            imp.report.callers.skipped += 1;
            imp.report.skip(
                Step::Callers,
                format!("call #{record} `{}`", call.name),
                "the logon time is not a valid date",
            );
        }
    }
    let total = calls.len();
    imp.db.write(|tx| {
        let mut ids: HashMap<String, Option<UserId>> = HashMap::new();
        for call in &mut calls {
            let key = call.name.to_lowercase();
            if !ids.contains_key(&key) {
                ids.insert(key.clone(), user_id(tx, &call.name)?);
            }
            call.user_id = ids[&key];
            callers::record(tx, call)?;
        }
        Ok(())
    })?;
    imp.report.callers.imported = total;
    (imp.progress)(crate::Progress::Items {
        name: "callers",
        done: total,
        total,
    });
    Ok(())
}

/// The live user a call belongs to: matched by name or alias, `None` if deleted or unknown.
fn user_id(conn: &Connection, name: &str) -> max_store::Result<Option<UserId>> {
    Ok(users::find_by_login(conn, name)?
        .filter(|u| !u.is_deleted())
        .map(|u| u.id))
}

fn convert(call: &CallRecord) -> Option<CallerData> {
    let mut data = CallerData::new(&call.name, call.task, call.login.to_datetime()?);
    data.city.clone_from(&call.city);
    data.logoff_at = call.logoff.to_datetime();
    data.flags = CallerFlags(call.flags);
    data.logon_priv = call.logon_priv;
    data.logoff_priv = call.logoff_priv;
    data.logon_xkeys = call.logon_xkeys;
    data.logoff_xkeys = call.logoff_xkeys;
    data.files_up = call.files_up.into();
    data.files_down = call.files_down.into();
    data.kb_up = call.kb_up.into();
    data.kb_down = call.kb_down.into();
    data.calls = call.calls.into();
    data.msgs_read = call.read.into();
    data.msgs_posted = call.posted.into();
    data.paged = call.paged.into();
    data.minutes_added = call.added.into();
    Some(data)
}

/// Imports every `BBSTATnn.BBS` in the system directory and checks the matching last-user file.
fn import_stats(imp: &mut Importer<'_>) -> Result<()> {
    let dir = imp
        .system
        .entry
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf();
    let files = node_files(&dir, "bbstat");
    let task = imp.system.task();
    if !files.is_empty() && !files.contains_key(&task) {
        imp.report.warn(
            Step::Callers,
            v3::bbstat_file_name(task),
            format!("no statistics for node {task} (`Task` in max.ctl)"),
        );
    }
    let last_users = node_files(&dir, "lastus");
    for (node, path) in files {
        let item = path.display().to_string();
        let stats = match Bbstat::parse(&fs::read(&path)?) {
            Ok(stats) => stats,
            Err(e) => {
                imp.report.skip(Step::Callers, item, e.to_string());
                continue;
            }
        };
        let mut lastus = last_users.get(&node).cloned();
        if lastus.is_none() && node == task {
            lastus = crate::find_in(&dir, "LASTUSER.BBS");
        }
        let last_user = lastus.and_then(|p| read_last_user(imp, &p, &stats.last_user));
        let converted = node_stats(&stats);
        imp.db
            .write(|tx| callers::set_node_stats(tx, node.into(), &converted))?;
        imp.report.nodes.push(NodeReport {
            node: node.into(),
            num_callers: stats.num_callers,
            msgs_written: stats.msgs_written,
            total_dl: stats.total_dl,
            total_ul: stats.total_ul,
            last_user,
        });
    }
    Ok(())
}

/// The name in a last-user file, warning when it disagrees with the statistics.
fn read_last_user(imp: &mut Importer<'_>, path: &Path, expected: &str) -> Option<String> {
    let item = path.display().to_string();
    match fs::read(path).map(|data| v3::read_last_user(&data)) {
        Ok(Ok(user)) => {
            if !expected.is_empty() && !user.name.eq_ignore_ascii_case(expected) {
                imp.report.warn(
                    Step::Callers,
                    item,
                    format!(
                        "names `{}` but the statistics name `{expected}`; the caller log is \
                         used for the last caller",
                        user.name
                    ),
                );
            }
            Some(user.name)
        }
        Ok(Err(e)) => {
            imp.report.warn(Step::Callers, item, e.to_string());
            None
        }
        Err(e) => {
            imp.report.warn(Step::Callers, item, e.to_string());
            None
        }
    }
}

fn node_stats(stats: &Bbstat) -> NodeStats {
    NodeStats {
        num_callers: stats.num_callers,
        quote_pos: stats.quote_pos,
        msgs_written: stats.msgs_written,
        online_since: (stats.online_date > 0)
            .then(|| jiff::Timestamp::from_second(stats.online_date.into()).ok())
            .flatten()
            .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::UTC).datetime()),
        total_dl: stats.total_dl,
        total_ul: stats.total_ul,
        today_callers: u32::try_from(stats.today_callers).unwrap_or(0),
        today: stats.date.to_datetime().map(jiff::civil::DateTime::date),
        last_user: stats.last_user.clone(),
    }
}

/// Files in `dir` named `<prefix><nn>.bbs` (any case) with `<nn>` a two-digit hex node.
fn node_files(dir: &Path, prefix: &str) -> BTreeMap<u8, PathBuf> {
    let mut out = BTreeMap::new();
    let Ok(listing) = fs::read_dir(dir) else {
        return out;
    };
    for entry in listing.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let node = name
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(".bbs"))
            .filter(|hex| hex.len() == 2)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(node) = node {
            out.insert(node, entry.path());
        }
    }
    out
}
