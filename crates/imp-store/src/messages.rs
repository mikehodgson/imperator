//! The message repository: areas, messages, reply links, last-read pointers, and tagged
//! areas.
//!
//! A message has a **number**, its 1-based position in the area as shown to users, and a
//! **uid**, an immutable id that is never reused within the area (the Squish UMSGID).
//! [`kill`] leaves a gap in the numbers; [`renumber`] packs them back to `1..=n` without
//! touching uids. Reply links, last-read pointers, and the high-water mark are all uids, so
//! renumbering never invalidates them.

use std::ops::{BitAnd, BitOr, BitOrAssign};
use std::str::FromStr;

use imp_core::ftn_address::FtnAddress;
use jiff::civil::DateTime;
use rusqlite::types::{Type, Value};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, params_from_iter};

use crate::error::{Error, Result};
use crate::sql;
use crate::users::UserId;

/// A message area's row id.
pub type AreaId = i64;

/// `MsgAPI` message attribute bits. Values match Maximus `MSG*` constants. Bits without a constant
/// are preserved as-is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Attributes(pub u32);

impl Attributes {
    /// No bits set.
    pub const NONE: Self = Self(0);
    /// Readable only by the sender and the addressee.
    pub const PRIVATE: Self = Self(0x0001);
    /// Send directly, high priority.
    pub const CRASH: Self = Self(0x0002);
    /// Read by the addressee.
    pub const RECEIVED: Self = Self(0x0004);
    /// Exported or sent by the mailer.
    pub const SENT: Self = Self(0x0008);
    /// The subject names files to send.
    pub const FILE_ATTACH: Self = Self(0x0010);
    /// A forwarded message.
    pub const IN_TRANSIT: Self = Self(0x0020);
    /// The destination is unknown.
    pub const ORPHAN: Self = Self(0x0040);
    /// Delete after sending.
    pub const KILL_SENT: Self = Self(0x0080);
    /// Written on this system.
    pub const LOCAL: Self = Self(0x0100);
    /// Hold for pickup.
    pub const HOLD: Self = Self(0x0200);
    /// Reserved (`MsgAPI` `MSGXX2`).
    pub const RESERVED_0400: Self = Self(0x0400);
    /// File request.
    pub const FILE_REQUEST: Self = Self(0x0800);
    /// Return receipt requested.
    pub const RECEIPT_REQUEST: Self = Self(0x1000);
    /// This message is a return receipt.
    pub const IS_RECEIPT: Self = Self(0x2000);
    /// Audit requested.
    pub const AUDIT_REQUEST: Self = Self(0x4000);
    /// File update request.
    pub const FILE_UPDATE_REQUEST: Self = Self(0x8000);
    /// Squish: already exported to the network.
    pub const SCANNED: Self = Self(0x0001_0000);
    /// Squish: the stored UMSGID is valid.
    pub const UID_VALID: Self = Self(0x0002_0000);

    /// The raw bits.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Whether every bit of `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether any bit of `other` is set.
    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// `self` with the bits of `other` cleared.
    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

impl BitOr for Attributes {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for Attributes {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for Attributes {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

/// A message area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Area {
    /// Row id.
    pub id: AreaId,
    /// The area tag from the configuration (case-insensitive).
    pub tag: String,
    /// The uid the next appended message receives.
    pub next_uid: u32,
    /// Highest uid already exported to the network.
    pub high_water_uid: u32,
}

/// A message's content: everything except its identity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageData {
    /// Sender name.
    pub from_name: String,
    /// Authenticated local author, when known; not part of the exported header.
    pub author_id: Option<UserId>,
    /// Addressee name.
    pub to_name: String,
    /// Subject.
    pub subject: String,
    /// FTN origin address.
    pub orig: Option<FtnAddress>,
    /// FTN destination address.
    pub dest: Option<FtnAddress>,
    /// When the message was written (writer's local time).
    pub written_at: Option<DateTime>,
    /// When the message arrived on this system.
    pub arrived_at: Option<DateTime>,
    /// Writer's offset from UTC in minutes, when known.
    pub utc_offset_minutes: Option<i16>,
    /// `MsgAPI` attribute bits.
    pub attributes: Attributes,
    /// uid of the message this replies to.
    pub reply_to_uid: Option<u32>,
    /// uids of replies to this message, in order.
    pub replies: Vec<u32>,
    /// Message text (UTF-8), lines separated by `\r` as in FTN bodies.
    pub body: String,
    /// Control lines, without the leading `^A`.
    pub kludges: Vec<String>,
    /// SEEN-BY line contents.
    pub seen_by: Vec<String>,
    /// `^APATH` line contents.
    pub path: Vec<String>,
    /// The charset the message arrived in, when known.
    pub charset: Option<String>,
    /// The raw FTS-0001 date string, kept for faithful re-export.
    pub fts_date: Option<String>,
}

/// A stored message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Row id.
    pub id: i64,
    /// The area it belongs to.
    pub area_id: AreaId,
    /// 1-based position in the area.
    pub number: u32,
    /// Immutable per-area id.
    pub uid: u32,
    /// The content.
    pub data: MessageData,
}

/// Where an appended message landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageKey {
    /// Row id.
    pub id: i64,
    /// Assigned number.
    pub number: u32,
    /// Assigned uid.
    pub uid: u32,
}

