//! Restore area-local FTN reply links from `MSGID` and `REPLY`.

use std::collections::{BTreeSet, HashMap, HashSet};

use max_config::squish::{AreaKind, SquishConfig};
use max_store::{Database, ftn_echoes, messages};

use crate::toss::{kludge_value, normalize_id};

/// Outcome of an area relink pass.
#[derive(Debug, Default)]
pub struct Report {
    /// Messages newly connected to their parents.
    pub linked: usize,
    /// Replies without a unique parent, or whose link would create a cycle.
    pub unresolved: usize,
}

/// Resolves missing reply links within the configured echomail and netmail areas.
///
/// # Errors
///
/// Returns a database error if an area cannot be read or updated.
pub fn relink(db: &Database, config: &SquishConfig) -> max_store::Result<Report> {
    let mut tags = BTreeSet::new();
    for area in &config.areas {
        if matches!(area.kind, AreaKind::Echo | AreaKind::Net) {
            tags.insert(
                area.message_area
                    .as_deref()
                    .unwrap_or(&area.tag)
                    .to_ascii_lowercase(),
            );
        }
    }
    if !config.areas.iter().any(|area| area.kind == AreaKind::Net) {
        tags.insert("netmail".to_owned());
    }
    tags.extend(
        db.read(|conn| ftn_echoes::list(conn, None))?
            .into_iter()
            .map(|echo| echo.area),
    );
    let mut report = Report::default();
    for tag in tags {
        let area = db.write(|tx| {
            let Some(area) = messages::area_by_tag(tx, &tag)? else {
                return Ok(Report::default());
            };
            let headers = messages::reply_headers(tx, area.id)?;
            let mut ids = HashMap::new();
            let mut parents = HashMap::new();
            for header in &headers {
                if let Some(id) = control_id(&header.kludges, "MSGID") {
                    ids.entry(id)
                        .and_modify(|uid| *uid = None)
                        .or_insert(Some(header.uid));
                }
                if let Some(parent) = header.parent {
                    parents.insert(header.uid, parent);
                }
            }
            let mut result = Report::default();
            for header in headers.into_iter().filter(|header| header.parent.is_none()) {
                let Some(reply) = control_id(&header.kludges, "REPLY") else {
                    continue;
                };
                let Some(&Some(parent)) = ids.get(&reply) else {
                    result.unresolved += 1;
                    continue;
                };
                if would_cycle(&parents, header.uid, parent) {
                    result.unresolved += 1;
                    continue;
                }
                messages::link_reply(tx, area.id, header.uid, parent)?;
                parents.insert(header.uid, parent);
                result.linked += 1;
            }
            Ok(result)
        })?;
        report.linked += area.linked;
        report.unresolved += area.unresolved;
    }
    Ok(report)
}

fn control_id(kludges: &str, key: &str) -> Option<String> {
    kludges
        .lines()
        .find_map(|line| kludge_value(line, key).filter(|value| !value.is_empty()))
        .map(normalize_id)
}

fn would_cycle(parents: &HashMap<u32, u32>, child: u32, mut parent: u32) -> bool {
    let mut visited = HashSet::from([child]);
    while visited.insert(parent) {
        let Some(&next) = parents.get(&parent) else {
            return false;
        };
        parent = next;
    }
    true
}
