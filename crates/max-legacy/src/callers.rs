//! The caller log `CALLERS.BBS`, per-node `BBSTATnn.BBS` and `LASTUSnn.BBS`
//! (see `docs/v3-reference/callers-stats.md`).

use max_core::timestamp::DosStamp;

use crate::read::{i16_at, i32_at, stamp_at, str_field, u8_at, u16_at, u32_at};
use crate::users::User;
use crate::{Diagnostic, LegacyError};

/// The size of a `CALLERS.BBS` record.
pub const CALL_RECORD_LEN: usize = 128;
/// The size of `BBSTATnn.BBS`.
pub const BBSTAT_LEN: usize = 67;

/// `CallRecord::flags` bits.
pub mod call_flags {
    /// Lost carrier.
    pub const LOST_CARRIER: u16 = 0x0001;
    /// Ejected by the sysop or the system.
    pub const EJECTED: u16 = 0x0002;
    /// Paged the sysop outside paging hours.
    pub const PAGED_AFTER_HOURS: u16 = 0x0004;
    /// Tried to exceed the download limit.
    pub const DOWNLOAD_LIMIT: u16 = 0x0008;
    /// Subscription expired.
    pub const EXPIRED: u16 = 0x0010;
    /// Hit the time limit.
    pub const TIME_LIMIT: u16 = 0x0020;
    /// Was made a "nerd".
    pub const NERD: u16 = 0x0040;
    /// Failed a barricade password.
    pub const BARRICADE: u16 = 0x0080;
    /// Completed logon.
    pub const LOGGED_ON: u16 = 0x8000;
}

/// One `CALLERS.BBS` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRecord {
    /// Name or alias as shown.
    pub name: String,
    /// City.
    pub city: String,
    /// Logon time.
    pub login: DosStamp,
    /// Logoff time.
    pub logoff: DosStamp,
    /// Node number.
    pub task: u16,
    /// [`call_flags`] bits.
    pub flags: u16,
    /// Privilege at logon.
    pub logon_priv: u16,
    /// Privilege at logoff.
    pub logoff_priv: u16,
    /// Keys at logon.
    pub logon_xkeys: u32,
    /// Keys at logoff.
    pub logoff_xkeys: u32,
    /// Files uploaded.
    pub files_up: u16,
    /// Files downloaded.
    pub files_down: u16,
    /// Kilobytes uploaded.
    pub kb_up: u16,
    /// Kilobytes downloaded.
    pub kb_down: u16,
    /// The user's call count, including this call.
    pub calls: u16,
    /// Messages read.
    pub read: u16,
    /// Messages posted.
    pub posted: u16,
    /// Times the caller paged the sysop.
    pub paged: u16,
    /// Minutes added (or removed) during the call.
    pub added: i16,
}

impl CallRecord {
    /// Decodes one record.
    ///
    /// # Errors
    ///
    /// Returns [`LegacyError::Truncated`] when `record` is shorter than [`CALL_RECORD_LEN`].
    pub fn parse(record: &[u8]) -> Result<Self, LegacyError> {
        Ok(Self {
            name: str_field(record, 0, 36)?,
            city: str_field(record, 36, 36)?,
            login: stamp_at(record, 72)?,
            logoff: stamp_at(record, 76)?,
            task: u16_at(record, 80)?,
            flags: u16_at(record, 82)?,
            logon_priv: u16_at(record, 84)?,
            logoff_priv: u16_at(record, 86)?,
            logon_xkeys: u32_at(record, 88)?,
            logoff_xkeys: u32_at(record, 92)?,
            files_up: u16_at(record, 96)?,
            files_down: u16_at(record, 98)?,
            kb_up: u16_at(record, 100)?,
            kb_down: u16_at(record, 102)?,
            calls: u16_at(record, 104)?,
            read: u16_at(record, 106)?,
            posted: u16_at(record, 108)?,
            paged: u16_at(record, 110)?,
            added: i16_at(record, 112)?,
        })
    }
}

/// A decoded `CALLERS.BBS`.
#[derive(Debug, Clone, Default)]
pub struct CallerLog {
    /// Calls, oldest first.
    pub calls: Vec<CallRecord>,
    /// A truncated final record (an interrupted append).
    pub diagnostics: Vec<Diagnostic>,
}

/// Decodes `CALLERS.BBS`. A trailing partial record is reported and skipped.
pub fn read_callers(data: &[u8]) -> CallerLog {
    let mut log = CallerLog::default();
    let (records, tail) = data.as_chunks::<CALL_RECORD_LEN>();
    log.calls = records
        .iter()
        .filter_map(|record| CallRecord::parse(record).ok())
        .collect();
    if !tail.is_empty() {
        log.diagnostics.push(Diagnostic::at(
            data.len() - tail.len(),
            format!("truncated final record of {} bytes skipped", tail.len()),
        ));
    }
    log
}

/// `BBSTATnn.BBS`: one node's running statistics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bbstat {
    /// Structure version (1).
    pub version: u8,
    /// Total callers.
    pub num_callers: u32,
    /// Offset into the quotes file.
    pub quote_pos: u32,
    /// Messages written.
    pub msgs_written: u32,
    /// Unix seconds when the statistics began.
    pub online_date: i32,
    /// Total downloads.
    pub total_dl: u32,
    /// Total uploads.
    pub total_ul: u32,
    /// Callers on [`Bbstat::date`].
    pub today_callers: i16,
    /// The day `today_callers` counts.
    pub date: DosStamp,
    /// Name of the last caller.
    pub last_user: String,
}

impl Bbstat {
    /// Decodes `BBSTATnn.BBS`. Extra bytes after the 67-byte structure are ignored.
    ///
    /// # Errors
    ///
    /// Returns [`LegacyError::Truncated`] when `data` is shorter than [`BBSTAT_LEN`].
    pub fn parse(data: &[u8]) -> Result<Self, LegacyError> {
        Ok(Self {
            version: u8_at(data, 0)?,
            num_callers: u32_at(data, 1)?,
            quote_pos: u32_at(data, 5)?,
            msgs_written: u32_at(data, 9)?,
            online_date: i32_at(data, 13)?,
            total_dl: u32_at(data, 17)?,
            total_ul: u32_at(data, 21)?,
            today_callers: i16_at(data, 25)?,
            date: stamp_at(data, 27)?,
            last_user: str_field(data, 31, 36)?,
        })
    }
}

/// Decodes `LASTUSnn.BBS` or `LASTUSER.BBS`, a copy of one `USER.BBS` record.
///
/// # Errors
///
/// As [`User::parse`].
pub fn read_last_user(data: &[u8]) -> Result<User, LegacyError> {
    User::parse(data)
}

/// The per-node statistics file name, `bbstat<nn>.bbs` with `<nn>` in lower-case hex.
pub fn bbstat_file_name(node: u8) -> String {
    format!("bbstat{node:02x}.bbs")
}

/// The per-node last-user file name, `lastus<nn>.bbs` with `<nn>` in lower-case hex.
pub fn lastus_file_name(node: u8) -> String {
    format!("lastus{node:02x}.bbs")
}
