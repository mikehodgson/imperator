//! Authoritative FTN links and echo subscriptions after the one-time import.

use imp_core::ftn_address::{FtnAddress, FtnFlavour};
use rusqlite::{Connection, params};

use crate::{Error, Result, meta};

const SEED: &str = "ftn_links_seeded";

/// Session and packet passwords, never rendered by debug output.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Credentials {
    /// AreaFix password. An absent value disables remote administration.
    pub robot: Option<String>,
    /// Packet password, independent of the AreaFix and binkp passwords.
    pub packet: Option<String>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credentials([redacted])")
    }
}

/// A configured FTN link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Full link address.
    pub address: FtnAddress,
    /// Independent credentials.
    pub credentials: Credentials,
    /// Allowed FTN access groups as a space-separated list.
    pub groups: String,
    /// Delivery flavour for this link's echomail.
    pub flavour: FtnFlavour,
    /// Whether this link may introduce new echoes when site policy permits.
    pub auto_create: bool,
}

impl Link {
    /// Creates an unprivileged link with no credentials.
    pub fn new(address: FtnAddress) -> Self {
        Self {
            address,
            credentials: Credentials::default(),
            groups: String::new(),
            flavour: FtnFlavour::Normal,
            auto_create: false,
        }
    }
}

fn invalid(field: &'static str, reason: &str) -> Error {
    Error::Invalid {
        field,
        reason: reason.into(),
    }
}

/// Reads whether the one-time import completed.
///
/// # Errors
/// Returns database errors.
pub fn initialized(conn: &Connection) -> Result<bool> {
    Ok(meta::get(conn, SEED)?.is_some())
}

/// Marks import complete; call in the same transaction as the import.
///
/// # Errors
/// Returns database errors.
pub fn mark_initialized(conn: &Connection) -> Result<()> {
    meta::set(conn, SEED, "1")
}

/// Reads links in address order.
///
/// # Errors
/// Returns database errors and rejects invalid stored addresses.
pub fn list(conn: &Connection) -> Result<Vec<Link>> {
    let mut statement = conn.prepare_cached(
        "SELECT address, robot_password, packet_password, groups, flavour, auto_create
         FROM ftn_links ORDER BY address",
    )?;
    let mut rows = statement.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let address: String = row.get(0)?;
        result.push(Link {
            address: address
                .parse()
                .map_err(|_| invalid("FTN address", "invalid stored link"))?,
            credentials: Credentials {
                robot: row.get(1)?,
                packet: row.get(2)?,
            },
            groups: row.get(3)?,
            flavour: match row.get::<_, u8>(4)? {
                0 => FtnFlavour::Normal,
                1 => FtnFlavour::Crash,
                2 => FtnFlavour::Hold,
                3 => FtnFlavour::Direct,
                4 => FtnFlavour::Immediate,
                _ => return Err(invalid("FTN flavour", "invalid stored flavour")),
            },
            auto_create: row.get(5)?,
        });
    }
    Ok(result)
}

/// Resolves an exact AKA first, or an unambiguous compatible domain spelling.
///
/// # Errors
/// Returns an error when the address matches multiple links.
pub fn find<'a>(links: &'a [Link], address: &FtnAddress) -> Result<Option<&'a Link>> {
    if let Some(exact) = links.iter().find(|link| link.address == *address) {
        return Ok(Some(exact));
    }
    let mut matches = links
        .iter()
        .filter(|link| link.address.matches_aka(address));
    let first = matches.next();
    if matches.next().is_some() {
        return Err(invalid(
            "FTN address",
            "ambiguous link domain; supply the full AKA",
        ));
    }
    Ok(first)
}