/// Maximum size of a locally stored message attachment.
pub const MAX_ATTACHMENT_BYTES: usize = 1024 * 1024;

/// One native file attached to a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// Filename to offer to the recipient, not a local path.
    pub filename: String,
    /// Original file bytes.
    pub content: Vec<u8>,
    /// Modification time in seconds since the Unix epoch, if supplied.
    pub modified: Option<u32>,
}

/// Stores a native attachment on an existing message with no attachment yet.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] if a constraint or the write fails.
pub fn add_attachment(conn: &Connection, message_id: i64, attachment: &Attachment) -> Result<()> {
    conn.execute(
        "INSERT INTO message_attachments (message_id, filename, content, modified)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            message_id,
            attachment.filename,
            attachment.content,
            attachment.modified
        ],
    )?;
    Ok(())
}

/// Fetches the native attachment on a previously authorized message.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] if the read fails.
pub fn attachment(conn: &Connection, message_id: i64) -> Result<Option<Attachment>> {
    Ok(conn
        .query_row(
            "SELECT filename, content, modified FROM message_attachments WHERE message_id = ?1",
            [message_id],
            |row| {
                Ok(Attachment {
                    filename: row.get(0)?,
                    content: row.get(1)?,
                    modified: row.get(2)?,
                })
            },
        )
        .optional()?)
}

/// Moves a native attachment to another message in the same transaction.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] if a constraint or the write fails.
pub fn move_attachment(tx: &Transaction<'_>, from_id: i64, to_id: i64) -> Result<()> {
    tx.execute(
        "UPDATE message_attachments SET message_id = ?2 WHERE message_id = ?1",
        params![from_id, to_id],
    )?;
    Ok(())
}

/// Restricts [`next`] and [`prev`] to matching messages. The default matches everything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Only messages addressed to this name (case-insensitive).
    pub to: Option<String>,
    /// Only messages from this name (case-insensitive).
    pub from: Option<String>,
    /// Hide private messages unless they are to or from this name. `None` shows every
    /// private message, as for a sysop.
    pub visible_to: Option<String>,
    /// Only messages with all of these attribute bits.
    pub all_of: Attributes,
    /// Only messages with none of these attribute bits.
    pub none_of: Attributes,
}

/// A user's position in an area.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LastRead {
    /// uid of the last message read; 0 for none.
    pub last_read_uid: u32,
    /// Highest uid ever read; never decreases.
    pub high_read_uid: u32,
}

// ---------------------------------------------------------------------------------------
// Areas

/// Creates an area.
///
/// # Errors
///
/// Returns [`Error::Conflict`] if the tag exists, or [`Error::Sqlite`].
pub fn create_area(conn: &Connection, tag: &str) -> Result<AreaId> {
    if area_by_tag(conn, tag)?.is_some() {
        return Err(Error::Conflict {
            what: "message area tag",
            value: tag.to_owned(),
        });
    }
    conn.execute("INSERT INTO msg_areas (tag) VALUES (?1)", [tag])?;
    Ok(conn.last_insert_rowid())
}

