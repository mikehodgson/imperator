//! Cached uplink echo lists and the outcomes of outbound AreaFix requests.

use imp_core::ftn_address::FtnAddress;
use rusqlite::{Connection, Transaction, params};

use crate::{Error, Result};

/// One cached list and its latest refresh state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EchoList {
    /// Upstream that supplied the list.
    pub address: FtnAddress,
    /// Area tags returned by that upstream.
    pub tags: Vec<String>,
    /// Unix timestamp of the last successful response.
    pub refreshed_at: Option<i64>,
    /// State of the most recent request.
    pub request_state: RequestState,
    /// Unix timestamp when the current request was queued.
    pub request_started_at: Option<i64>,
    /// Safe, non-secret failure description.
    pub last_error: Option<String>,
}

/// Lifecycle of a queued AreaFix request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestState {
    /// No request has been made.
    Unrequested,
    /// Queued and awaiting an uplink reply.
    Pending,
    /// A reply was received.
    Ready,
    /// The last request failed; any older cache remains available.
    Failed,
}

impl RequestState {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "unrequested" => Ok(Self::Unrequested),
            "pending" => Ok(Self::Pending),
            "ready" => Ok(Self::Ready),
            "failed" => Ok(Self::Failed),
            _ => Err(Error::Invalid {
                field: "AreaFix request state",
                reason: "invalid stored request state".into(),
            }),
        }
    }
}

/// One subscription request awaiting a remote result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Stable row identifier.
    pub id: i64,
    /// Upstream that received the request.
    pub address: FtnAddress,
    /// Affected echo tag, if this is a subscription change.
    pub tag: Option<String>,
    /// Request kind: `list`, `subscribe`, or `unsubscribe`.
    pub action: String,
    /// Message queued for delivery.
    pub message_id: i64,
    /// Queue time as Unix seconds.
    pub created_at: i64,
    /// Lifecycle: pending, confirmed, rejected, failed, or timeout.
    pub state: String,
    /// Non-secret outcome detail.
    pub outcome: Option<String>,
}

/// Starts a refresh without replacing a usable cached list.
///
/// # Errors
/// Returns database errors.
pub fn begin_list(conn: &Connection, address: &FtnAddress) -> Result<()> {
    conn.execute(
        "INSERT INTO ftn_areafix_lists (address, request_state, request_started_at)
         VALUES (?1, 'pending', unixepoch())
         ON CONFLICT(address) DO UPDATE SET request_state = 'pending',
         request_started_at = unixepoch(), last_error = NULL",
        [address.to_string()],
    )?;
    Ok(())
}

/// Reads all cached lists in stable upstream order.
///
/// # Errors
/// Returns database errors and rejects invalid stored values.
pub fn lists(conn: &Connection) -> Result<Vec<EchoList>> {
    let mut statement = conn.prepare_cached(
        "SELECT address, tags, refreshed_at, request_state, request_started_at, last_error
         FROM ftn_areafix_lists ORDER BY address",
    )?;
    statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?
        .map(|row| {
            let (address, tags, refreshed_at, state, request_started_at, last_error) = row?;
            Ok(EchoList {
                address: address.parse().map_err(|_| Error::Invalid {
                    field: "FTN address",
                    reason: "invalid stored AreaFix uplink address".into(),
                })?,
                tags: decode_tags(&tags)?,
                refreshed_at,
                request_state: RequestState::parse(&state)?,
                request_started_at,
                last_error,
            })
        })
        .collect()
}

/// Returns whether an uplink currently has a usable cache.
///
/// # Errors
/// Returns database errors.
pub fn has_cache(conn: &Connection, address: &FtnAddress) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ftn_areafix_lists
         WHERE address = ?1 AND refreshed_at IS NOT NULL)",
        [address.to_string()],
        |row| row.get(0),
    )?)
}

/// Records a successful list reply while preserving tags as separate tokens.
///
/// # Errors
/// Returns database errors or rejects malformed tags.
pub fn complete_list(tx: &Transaction<'_>, address: &FtnAddress, tags: &[String]) -> Result<bool> {
    let tags = encode_tags(tags)?;
    Ok(tx.execute(
        "UPDATE ftn_areafix_lists SET tags = ?2, refreshed_at = unixepoch(),
         request_state = 'ready', request_started_at = NULL, last_error = NULL
         WHERE address = ?1 AND request_state = 'pending'",
        params![address.to_string(), tags],
    )? == 1)
}

/// Records a failed refresh while retaining the last successful list.
///
/// # Errors
/// Returns database errors.
pub fn fail_list(conn: &Connection, address: &FtnAddress, error: &str) -> Result<bool> {
    let safe_error = match error {
        "timeout" => "Timed out waiting for the uplink.",
        "delivery" => "Request delivery failed.",
        "parse" => "The uplink reply could not be parsed.",
        _ => "The request failed.",
    };
    Ok(conn.execute(
        "UPDATE ftn_areafix_lists SET request_state = 'failed',
         request_started_at = NULL, last_error = ?2
         WHERE address = ?1 AND request_state = 'pending'",
        params![address.to_string(), safe_error],
    )? == 1)
}

