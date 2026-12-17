//! The file repository: file areas, their listings, filename locate, and per-user download
//! queues.
//!
//! An area's listing mirrors its FILES.BBS: [`Entry`] values in order, each either a file or
//! a comment/header line. Positions order the listing; gaps are allowed, so removing an entry
//! never renumbers the rest.

use std::ops::{BitAnd, BitOr, BitOrAssign};

use jiff::civil::DateTime;
use rusqlite::types::{Type, Value};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::{Error, Result};
use crate::sql;
use crate::users::UserId;

/// A file area's row id.
pub type FileAreaId = i64;

/// A listing entry's row id.
pub type FileId = i64;

/// Catalogue text for an upload awaiting its description.
pub const PENDING_DESCRIPTION: &str = "Description pending.";

/// Gives the uploader permission to replace their new file's placeholder.
///
/// # Errors
///
/// Returns a database error if the entry or account does not exist or it already has an owner.
pub fn mark_description_pending(conn: &Connection, id: FileId, owner: UserId) -> Result<()> {
    conn.execute(
        "INSERT INTO pending_upload_descriptions (file_id, user_id) VALUES (?1, ?2)",
        [id, owner],
    )?;
    Ok(())
}

/// Replaces a pending placeholder once, for the original uploader. Call in a write transaction.
///
/// # Errors
///
/// Returns a database error if either update fails.
pub fn finish_description(
    conn: &Connection,
    id: FileId,
    owner: UserId,
    description: &[String],
) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE files SET description = ?1 WHERE id = ?2 AND name IS NOT NULL
         AND description = ?3 AND EXISTS
         (SELECT 1 FROM pending_upload_descriptions WHERE file_id = ?2 AND user_id = ?4)",
        rusqlite::params![sql::join_lines(description), id, PENDING_DESCRIPTION, owner],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    conn.execute(
        "DELETE FROM pending_upload_descriptions WHERE file_id = ?1",
        [id],
    )?;
    Ok(true)
}

/// FB file flags (`FF_*`). Bits without a constant are preserved as-is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct FileFlags(pub u16);

impl FileFlags {
    /// No flags.
    pub const NONE: Self = Self(0);
    /// The entry is a file.
    pub const FILE: Self = Self(0x01);
    /// Listed but not present on disk.
    pub const OFFLINE: Self = Self(0x02);
    /// Deleted.
    pub const DELETED: Self = Self(0x04);
    /// A comment line.
    pub const COMMENT: Self = Self(0x08);
    /// Downloading does not count against the time limit.
    pub const NOTIME: Self = Self(0x10);
    /// Downloading does not count against the byte limit.
    pub const NOBYTES: Self = Self(0x20);
    /// The FILES.BBS line carried a download counter.
    pub const DLCTR: Self = Self(0x40);

    /// The raw bits.
    #[must_use]
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Whether every bit of `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for FileFlags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for FileFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAnd for FileFlags {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

/// A file area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileArea {
    /// Row id.
    pub id: FileAreaId,
    /// The area tag from the configuration (case-insensitive).
    pub tag: String,
}

/// A file's catalogue record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileData {
    /// The filename.
    pub name: String,
    /// Size in bytes, when known.
    pub size: Option<u64>,
    /// The file's own date.
    pub file_date: Option<DateTime>,
    /// When it was uploaded.
    pub upload_date: Option<DateTime>,
    /// Who uploaded it.
    pub uploader: Option<String>,
    /// Description lines.
    pub description: Vec<String>,
    /// Times downloaded.
    pub download_count: u32,
    /// `FF_*` flags.
    pub flags: FileFlags,
    /// Download password.
    pub password: Option<String>,
    /// Directory holding the file when it is not the area's download path.
    pub path: Option<String>,
    /// Access-control string.
    pub access: Option<String>,
}

/// One line of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryData {
    /// A file.
    File(FileData),
    /// A comment or header line, with its `FF_*` flags (normally [`FileFlags::COMMENT`]).
    Comment {
        /// The text as it appears in FILES.BBS.
        text: String,
        /// Flags.
        flags: FileFlags,
    },
}

impl EntryData {
    /// A comment line with the [`FileFlags::COMMENT`] flag.
    #[must_use]
    pub fn comment(text: impl Into<String>) -> Self {
        Self::Comment {
            text: text.into(),
            flags: FileFlags::COMMENT,
        }
    }

    /// The file record, if this is a file.
    #[must_use]
    pub const fn as_file(&self) -> Option<&FileData> {
        match self {
            Self::File(file) => Some(file),
            Self::Comment { .. } => None,
        }
    }
}

/// A stored listing entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Row id.
    pub id: FileId,
    /// The area it belongs to.
    pub area_id: FileAreaId,
    /// Order within the listing.
    pub position: u32,
    /// The content.
    pub data: EntryData,
}

/// A file found by [`locate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    /// The area's tag.
    pub area_tag: String,
    /// The entry; always a file.
    pub entry: Entry,
}