/// Returns the id of the area with `tag`, creating it if needed.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn ensure_area(conn: &Connection, tag: &str) -> Result<AreaId> {
    match area_by_tag(conn, tag)? {
        Some(area) => Ok(area.id),
        None => create_area(conn, tag),
    }
}

/// Fetches an area by id.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn area(conn: &Connection, id: AreaId) -> Result<Option<Area>> {
    Ok(conn
        .prepare_cached("SELECT * FROM msg_areas WHERE id = ?1")?
        .query_row([id], area_from_row)
        .optional()?)
}

/// Fetches an area by tag (case-insensitive).
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn area_by_tag(conn: &Connection, tag: &str) -> Result<Option<Area>> {
    Ok(conn
        .prepare_cached("SELECT * FROM msg_areas WHERE tag = ?1")?
        .query_row([tag], area_from_row)
        .optional()?)
}

/// Lists all areas in tag order.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn list_areas(conn: &Connection) -> Result<Vec<Area>> {
    let mut stmt = conn.prepare_cached("SELECT * FROM msg_areas ORDER BY tag")?;
    let rows = stmt.query_map([], area_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Deletes an area with all its messages, last-read pointers, and tags.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the area does not exist.
pub fn delete_area(conn: &Connection, id: AreaId) -> Result<()> {
    if conn.execute("DELETE FROM msg_areas WHERE id = ?1", [id])? == 0 {
        return Err(Error::NotFound("message area"));
    }
    Ok(())
}

/// The area's high-water mark: the highest uid already exported to the network.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the area does not exist.
pub fn high_water(conn: &Connection, area_id: AreaId) -> Result<u32> {
    Ok(require_area(conn, area_id)?.high_water_uid)
}

/// Sets the area's high-water mark.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the area does not exist.
pub fn set_high_water(conn: &Connection, area_id: AreaId, uid: u32) -> Result<()> {
    if conn.execute(
        "UPDATE msg_areas SET high_water_uid = ?2 WHERE id = ?1",
        params![area_id, uid],
    )? == 0
    {
        return Err(Error::NotFound("message area"));
    }
    Ok(())
}

/// Raises the uid the next appended message receives to at least `next_uid`, as when
/// importing a Squish base whose header reserves uids beyond its last message. Never lowers
/// it, so uids are still never reused.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the area does not exist.
pub fn raise_next_uid(conn: &Connection, area_id: AreaId, next_uid: u32) -> Result<()> {
    if conn.execute(
        "UPDATE msg_areas SET next_uid = max(next_uid, ?2) WHERE id = ?1",
        params![area_id, next_uid],
    )? == 0
    {
        return Err(Error::NotFound("message area"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Messages

/// Appends a message, assigning the next number and uid.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the area does not exist, or [`Error::Sqlite`].
pub fn append(conn: &Connection, area_id: AreaId, data: &MessageData) -> Result<MessageKey> {
    append_inner(conn, area_id, None, data)
}

/// Appends a message with a specific uid, as when importing Squish messages whose UMSGIDs
/// Maximus last-read files refer to. Later appends continue above `uid`.
///
/// # Errors
///
/// Returns [`Error::Invalid`] if `uid` is below the area's next uid (uids only increase), or
/// as [`append`].
pub fn append_with_uid(
    conn: &Connection,
    area_id: AreaId,
    uid: u32,
    data: &MessageData,
) -> Result<MessageKey> {
    append_inner(conn, area_id, Some(uid), data)
}

/// Allocates an FTN message serial in the transaction saving the message.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] if the serial could not be advanced.
pub fn next_msgid_serial(conn: &Connection) -> Result<u32> {
    Ok(conn.query_row(
        "UPDATE msgid_serial SET serial = max(serial + 1, unixepoch()) WHERE id = 1
         RETURNING serial",
        [],
        |row| row.get(0),
    )?)
}

fn append_inner(
    conn: &Connection,
    area_id: AreaId,
    uid: Option<u32>,
    data: &MessageData,
) -> Result<MessageKey> {
    let area = require_area(conn, area_id)?;
    let uid = match uid {
        None => area.next_uid,
        Some(uid) if uid >= area.next_uid => uid,
        Some(uid) => {
            return Err(Error::Invalid {
                field: "message uid",
                reason: format!("{uid} is below the area's next uid {}", area.next_uid),
            });
        }
    };
    let next_uid = uid.checked_add(1).ok_or_else(|| Error::Invalid {
        field: "message uid",
        reason: "area uid space exhausted".into(),
    })?;
    let number = highest_number(conn, area_id)? + 1;
    let mut params = bind(data);
    params.extend([
        (":area_id", Value::Integer(area_id)),
        (":number", number.into()),
        (":uid", uid.into()),
    ]);
    let (cols, placeholders) = sql::insert_lists(&params);
    sql::execute_named(
        conn,
        &format!("INSERT INTO messages ({cols}) VALUES ({placeholders})"),
        &params,
    )?;
    let id = conn.last_insert_rowid();
    write_replies(conn, id, &data.replies)?;
    conn.execute(
        "UPDATE msg_areas SET next_uid = ?2 WHERE id = ?1",
        params![area_id, next_uid],
    )?;
    Ok(MessageKey { id, number, uid })
}

/// Rewrites a message's content. Its number and uid do not change.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if no message has `uid` in the area.
pub fn update(conn: &Connection, area_id: AreaId, uid: u32, data: &MessageData) -> Result<()> {
    let mut params = bind(data);
    let sets = sql::set_list(&params);
    params.extend([(":area_id", Value::Integer(area_id)), (":uid", uid.into())]);
    if sql::execute_named(
        conn,
        &format!("UPDATE messages SET {sets} WHERE area_id = :area_id AND uid = :uid"),
        &params,
    )? == 0
    {
        return Err(Error::NotFound("message"));
    }
    let id = message_id(conn, area_id, uid)?.ok_or(Error::NotFound("message"))?;
    conn.execute("DELETE FROM message_replies WHERE message_id = ?1", [id])?;
    write_replies(conn, id, &data.replies)
}

/// Fetches a message by number.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn by_number(conn: &Connection, area_id: AreaId, number: u32) -> Result<Option<Message>> {
    fetch(
        conn,
        "SELECT * FROM messages WHERE area_id = ?1 AND number = ?2",
        params![area_id, number],
    )
}

/// Fetches a message by uid.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn by_uid(conn: &Connection, area_id: AreaId, uid: u32) -> Result<Option<Message>> {
    fetch(
        conn,
        "SELECT * FROM messages WHERE area_id = ?1 AND uid = ?2",
        params![area_id, uid],
    )
}

/// Fetches a message by its database row ID.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] if the query fails.
pub fn by_id(conn: &Connection, id: i64) -> Result<Option<Message>> {
    fetch(conn, "SELECT * FROM messages WHERE id = ?1", [id])
}

/// Resolves a last-read UID to that message or the closest surviving earlier UID.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn at_or_before_uid(conn: &Connection, area_id: AreaId, uid: u32) -> Result<Option<Message>> {
    fetch(
        conn,
        "SELECT * FROM messages WHERE area_id = ?1 AND uid <= ?2 ORDER BY uid DESC LIMIT 1",
        params![area_id, uid],
    )
}

/// The first message numbered above `after` that matches `filter`. Pass 0 to start at the
/// beginning.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn next(
    conn: &Connection,
    area_id: AreaId,
    after: u32,
    filter: &Filter,
) -> Result<Option<Message>> {
    step(conn, area_id, after, filter, true)
}

/// The last message numbered below `before` that matches `filter`. Pass `u32::MAX` to start
/// at the end.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn prev(
    conn: &Connection,
    area_id: AreaId,
    before: u32,
    filter: &Filter,
) -> Result<Option<Message>> {
    step(conn, area_id, before, filter, false)
}