/// Persists a queued remote subscription change.
///
/// # Errors
/// Returns database errors.
pub fn record_request(
    tx: &Transaction<'_>,
    address: &FtnAddress,
    tag: Option<&str>,
    action: &str,
    message_id: i64,
) -> Result<i64> {
    if !matches!(action, "list" | "subscribe" | "unsubscribe") {
        return Err(Error::Invalid {
            field: "AreaFix request",
            reason: "invalid action".into(),
        });
    }
    tx.execute(
        "INSERT INTO ftn_areafix_requests (address, tag, action, message_id)
         VALUES (?1, ?2, ?3, ?4)",
        params![address.to_string(), tag, action, message_id],
    )?;
    Ok(tx.last_insert_rowid())
}

/// Reads requests awaiting an uplink reply in queue order.
///
/// # Errors
/// Returns database errors and rejects invalid stored addresses.
pub fn pending_requests(conn: &Connection, address: &FtnAddress) -> Result<Vec<Request>> {
    let mut statement = conn.prepare_cached(
        "SELECT id, address, tag, action, message_id, created_at, state, outcome
         FROM ftn_areafix_requests
         WHERE address = ?1 AND state = 'pending' ORDER BY id",
    )?;
    let rows = statement.query_map([address.to_string()], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, Option<String>>(7)?,
        ))
    })?;
    rows.map(|row| {
        let (id, address, tag, action, message_id, created_at, state, outcome) = row?;
        Ok(Request {
            id,
            address: address.parse().map_err(|_| Error::Invalid {
                field: "FTN address",
                reason: "invalid stored AreaFix request address".into(),
            })?,
            tag,
            action,
            message_id,
            created_at,
            state,
            outcome,
        })
    })
    .collect()
}

/// Reads the most recent request outcomes for the editor.
///
/// # Errors
/// Returns database errors and rejects invalid stored addresses.
pub fn recent_requests(conn: &Connection) -> Result<Vec<Request>> {
    let mut statement = conn.prepare_cached(
        "SELECT id, address, tag, action, message_id, created_at, state, outcome
         FROM ftn_areafix_requests ORDER BY id DESC LIMIT 20",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, Option<String>>(7)?,
        ))
    })?;
    rows.map(|row| {
        let (id, address, tag, action, message_id, created_at, state, outcome) = row?;
        Ok(Request {
            id,
            address: address.parse().map_err(|_| Error::Invalid {
                field: "FTN address",
                reason: "invalid stored AreaFix request address".into(),
            })?,
            tag,
            action,
            message_id,
            created_at,
            state,
            outcome,
        })
    })
    .collect()
}

/// Completes an outstanding request with a sanitized remote result.
///
/// # Errors
/// Returns database errors.
pub fn finish_request(
    conn: &Connection,
    request_id: i64,
    state: &str,
    outcome: &str,
) -> Result<bool> {
    if !matches!(state, "confirmed" | "rejected" | "failed" | "timeout") {
        return Err(Error::Invalid {
            field: "AreaFix request state",
            reason: "invalid final state".into(),
        });
    }
    let outcome = match outcome {
        "confirmed" => "Confirmed by uplink.",
        "rejected" => "Rejected by uplink.",
        "timeout" => "Timed out waiting for the uplink.",
        "delivery" => "Request delivery failed.",
        _ => "The uplink reply could not be parsed.",
    };
    Ok(conn.execute(
        "UPDATE ftn_areafix_requests SET state = ?2, outcome = ?3
         WHERE id = ?1 AND state = 'pending'",
        params![request_id, state, outcome],
    )? == 1)
}

/// Records a failed outbound attempt without treating the request as a final failure.
///
/// # Errors
/// Returns database errors.
pub fn record_delivery_failure(conn: &Connection, message_id: i64) -> Result<usize> {
    let count = conn.execute(
        "UPDATE ftn_areafix_requests
         SET outcome = 'Delivery attempt failed; queued mail may be retried.'
         WHERE message_id = ?1 AND state = 'pending'",
        [message_id],
    )?;
    conn.execute(
        "UPDATE ftn_areafix_lists SET last_error = 'Request delivery failed.'
         WHERE address IN (SELECT address FROM ftn_areafix_requests
                           WHERE message_id = ?1 AND action = 'list' AND state = 'pending')
         AND request_state = 'pending'",
        [message_id],
    )?;
    Ok(count)
}

/// Expires requests whose replies have not arrived within the supplied age.
///
/// # Errors
/// Returns database errors.
pub fn expire_requests(conn: &Connection, age_seconds: i64) -> Result<usize> {
    let age = age_seconds.max(0);
    let count = conn.execute(
        "UPDATE ftn_areafix_requests SET state = 'timeout',
         outcome = 'Timed out waiting for the uplink.'
         WHERE state = 'pending' AND created_at <= unixepoch() - ?1",
        [age],
    )?;
    conn.execute(
        "UPDATE ftn_areafix_lists SET request_state = 'failed',
         request_started_at = NULL, last_error = 'Timed out waiting for the uplink.'
         WHERE request_state = 'pending'
         AND request_started_at <= unixepoch() - ?1",
        [age],
    )?;
    Ok(count)
}