// ---------------------------------------------------------------------------------------
// Areas

/// Creates a file area.
///
/// # Errors
///
/// Returns [`Error::Conflict`] if the tag exists, or [`Error::Sqlite`].
pub fn create_area(conn: &Connection, tag: &str) -> Result<FileAreaId> {
    if area_by_tag(conn, tag)?.is_some() {
        return Err(Error::Conflict {
            what: "file area tag",
            value: tag.to_owned(),
        });
    }
    conn.execute("INSERT INTO file_areas (tag) VALUES (?1)", [tag])?;
    Ok(conn.last_insert_rowid())
}

/// Returns the id of the area with `tag`, creating it if needed.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn ensure_area(conn: &Connection, tag: &str) -> Result<FileAreaId> {
    match area_by_tag(conn, tag)? {
        Some(area) => Ok(area.id),
        None => create_area(conn, tag),
    }
}

/// Fetches an area by tag (case-insensitive).
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn area_by_tag(conn: &Connection, tag: &str) -> Result<Option<FileArea>> {
    Ok(conn
        .prepare_cached("SELECT id, tag FROM file_areas WHERE tag = ?1")?
        .query_row([tag], area_from_row)
        .optional()?)
}

/// Lists all areas in tag order.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn list_areas(conn: &Connection) -> Result<Vec<FileArea>> {
    let mut stmt = conn.prepare_cached("SELECT id, tag FROM file_areas ORDER BY tag")?;
    let rows = stmt.query_map([], area_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Deletes an area with its listing; queued downloads of its files are dropped.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the area does not exist.
pub fn delete_area(conn: &Connection, id: FileAreaId) -> Result<()> {
    if conn.execute("DELETE FROM file_areas WHERE id = ?1", [id])? == 0 {
        return Err(Error::NotFound("file area"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Listings

/// Appends an entry to the end of the area's listing.
///
/// # Errors
///
/// Returns [`Error::Invalid`] for an empty filename, or [`Error::Sqlite`] (including a
/// foreign-key error for an unknown area).
pub fn append(conn: &Connection, area_id: FileAreaId, data: &EntryData) -> Result<Entry> {
    let position = last_position(conn, area_id)?
        .checked_add(1)
        .ok_or(Error::Invalid {
            field: "position",
            reason: "listing is full".into(),
        })?;
    insert_row(conn, area_id, position, data)
}

/// Inserts an entry at `position` (1-based), moving later entries down. A position past
/// the end appends.
///
/// # Errors
///
/// As [`append`].
pub fn insert_at(
    conn: &Connection,
    area_id: FileAreaId,
    position: u32,
    data: &EntryData,
) -> Result<Entry> {
    let position = position.max(1);
    let later: Vec<(FileId, u32)> = conn
        .prepare_cached(
            "SELECT id, position FROM files WHERE area_id = ?1 AND position >= ?2
             ORDER BY position DESC",
        )?
        .query_map(params![area_id, position], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut shift = conn.prepare_cached("UPDATE files SET position = ?2 WHERE id = ?1")?;
    // Highest first, so each row moves into a slot that is already free.
    for (id, old) in later {
        shift.execute(params![id, old + 1])?;
    }
    insert_row(conn, area_id, position, data)
}

/// Replaces the area's whole listing, e.g. after re-reading FILES.BBS. Entries are numbered
/// `1..=n` and queued downloads of the old entries are dropped.
///
/// # Errors
///
/// As [`append`].
pub fn replace_listing(
    conn: &Connection,
    area_id: FileAreaId,
    entries: &[EntryData],
) -> Result<()> {
    conn.execute("DELETE FROM files WHERE area_id = ?1", [area_id])?;
    for (position, data) in (1u32..).zip(entries) {
        insert_row(conn, area_id, position, data)?;
    }
    Ok(())
}

/// Replaces an entry's content, keeping its position.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if the entry does not exist, or as [`append`].
pub fn update(conn: &Connection, id: FileId, data: &EntryData) -> Result<()> {
    let params = bind(data)?;
    let query = format!("UPDATE files SET {} WHERE id = :id", sql::set_list(&params));
    let mut params = params;
    params.push((":id", id.into()));
    if sql::execute_named(conn, &query, &params)? == 0 {
        return Err(Error::NotFound("file entry"));
    }
    Ok(())
}

/// Removes an entry. Returns whether it existed. Later positions are not renumbered.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn remove(conn: &Connection, id: FileId) -> Result<bool> {
    Ok(conn.execute("DELETE FROM files WHERE id = ?1", [id])? > 0)
}

/// Fetches an entry by id.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn entry(conn: &Connection, id: FileId) -> Result<Option<Entry>> {
    Ok(conn
        .prepare_cached("SELECT * FROM files WHERE id = ?1")?
        .query_row([id], entry_from_row)
        .optional()?)
}

/// The area's listing in order.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn listing(conn: &Connection, area_id: FileAreaId) -> Result<Vec<Entry>> {
    let mut stmt =
        conn.prepare_cached("SELECT * FROM files WHERE area_id = ?1 ORDER BY position")?;
    let rows = stmt.query_map([area_id], entry_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Finds a file in the area by exact name (case-insensitive).
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn find(conn: &Connection, area_id: FileAreaId, name: &str) -> Result<Option<Entry>> {
    Ok(conn
        .prepare_cached(
            "SELECT * FROM files WHERE area_id = ?1 AND name = ?2 ORDER BY position LIMIT 1",
        )?
        .query_row(params![area_id, name], entry_from_row)
        .optional()?)
}

/// Adds one to a file's download count.
///
/// # Errors
///
/// Returns [`Error::NotFound`] if no file has that id.
pub fn record_download(conn: &Connection, id: FileId) -> Result<()> {
    let changed = conn.execute(
        "UPDATE files SET download_count = download_count + 1
         WHERE id = ?1 AND name IS NOT NULL",
        [id],
    )?;
    if changed == 0 {
        return Err(Error::NotFound("file entry"));
    }
    Ok(())
}

/// Finds files in every area whose names match a DOS wildcard pattern (`*` and `?`,
/// case-insensitive), in area-tag then listing order. Deleted files are skipped.
///
/// A pattern with a literal prefix (e.g. `MAX*.ZIP`) is answered from the filename index.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn locate(conn: &Connection, pattern: &str) -> Result<Vec<Located>> {
    let like = dos_wildcard_to_like(pattern);
    let mut stmt = conn.prepare_cached(LOCATE_SQL)?;
    let rows = stmt.query_map(params![like, FileFlags::DELETED.bits()], |row| {
        Ok(Located {
            area_tag: row.get("area_tag")?,
            entry: entry_from_row(row)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The query [`locate`] runs; public so tests can check its plan.
pub const LOCATE_SQL: &str = "SELECT f.*, a.tag AS area_tag FROM files f
     JOIN file_areas a ON a.id = f.area_id
     WHERE f.name LIKE ?1 ESCAPE '\\' AND f.flags & ?2 = 0
     ORDER BY a.tag, f.position";

/// Converts a DOS wildcard pattern to a `LIKE` pattern with `\` as the escape character.
/// `*.*` matches everything, as in DOS.
#[must_use]
pub fn dos_wildcard_to_like(pattern: &str) -> String {
    if pattern == "*.*" {
        return "%".to_owned();
    }
    let mut like = String::with_capacity(pattern.len() + 2);
    for ch in pattern.chars() {
        match ch {
            '*' => like.push('%'),
            '?' => like.push('_'),
            '%' | '_' | '\\' => {
                like.push('\\');
                like.push(ch);
            }
            _ => like.push(ch),
        }
    }
    like
}

// ---------------------------------------------------------------------------------------
// Download queue

/// Queues a file for the user to download. Queuing twice keeps the original order.
///
/// # Errors
///
/// Returns [`Error::Sqlite`], including a foreign-key error for an unknown user or file.
pub fn queue_download(conn: &Connection, user_id: UserId, file_id: FileId) -> Result<()> {
    conn.prepare_cached(
        "INSERT OR IGNORE INTO file_queue (user_id, file_id, queued_seq)
         SELECT ?1, ?2, coalesce(max(queued_seq), 0) + 1 FROM file_queue WHERE user_id = ?1",
    )?
    .execute(params![user_id, file_id])?;
    Ok(())
}

/// Removes a file from the user's queue. Returns whether it was queued.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn unqueue_download(conn: &Connection, user_id: UserId, file_id: FileId) -> Result<bool> {
    Ok(conn.execute(
        "DELETE FROM file_queue WHERE user_id = ?1 AND file_id = ?2",
        params![user_id, file_id],
    )? > 0)
}

/// Empties the user's queue.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn clear_queue(conn: &Connection, user_id: UserId) -> Result<()> {
    conn.execute("DELETE FROM file_queue WHERE user_id = ?1", [user_id])?;
    Ok(())
}

/// The user's queued files in the order they were queued.
///
/// # Errors
///
/// Returns [`Error::Sqlite`].
pub fn queued_downloads(conn: &Connection, user_id: UserId) -> Result<Vec<Located>> {
    let mut stmt = conn.prepare_cached(
        "SELECT f.*, a.tag AS area_tag FROM file_queue q
         JOIN files f ON f.id = q.file_id
         JOIN file_areas a ON a.id = f.area_id
         WHERE q.user_id = ?1 ORDER BY q.queued_seq",
    )?;
    let rows = stmt.query_map([user_id], |row| {
        Ok(Located {
            area_tag: row.get("area_tag")?,
            entry: entry_from_row(row)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ---------------------------------------------------------------------------------------
// Row mapping

fn last_position(conn: &Connection, area_id: FileAreaId) -> Result<u32> {
    Ok(conn
        .prepare_cached("SELECT coalesce(max(position), 0) FROM files WHERE area_id = ?1")?
        .query_row([area_id], |row| row.get(0))?)
}

fn insert_row(
    conn: &Connection,
    area_id: FileAreaId,
    position: u32,
    data: &EntryData,
) -> Result<Entry> {
    let mut params = bind(data)?;
    params.push((":area_id", area_id.into()));
    params.push((":position", position.into()));
    let (cols, placeholders) = sql::insert_lists(&params);
    sql::execute_named(
        conn,
        &format!("INSERT INTO files ({cols}) VALUES ({placeholders})"),
        &params,
    )?;
    Ok(Entry {
        id: conn.last_insert_rowid(),
        area_id,
        position,
        data: data.clone(),
    })
}

fn bind(data: &EntryData) -> Result<Vec<(&'static str, Value)>> {
    Ok(match data {
        EntryData::File(file) => {
            if file.name.is_empty() {
                return Err(Error::Invalid {
                    field: "name",
                    reason: "a file entry needs a filename".into(),
                });
            }
            let size = file
                .size
                .map(i64::try_from)
                .transpose()
                .map_err(|_| Error::Invalid {
                    field: "size",
                    reason: "too large".into(),
                })?;
            vec![
                (":name", file.name.clone().into()),
                (":size", size.into()),
                (":file_date", sql::dt(file.file_date)),
                (":upload_date", sql::dt(file.upload_date)),
                (":uploader", file.uploader.clone().into()),
                (":description", sql::join_lines(&file.description).into()),
                (":download_count", file.download_count.into()),
                (":flags", file.flags.bits().into()),
                (":password", file.password.clone().into()),
                (":path", file.path.clone().into()),
                (":access", file.access.clone().into()),
            ]
        }
        EntryData::Comment { text, flags } => vec![
            (":name", Value::Null),
            (":size", Value::Null),
            (":file_date", Value::Null),
            (":upload_date", Value::Null),
            (":uploader", Value::Null),
            (":description", text.clone().into()),
            (":download_count", 0.into()),
            (":flags", flags.bits().into()),
            (":password", Value::Null),
            (":path", Value::Null),
            (":access", Value::Null),
        ],
    })
}

fn area_from_row(row: &Row<'_>) -> rusqlite::Result<FileArea> {
    Ok(FileArea {
        id: row.get("id")?,
        tag: row.get("tag")?,
    })
}

fn entry_from_row(row: &Row<'_>) -> rusqlite::Result<Entry> {
    let flags = FileFlags(row.get("flags")?);
    let description: String = row.get("description")?;
    let data = match row.get::<_, Option<String>>("name")? {
        None => EntryData::Comment {
            text: description,
            flags,
        },
        Some(name) => {
            let idx = row.as_ref().column_index("size")?;
            let size = row
                .get::<_, Option<i64>>(idx)?
                .map(|size| {
                    u64::try_from(size).map_err(|e| {
                        rusqlite::Error::FromSqlConversionFailure(idx, Type::Integer, Box::new(e))
                    })
                })
                .transpose()?;
            EntryData::File(FileData {
                name,
                size,
                file_date: sql::get_dt(row, "file_date")?,
                upload_date: sql::get_dt(row, "upload_date")?,
                uploader: row.get("uploader")?,
                description: sql::split_lines(&description),
                download_count: row.get("download_count")?,
                flags,
                password: row.get("password")?,
                path: row.get("path")?,
                access: row.get("access")?,
            })
        }
    };
    Ok(Entry {
        id: row.get("id")?,
        area_id: row.get("area_id")?,
        position: row.get("position")?,
        data,
    })
}