/// Validates the token format accepted for a remote AreaFix password.
pub fn valid_robot_password(value: &str) -> bool {
    (1..=64).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Updates just the AreaFix password of an existing link if it still matches `expected`.
///
/// # Errors
/// Returns a database error or rejects an invalid password. Returns `false` when the
/// link was removed or its password no longer matches the original value.
pub fn change_robot_password(
    conn: &Connection,
    address: &FtnAddress,
    expected: Option<&str>,
    replacement: Option<&str>,
) -> Result<bool> {
    if replacement.is_some_and(|value| !valid_robot_password(value)) {
        return Err(invalid(
            "AreaFix password",
            "use 1 to 64 printable non-space ASCII bytes",
        ));
    }
    Ok(conn.execute(
        "UPDATE ftn_links SET robot_password = ?3 WHERE address = ?1 AND robot_password IS ?2",
        params![address.to_string(), expected, replacement],
    )? == 1)
}

/// Validates the wire representation of a packet password.
pub fn valid_packet_password(value: &str) -> bool {
    use imp_core::charset::{Charset, ControlMode};
    Charset::Cp437
        .encode(value, ControlMode::Text)
        .is_ok_and(|bytes| bytes.len() <= 8 && !bytes.contains(&0))
}

/// Adds or edits a link without resetting subscriptions.
///
/// # Errors
/// Returns database errors or rejects invalid credentials and addresses.
pub fn put(conn: &Connection, link: &Link) -> Result<()> {
    if link.address.zone == 0 || link.address.net == 0 {
        return Err(invalid(
            "FTN address",
            "use a complete nonzero zone and net",
        ));
    }
    if link
        .credentials
        .robot
        .as_deref()
        .is_some_and(|value| !valid_robot_password(value))
    {
        return Err(invalid(
            "AreaFix password",
            "use 1 to 64 printable non-space ASCII bytes",
        ));
    }
    if !link.groups.split_ascii_whitespace().all(|group| {
        group
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    }) {
        return Err(invalid(
            "FTN groups",
            "use ASCII letters, numbers, dots, underscores or hyphens",
        ));
    }
    if link
        .credentials
        .packet
        .as_deref()
        .is_some_and(|secret| !valid_packet_password(secret))
    {
        return Err(invalid(
            "packet password",
            "use at most eight non-NUL CP437 bytes",
        ));
    }
    let flavour = match link.flavour {
        FtnFlavour::Normal => 0,
        FtnFlavour::Crash => 1,
        FtnFlavour::Hold => 2,
        FtnFlavour::Direct => 3,
        FtnFlavour::Immediate => 4,
    };
    conn.execute(
        "INSERT INTO ftn_links VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(address) DO UPDATE SET robot_password = excluded.robot_password,
         packet_password = excluded.packet_password, groups = excluded.groups,
         flavour = excluded.flavour, auto_create = excluded.auto_create",
        params![
            link.address.to_string(),
            link.credentials.robot,
            link.credentials.packet,
            link.groups,
            flavour,
            link.auto_create
        ],
    )?;
    Ok(())
}

/// Lists all `(tag, address)` subscriptions in stable order.
///
/// # Errors
/// Returns database errors.
pub fn subscriptions(conn: &Connection) -> Result<Vec<(String, String)>> {
    let mut statement =
        conn.prepare_cached("SELECT tag, address FROM ftn_subscriptions ORDER BY tag, address")?;
    Ok(statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Checks a subscription for a canonical link address.
///
/// # Errors
/// Returns database errors.
pub fn subscribed(conn: &Connection, tag: &str, address: &FtnAddress) -> Result<bool> {
    let mut statement = conn.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM ftn_subscriptions WHERE tag = ?1 AND address = ?2)",
    )?;
    Ok(statement.query_row(params![tag, address.to_string()], |row| row.get(0))?)
}

/// Updates one subscription, returning whether it changed.
///
/// # Errors
/// Returns database errors, including a reference to a nonexistent link.
pub fn subscribe(conn: &Connection, tag: &str, address: &FtnAddress, yes: bool) -> Result<bool> {
    if tag.is_empty() || tag.bytes().any(|byte| !byte.is_ascii_graphic()) {
        return Err(invalid("echo tag", "expected a nonempty ASCII token"));
    }
    let sql = if yes {
        "INSERT INTO ftn_subscriptions (tag, address) VALUES (?1, ?2)
         ON CONFLICT(tag, address) DO NOTHING"
    } else {
        "DELETE FROM ftn_subscriptions WHERE tag = ?1 AND address = ?2"
    };
    Ok(conn.execute(sql, params![tag.to_ascii_uppercase(), address.to_string()])? != 0)
}

/// Deletes a link and its subscriptions.
///
/// # Errors
/// Returns database errors.
pub fn remove(conn: &Connection, address: &FtnAddress) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM ftn_links WHERE address = ?1",
        [address.to_string()],
    )? != 0)
}