fn encode_tags(tags: &[String]) -> Result<String> {
    let mut tags = tags
        .iter()
        .map(|tag| {
            if valid_tag(tag) {
                Ok(tag.to_ascii_uppercase())
            } else {
                Err(Error::Invalid {
                    field: "AreaFix echo list",
                    reason: "invalid echo tag".into(),
                })
            }
        })
        .collect::<Result<Vec<_>>>()?;
    tags.sort();
    tags.dedup();
    Ok(tags.join("\n"))
}

fn decode_tags(tags: &str) -> Result<Vec<String>> {
    tags.split('\n')
        .filter(|tag| !tag.is_empty())
        .map(|tag| {
            if valid_tag(tag) {
                Ok(tag.to_owned())
            } else {
                Err(Error::Invalid {
                    field: "AreaFix echo list",
                    reason: "invalid stored echo tag".into(),
                })
            }
        })
        .collect()
}

fn valid_tag(tag: &str) -> bool {
    (1..=64).contains(&tag.len())
        && tag.as_bytes()[0].is_ascii_alphanumeric()
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Database, ftn_links};

    #[test]
    fn cache_survives_failed_refresh_and_separates_same_tags_by_uplink()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let db = Database::open(dir.path().join("test.db"))?;
        let first: FtnAddress = "2:244/1".parse().map_err(|_| Error::Invalid {
            field: "test address",
            reason: "invalid".into(),
        })?;
        let second: FtnAddress = "2:244/2".parse().map_err(|_| Error::Invalid {
            field: "test address",
            reason: "invalid".into(),
        })?;
        db.write(|tx| {
            ftn_links::put(tx, &ftn_links::Link::new(first.clone()))?;
            ftn_links::put(tx, &ftn_links::Link::new(second.clone()))?;
            begin_list(tx, &first)?;
            complete_list(tx, &first, &["ONE.TAG".into()])?;
            begin_list(tx, &second)?;
            complete_list(tx, &second, &["ONE.TAG".into()])?;
            begin_list(tx, &first)
        })?;
        db.write(|tx| fail_list(tx, &first, "timeout").map(|_| ()))?;
        let lists = db.read(lists)?;
        assert_eq!(lists.len(), 2);
        assert_eq!(lists[0].tags, ["ONE.TAG"]);
        assert_eq!(lists[0].request_state, RequestState::Failed);
        assert_eq!(lists[1].tags, ["ONE.TAG"]);
        assert_eq!(lists[1].request_state, RequestState::Ready);
        assert!(lists[0].refreshed_at.is_some());
        assert!(
            !lists[0]
                .last_error
                .as_deref()
                .unwrap_or_default()
                .contains("password")
        );
        Ok(())
    }

    #[test]
    fn invalid_remote_tags_are_not_cached() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let db = Database::open(dir.path().join("test.db"))?;
        let address: FtnAddress = "2:244/1".parse().map_err(|_| Error::Invalid {
            field: "test address",
            reason: "invalid".into(),
        })?;
        db.write(|tx| ftn_links::put(tx, &ftn_links::Link::new(address.clone())))?;
        let result = db.write(|tx| {
            begin_list(tx, &address)?;
            complete_list(tx, &address, &["BAD TAG".into()])
        });
        assert!(result.is_err());
        assert!(!db.read(|conn| has_cache(conn, &address))?);
        Ok(())
    }

    #[test]
    fn request_results_distinguish_queued_delivery_failure_and_timeout()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let db = Database::open(dir.path().join("test.db"))?;
        let address: FtnAddress = "2:244/1".parse().map_err(|_| Error::Invalid {
            field: "test address",
            reason: "invalid".into(),
        })?;
        db.write(|tx| {
            ftn_links::put(tx, &ftn_links::Link::new(address.clone()))?;
            record_request(tx, &address, Some("TEST"), "subscribe", 17)?;
            Ok(())
        })?;
        db.write(|tx| record_delivery_failure(tx, 17).map(|_| ()))?;
        let pending = db.read(recent_requests)?;
        assert_eq!(pending[0].state, "pending");
        assert!(
            pending[0]
                .outcome
                .as_deref()
                .is_some_and(|outcome| outcome.contains("Delivery attempt failed"))
        );
        db.write(|tx| {
            tx.execute(
                "UPDATE ftn_areafix_requests SET created_at = unixepoch() - 601",
                [],
            )?;
            expire_requests(tx, 600).map(|_| ())
        })?;
        let expired = db.read(recent_requests)?;
        assert_eq!(expired[0].state, "timeout");
        assert_eq!(
            expired[0].outcome.as_deref(),
            Some("Timed out waiting for the uplink.")
        );
        Ok(())
    }
}