fn step(
    conn: &Connection,
    area_id: AreaId,
    from: u32,
    filter: &Filter,
    forward: bool,
) -> Result<Option<Message>> {
    let mut query = String::from("SELECT * FROM messages WHERE area_id = ?1 AND number ");
    query.push_str(if forward { "> ?2" } else { "< ?2" });
    let mut args: Vec<Value> = vec![Value::Integer(area_id), from.into()];
    let mut bind_arg = |query: &mut String, clause: &str, value: Value| {
        args.push(value);
        query.push_str(&clause.replace('?', &format!("?{}", args.len())));
    };
    if let Some(to) = &filter.to {
        bind_arg(&mut query, " AND to_name = ?", to.clone().into());
    }
    if let Some(from_name) = &filter.from {
        bind_arg(&mut query, " AND from_name = ?", from_name.clone().into());
    }
    if let Some(viewer) = &filter.visible_to {
        bind_arg(
            &mut query,
            " AND (attributes & 1 = 0 OR to_name = ? OR from_name = ?)",
            viewer.clone().into(),
        );
    }
    if filter.all_of != Attributes::NONE {
        bind_arg(
            &mut query,
            " AND attributes & ? = ?",
            filter.all_of.bits().into(),
        );
    }
    if filter.none_of != Attributes::NONE {
        bind_arg(
            &mut query,
            " AND attributes & ? = 0",
            filter.none_of.bits().into(),
        );
    }
    query.push_str(if forward {
        " ORDER BY number ASC LIMIT 1"
    } else {
        " ORDER BY number DESC LIMIT 1"
    });
    fetch(conn, &query, params_from_iter(args))
}

/// Reads a page in number order, after both the number and UID bounds.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn browse_page(
    conn: &Connection,
    area_id: AreaId,
    after_number: u32,
    after_uid: u32,
    limit: u32,
) -> Result<Vec<Message>> {
    let mut page = conn
        .prepare_cached(
            "SELECT * FROM messages WHERE area_id = ?1 AND number > ?2 AND uid > ?3
             ORDER BY number LIMIT ?4",
        )?
        .query_map(
            params![area_id, after_number, after_uid, limit],
            message_from_row,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for message in &mut page {
        load_replies(conn, message)?;
    }
    Ok(page)
}

/// Replaces a message's attribute bits.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if no message has `uid` in the area.
pub fn set_attributes(
    conn: &Connection,
    area_id: AreaId,
    uid: u32,
    attributes: Attributes,
) -> Result<()> {
    if conn.execute(
        "UPDATE messages SET attributes = ?3 WHERE area_id = ?1 AND uid = ?2",
        params![area_id, uid, attributes.bits()],
    )? == 0
    {
        return Err(Error::NotFound("message"));
    }
    Ok(())
}

/// Appends `reply_uid` to a message's reply list.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if no message has `uid` in the area.
pub fn add_reply(conn: &Connection, area_id: AreaId, uid: u32, reply_uid: u32) -> Result<()> {
    let id = message_id(conn, area_id, uid)?.ok_or(Error::NotFound("message"))?;
    conn.execute(
        "INSERT INTO message_replies (message_id, position, reply_uid)
         SELECT ?1, coalesce(max(position), -1) + 1, ?2
         FROM message_replies WHERE message_id = ?1",
        params![id, reply_uid],
    )?;
    Ok(())
}

/// Message identity and control fields needed to relink FTN reply chains.
#[derive(Debug)]
pub struct ReplyHeader {
    /// Immutable area-local message ID.
    pub uid: u32,
    /// Existing parent link, if any.
    pub parent: Option<u32>,
    /// FTN control lines, without Ctrl-A prefixes.
    pub kludges: String,
}

/// Reads reply-link metadata without loading message bodies or attachments.
///
/// # Errors
///
/// Returns a database error if the headers cannot be read.
pub fn reply_headers(conn: &Connection, area: AreaId) -> Result<Vec<ReplyHeader>> {
    let mut statement = conn.prepare_cached(
        "SELECT uid, reply_to_uid, kludges FROM messages WHERE area_id = ?1 ORDER BY uid",
    )?;
    Ok(statement
        .query_map([area], |row| {
            Ok(ReplyHeader {
                uid: row.get(0)?,
                parent: row.get(1)?,
                kludges: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// Sets a missing reply link and ensures the parent has the child in its reply list.
///
/// # Errors
///
/// Returns a database error if the relationship cannot be written.
pub fn link_reply(tx: &Transaction<'_>, area: AreaId, child: u32, parent: u32) -> Result<()> {
    if tx.execute(
        "UPDATE messages SET reply_to_uid = ?3 WHERE area_id = ?1 AND uid = ?2 AND reply_to_uid IS NULL",
        params![area, child, parent],
    )? == 0 {
        return Err(Error::NotFound("unlinked reply"));
    }
    let id = message_id(tx, area, parent)?.ok_or(Error::NotFound("reply parent"))?;
    tx.execute(
        "INSERT INTO message_replies (message_id, position, reply_uid)
         SELECT ?1, coalesce(max(position), -1) + 1, ?2
         FROM message_replies WHERE message_id = ?1
         HAVING count(CASE WHEN reply_uid = ?2 THEN 1 END) = 0",
        params![id, child],
    )?;
    Ok(())
}

/// Deletes the message with `number` and unlinks its area-local replies. Returns whether it
/// existed. Numbers above it keep their values until [`renumber`].
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn kill(tx: &Transaction<'_>, area_id: AreaId, number: u32) -> Result<bool> {
    let uid = tx
        .query_row(
            "DELETE FROM messages WHERE area_id = ?1 AND number = ?2 RETURNING uid",
            params![area_id, number],
            |row| row.get::<_, u32>(0),
        )
        .optional()?;
    let Some(uid) = uid else { return Ok(false) };
    tx.execute(
        "UPDATE messages SET reply_to_uid = NULL WHERE area_id = ?1 AND reply_to_uid = ?2",
        params![area_id, uid],
    )?;
    tx.execute(
        "DELETE FROM message_replies WHERE reply_uid = ?2 AND message_id IN
        (SELECT id FROM messages WHERE area_id = ?1)",
        params![area_id, uid],
    )?;
    Ok(true)
}

/// Removes the oldest excess messages or messages older than the cutoff, then compacts
/// the remaining numbers. Missing timestamps do not expire by age. Returns the number pruned.
///
/// # Errors
///
/// Returns [`Error::Sqlite`] if pruning or renumbering fails.
pub fn maintain(
    tx: &Transaction<'_>,
    area_id: AreaId,
    max_messages: Option<u32>,
    older_than: Option<DateTime>,
) -> Result<usize> {
    let keep = max_messages.filter(|limit| *limit != 0);
    let mut pruned = 0;
    if keep.is_some() || older_than.is_some() {
        let removals = tx
            .prepare_cached(
                "SELECT number FROM messages
             WHERE area_id = ?1
               AND ((?2 IS NOT NULL AND number < (
                        SELECT number FROM messages WHERE area_id = ?1
                        ORDER BY number DESC LIMIT 1 OFFSET coalesce(?2 - 1, 0)
                    ))
                    OR coalesce(arrived_at, written_at) < ?3)
             ORDER BY number",
            )?
            .query_map(params![area_id, keep, sql::dt(older_than)], |row| {
                row.get(0)
            })?
            .collect::<rusqlite::Result<Vec<u32>>>()?;
        for number in removals {
            pruned += usize::from(kill(tx, area_id, number)?);
        }
    }
    renumber(tx, area_id)?;
    Ok(pruned)
}

/// Packs the area's numbers to `1..=n` in their current order. uids are unchanged. Returns
/// the number of messages.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn renumber(conn: &Connection, area_id: AreaId) -> Result<u32> {
    let rows: Vec<(i64, u32)> = conn
        .prepare_cached("SELECT id, number FROM messages WHERE area_id = ?1 ORDER BY number")?
        .query_map([area_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut update = conn.prepare_cached("UPDATE messages SET number = ?2 WHERE id = ?1")?;
    let mut count = 0;
    // Ascending order: each new number is at most the old one, and every slot below the
    // current row is already final, so the UNIQUE (area_id, number) index never collides.
    for (new, (id, old)) in (1u32..).zip(rows) {
        if new != old {
            update.execute(params![id, new])?;
        }
        count = new;
    }
    Ok(count)
}

/// The number of messages in the area.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn count(conn: &Connection, area_id: AreaId) -> Result<u32> {
    Ok(conn.query_row(
        "SELECT count(*) FROM messages WHERE area_id = ?1",
        [area_id],
        |row| row.get(0),
    )?)
}

/// The highest message number in the area, or 0 when it is empty.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn highest_number(conn: &Connection, area_id: AreaId) -> Result<u32> {
    Ok(conn
        .prepare_cached("SELECT coalesce(max(number), 0) FROM messages WHERE area_id = ?1")?
        .query_row([area_id], |row| row.get(0))?)
}

/// The number of the first message whose uid is above `uid`, e.g. the first unread message
/// after a last-read pointer.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn first_number_after_uid(conn: &Connection, area_id: AreaId, uid: u32) -> Result<Option<u32>> {
    Ok(conn
        .prepare_cached("SELECT min(number) FROM messages WHERE area_id = ?1 AND uid > ?2")?
        .query_row(params![area_id, uid], |row| row.get(0))?)
}

// ---------------------------------------------------------------------------------------
// Last-read pointers and tagged areas

/// A user's last-read pointers in an area; zeros if they have never read it.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn last_read(conn: &Connection, user_id: UserId, area_id: AreaId) -> Result<LastRead> {
    Ok(conn
        .prepare_cached(
            "SELECT last_read_uid, high_read_uid FROM last_read
             WHERE user_id = ?1 AND area_id = ?2",
        )?
        .query_row(params![user_id, area_id], |row| {
            Ok(LastRead {
                last_read_uid: row.get(0)?,
                high_read_uid: row.get(1)?,
            })
        })
        .optional()?
        .unwrap_or_default())
}

/// Records that the user has read up to `uid`. The high-read mark only moves forward.
///
/// # Errors
///
/// Returns [`Error::Sqlite`], including a foreign-key error for an unknown user or area.
pub fn mark_read(conn: &Connection, user_id: UserId, area_id: AreaId, uid: u32) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO last_read (user_id, area_id, last_read_uid, high_read_uid)
         VALUES (?1, ?2, ?3, ?3)
         ON CONFLICT (user_id, area_id) DO UPDATE SET
             last_read_uid = excluded.last_read_uid,
             high_read_uid = max(high_read_uid, excluded.high_read_uid)",
    )?
    .execute(params![user_id, area_id, uid])?;
    Ok(())
}

/// Sets both pointers exactly, as when importing Maximus last-read files.
///
/// # Errors
///
/// As [`mark_read`].
pub fn set_last_read(
    conn: &Connection,
    user_id: UserId,
    area_id: AreaId,
    pointers: LastRead,
) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO last_read (user_id, area_id, last_read_uid, high_read_uid)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (user_id, area_id) DO UPDATE SET
             last_read_uid = excluded.last_read_uid,
             high_read_uid = excluded.high_read_uid",
    )?
    .execute(params![
        user_id,
        area_id,
        pointers.last_read_uid,
        pointers.high_read_uid
    ])?;
    Ok(())
}

/// Tags an area for the user (for new-mail scans). Tagging twice is harmless.
///
/// # Errors
///
/// As [`mark_read`].
pub fn tag_area(conn: &Connection, user_id: UserId, area_id: AreaId) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO tagged_areas (user_id, area_id) VALUES (?1, ?2)",
        params![user_id, area_id],
    )?;
    Ok(())
}

/// Untags an area. Returns whether it was tagged.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn untag_area(conn: &Connection, user_id: UserId, area_id: AreaId) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM tagged_areas WHERE user_id = ?1 AND area_id = ?2",
        params![user_id, area_id],
    )? > 0)
}

/// Clears the caller's area tags.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn clear_tags(conn: &Connection, user_id: UserId) -> Result<()> {
    conn.execute("DELETE FROM tagged_areas WHERE user_id = ?1", [user_id])?;
    Ok(())
}

/// The user's tagged areas, in tag order.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn tagged_areas(conn: &Connection, user_id: UserId) -> Result<Vec<Area>> {
    let mut stmt = conn.prepare_cached(
        "SELECT a.* FROM msg_areas a JOIN tagged_areas t ON t.area_id = a.id
         WHERE t.user_id = ?1 ORDER BY a.tag",
    )?;
    let rows = stmt.query_map([user_id], area_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ---------------------------------------------------------------------------------------
// Row mapping

fn require_area(conn: &Connection, area_id: AreaId) -> Result<Area> {
    area(conn, area_id)?.ok_or(Error::NotFound("message area"))
}

fn message_id(conn: &Connection, area_id: AreaId, uid: u32) -> Result<Option<i64>> {
    Ok(conn
        .prepare_cached("SELECT id FROM messages WHERE area_id = ?1 AND uid = ?2")?
        .query_row(params![area_id, uid], |row| row.get(0))
        .optional()?)
}

fn write_replies(conn: &Connection, message_id: i64, replies: &[u32]) -> Result<()> {
    let mut insert = conn.prepare_cached(
        "INSERT INTO message_replies (message_id, position, reply_uid) VALUES (?1, ?2, ?3)",
    )?;
    for (position, reply) in (0u32..).zip(replies) {
        insert.execute(params![message_id, position, reply])?;
    }
    Ok(())
}

fn fetch(conn: &Connection, query: &str, args: impl rusqlite::Params) -> Result<Option<Message>> {
    let Some(mut message) = conn
        .prepare_cached(query)?
        .query_row(args, message_from_row)
        .optional()?
    else {
        return Ok(None);
    };
    load_replies(conn, &mut message)?;
    Ok(Some(message))
}

fn load_replies(conn: &Connection, message: &mut Message) -> Result<()> {
    message.data.replies = conn
        .prepare_cached(
            "SELECT reply_uid FROM message_replies WHERE message_id = ?1 ORDER BY position",
        )?
        .query_map([message.id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(())
}

fn bind(data: &MessageData) -> Vec<(&'static str, Value)> {
    vec![
        (":from_name", data.from_name.clone().into()),
        (":author_id", data.author_id.into()),
        (":to_name", data.to_name.clone().into()),
        (":subject", data.subject.clone().into()),
        (
            ":orig_addr",
            data.orig.as_ref().map(ToString::to_string).into(),
        ),
        (
            ":dest_addr",
            data.dest.as_ref().map(ToString::to_string).into(),
        ),
        (":written_at", sql::dt(data.written_at)),
        (":arrived_at", sql::dt(data.arrived_at)),
        (":utc_offset", data.utc_offset_minutes.into()),
        (":attributes", data.attributes.bits().into()),
        (":reply_to_uid", data.reply_to_uid.into()),
        (":body", data.body.clone().into()),
        (":kludges", sql::join_lines(&data.kludges).into()),
        (":seen_by", sql::join_lines(&data.seen_by).into()),
        (":path", sql::join_lines(&data.path).into()),
        (":charset", data.charset.clone().into()),
        (":fts_date", data.fts_date.clone().into()),
    ]
}

fn area_from_row(row: &Row<'_>) -> rusqlite::Result<Area> {
    Ok(Area {
        id: row.get("id")?,
        tag: row.get("tag")?,
        next_uid: row.get("next_uid")?,
        high_water_uid: row.get("high_water_uid")?,
    })
}

fn message_from_row(row: &Row<'_>) -> rusqlite::Result<Message> {
    Ok(Message {
        id: row.get("id")?,
        area_id: row.get("area_id")?,
        number: row.get("number")?,
        uid: row.get("uid")?,
        data: MessageData {
            from_name: row.get("from_name")?,
            author_id: row.get("author_id")?,
            to_name: row.get("to_name")?,
            subject: row.get("subject")?,
            orig: get_addr(row, "orig_addr")?,
            dest: get_addr(row, "dest_addr")?,
            written_at: sql::get_dt(row, "written_at")?,
            arrived_at: sql::get_dt(row, "arrived_at")?,
            utc_offset_minutes: row.get("utc_offset")?,
            attributes: Attributes(row.get("attributes")?),
            reply_to_uid: row.get("reply_to_uid")?,
            replies: Vec::new(),
            body: row.get("body")?,
            kludges: sql::split_lines(&row.get::<_, String>("kludges")?),
            seen_by: sql::split_lines(&row.get::<_, String>("seen_by")?),
            path: sql::split_lines(&row.get::<_, String>("path")?),
            charset: row.get("charset")?,
            fts_date: row.get("fts_date")?,
        },
    })
}

fn get_addr(row: &Row<'_>, col: &str) -> rusqlite::Result<Option<FtnAddress>> {
    let idx = row.as_ref().column_index(col)?;
    row.get::<_, Option<String>>(idx)?
        .map(|text| {
            FtnAddress::from_str(&text).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(e))
            })
        })
        .transpose()
}
