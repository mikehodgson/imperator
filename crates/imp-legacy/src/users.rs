//! `USER.BBS` and `USER.IDX` (`docs/v3-reference/user-file.md`).
//!
//! `USER.BBS` is an array of 460-byte records with no header. The record number is the user's
//! position in the file; `lastread_ptr` is a separate slot number into the last-read files (see
//! [`crate::lastread`]). `USER.IDX` holds a name hash and an alias hash per record and is only an
//! accelerator: when it disagrees with `USER.BBS`, trust `USER.BBS`.

use imp_core::timestamp::DosStamp;

use crate::read::{
    array, i8_at, i32_at, raw_field, slice, stamp_at, str_field, u8_at, u16_at, u32_at,
};
use crate::{Diagnostic, LegacyError, max_hash, max_hash_str};

/// Size of one `USER.BBS` record.
pub const USER_RECORD_LEN: usize = 460;
/// The `struct_len` value of a 460-byte record (the length divided by 20).
pub const USER_STRUCT_LEN: u8 = 23;
/// Size of one `USER.IDX` entry.
pub const USER_INDEX_ENTRY_LEN: usize = 8;

/// Bits of [`User::bits`].
pub mod bits {
    /// Hotkeys.
    pub const HOTKEYS: u8 = 0x01;
    /// Not available for chat.
    pub const NO_CHAT: u8 = 0x02;
    /// Full-screen reader.
    pub const FS_READER: u8 = 0x04;
    /// "Nerd": yells make no noise at the console.
    pub const NERD: u8 = 0x08;
    /// Hidden from the user list.
    pub const HIDDEN: u8 = 0x10;
    /// Can receive raw tabs.
    pub const RAW_TABS: u8 = 0x20;
    /// `pwd` holds an MD5 digest (`BITS_ENCRYPT`).
    pub const ENCRYPTED: u8 = 0x40;
    /// RIP graphics.
    pub const RIP: u8 = 0x80;
}

/// Bits of [`User::bits2`].
pub mod bits2 {
    /// The last logon attempt failed.
    pub const BAD_LOGON: u16 = 0x0001;
    /// Can receive high-bit (IBM) characters.
    pub const IBM_CHARS: u16 = 0x0002;
    /// Uses the line editor rather than the full-screen editor.
    pub const LINE_EDITOR: u16 = 0x0008;
    /// Wants "More?" prompts.
    pub const MORE: u16 = 0x0010;
    /// Has configured their profile.
    pub const CONFIGURED: u16 = 0x0040;
    /// Send form feed / clear screen.
    pub const CLEAR_SCREEN: u16 = 0x0080;
}

/// Bits of [`User::delflag`].
pub mod delflag {
    /// Deleted; the record stays until a purge.
    pub const DELETED: u16 = 0x0001;
    /// Never purge.
    pub const PERMANENT: u16 = 0x0002;
}

/// A stored password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Password {
    /// The unsalted MD5 digest of the lower-cased password (`bits` has [`bits::ENCRYPTED`]).
    Md5([u8; 16]),
    /// A plaintext password, decoded from CP437.
    Plain(String),
}

/// One `USER.BBS` record. Field names follow the Maximus `_usr` structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    /// Real name.
    pub name: String,
    /// City.
    pub city: String,
    /// Alias (handle).
    pub alias: String,
    /// Voice phone.
    pub phone: String,
    /// Slot in the per-area last-read files.
    pub lastread_ptr: u16,
    /// Minutes left; only meaningful while the user is handed to an external program.
    pub time_remaining: u16,
    /// Password, plaintext or MD5 according to [`bits::ENCRYPTED`].
    pub password: Password,
    /// Total previous calls.
    pub times: u16,
    /// Help level.
    pub help: u8,
    /// Group; unused by Maximus.
    pub group: u16,
    /// Video mode: 0 TTY, 1 ANSI, 2 AVATAR, 3 RIP.
    pub video: u8,
    /// NULs sent after CR.
    pub nulls: u8,
    /// Flag set 1; see [`bits`].
    pub bits: u8,
    /// Year of birth, or 0.
    pub dob_year: u16,
    /// Flag set 2; see [`bits2`].
    pub bits2: u16,
    /// Obsolete Maximus 2.x privilege.
    pub max2priv: u16,
    /// Data or business phone.
    pub data_phone: String,
    /// Record length divided by 20; 23 in a well-formed file.
    pub struct_len: u8,
    /// Minutes online today.
    pub time: u16,
    /// Deletion flags; see [`delflag`].
    pub delflag: u16,
    /// Messages posted.
    pub msgs_posted: u32,
    /// Messages read.
    pub msgs_read: u32,
    /// Screen columns.
    pub width: u8,
    /// Screen rows.
    pub len: u8,
    /// NetMail credit, in cents.
    pub credit: u16,
    /// NetMail debit, in cents.
    pub debit: u16,
    /// Privilege to demote to on expiry.
    pub xp_priv: u16,
    /// Expiry date; zero means none.
    pub xp_date: DosStamp,
    /// Minutes until expiry.
    pub xp_mins: u32,
    /// Expiry flags: 0x01 by date, 0x02 by minutes, 0x04 demote, 0x08 hang up.
    pub xp_flag: u8,
    /// 0 unknown, 1 male, 2 female.
    pub sex: u8,
    /// Last call.
    pub ludate: DosStamp,
    /// Keys: bit 0 is key 1 … bit 7 key 8, bit 8 key A … bit 31 key X.
    pub xkeys: u32,
    /// Language index.
    pub lang: u8,
    /// Default protocol; negative means built-in or none.
    pub def_proto: i8,
    /// KB uploaded, all calls.
    pub up: u32,
    /// KB downloaded, all calls.
    pub down: u32,
    /// KB downloaded today.
    pub downtoday: i32,
    /// Calls today.
    pub call: u16,
    /// Default archiver index.
    pub compress: u8,
    /// The real `delflag`, saved while the user is in a door.
    pub df_save: u8,
    /// Unused.
    pub extra: u32,
    /// First call.
    pub date_1stcall: DosStamp,
    /// Last password change.
    pub date_pwd_chg: DosStamp,
    /// Files uploaded.
    pub nup: u32,
    /// Files downloaded.
    pub ndown: u32,
    /// Files downloaded today.
    pub ndowntoday: i32,
    /// Minutes credited today.
    pub time_added: u16,
    /// Current message area name.
    pub msg_area: String,
    /// Current file area name.
    pub file_area: String,
    /// Day of birth, or 0.
    pub dob_day: u8,
    /// Month of birth, or 0.
    pub dob_month: u8,
    /// Point credit.
    pub point_credit: u32,
    /// Point debit.
    pub point_debit: u32,
    /// Last new-files scan.
    pub date_newfile: DosStamp,
    /// Privilege level (`priv` in Maximus).
    pub privilege: u16,
}

impl User {
    /// Decodes one record from the first [`USER_RECORD_LEN`] bytes of `record`.
    ///
    /// # Errors
    ///
    /// Returns [`LegacyError::Truncated`] when `record` is shorter than a record.
    pub fn parse(record: &[u8]) -> Result<Self, LegacyError> {
        let r = slice(record, 0, USER_RECORD_LEN)?;
        let bits = u8_at(r, 135)?;
        let password = if bits & bits::ENCRYPTED == 0 {
            Password::Plain(str_field(r, 112, 16)?)
        } else {
            Password::Md5(array(r, 112)?)
        };
        Ok(Self {
            name: str_field(r, 0, 36)?,
            city: str_field(r, 36, 36)?,
            alias: str_field(r, 72, 21)?,
            phone: str_field(r, 93, 15)?,
            lastread_ptr: u16_at(r, 108)?,
            time_remaining: u16_at(r, 110)?,
            password,
            times: u16_at(r, 128)?,
            help: u8_at(r, 130)?,
            group: u16_at(r, 131)?,
            video: u8_at(r, 133)?,
            nulls: u8_at(r, 134)?,
            bits,
            dob_year: u16_at(r, 136)?,
            bits2: u16_at(r, 138)?,
            max2priv: u16_at(r, 140)?,
            data_phone: str_field(r, 142, 19)?,
            struct_len: u8_at(r, 161)?,
            time: u16_at(r, 162)?,
            delflag: u16_at(r, 164)?,
            msgs_posted: u32_at(r, 166)?,
            msgs_read: u32_at(r, 170)?,
            width: u8_at(r, 174)?,
            len: u8_at(r, 175)?,
            credit: u16_at(r, 176)?,
            debit: u16_at(r, 178)?,
            xp_priv: u16_at(r, 180)?,
            xp_date: stamp_at(r, 182)?,
            xp_mins: u32_at(r, 186)?,
            xp_flag: u8_at(r, 190)?,
            sex: u8_at(r, 191)?,
            ludate: stamp_at(r, 192)?,
            xkeys: u32_at(r, 196)?,
            lang: u8_at(r, 200)?,
            def_proto: i8_at(r, 201)?,
            up: u32_at(r, 202)?,
            down: u32_at(r, 206)?,
            downtoday: i32_at(r, 210)?,
            call: u16_at(r, 232)?,
            compress: u8_at(r, 234)?,
            df_save: u8_at(r, 235)?,
            extra: u32_at(r, 236)?,
            date_1stcall: stamp_at(r, 240)?,
            date_pwd_chg: stamp_at(r, 244)?,
            nup: u32_at(r, 248)?,
            ndown: u32_at(r, 252)?,
            ndowntoday: i32_at(r, 256)?,
            time_added: u16_at(r, 260)?,
            msg_area: str_field(r, 262, 64)?,
            file_area: str_field(r, 326, 64)?,
            dob_day: u8_at(r, 390)?,
            dob_month: u8_at(r, 391)?,
            point_credit: u32_at(r, 392)?,
            point_debit: u32_at(r, 396)?,
            date_newfile: stamp_at(r, 400)?,
            privilege: u16_at(r, 404)?,
        })
    }

    /// Whether the user is marked deleted and awaiting a purge.
    pub const fn is_deleted(&self) -> bool {
        self.delflag & delflag::DELETED != 0
    }

    /// Whether the user must never be purged.
    pub const fn is_permanent(&self) -> bool {
        self.delflag & delflag::PERMANENT != 0
    }

    /// The `USER.IDX` entry this record should have.
    pub fn index_entry(&self) -> UserIndexEntry {
        UserIndexEntry {
            name_hash: max_hash_str(&self.name),
            alias_hash: max_hash_str(&self.alias),
        }
    }
}

/// A decoded `USER.BBS`.
#[derive(Debug, Clone, Default)]
pub struct UserFile {
    /// Every whole record; the position is the record number.
    pub users: Vec<User>,
    /// Records with an unexpected `struct_len`, and a truncated final record.
    pub diagnostics: Vec<Diagnostic>,
}

/// Decodes `USER.BBS`.
///
/// Like Maximus, the reader steps through the file at a fixed 460-byte stride and does not trust
/// `struct_len`. A trailing partial record is reported and skipped.
pub fn read_user_file(data: &[u8]) -> UserFile {
    let mut file = UserFile::default();
    let (records, tail) = data.as_chunks::<USER_RECORD_LEN>();
    for (number, record) in records.iter().enumerate() {
        let offset = number * USER_RECORD_LEN;
        match User::parse(record) {
            Ok(user) => {
                if user.struct_len != USER_STRUCT_LEN {
                    file.diagnostics.push(Diagnostic::at(
                        offset,
                        format!(
                            "record {number} has struct_len {}, expected {USER_STRUCT_LEN}",
                            user.struct_len
                        ),
                    ));
                }
                file.users.push(user);
            }
            Err(error) => file
                .diagnostics
                .push(Diagnostic::at(offset, error.to_string())),
        }
    }
    if !tail.is_empty() {
        file.diagnostics.push(Diagnostic::at(
            data.len() - tail.len(),
            format!("truncated final record of {} bytes skipped", tail.len()),
        ));
    }
    file
}

/// One `USER.IDX` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserIndexEntry {
    /// [`max_hash`] of the name.
    pub name_hash: u32,
    /// [`max_hash`] of the alias.
    pub alias_hash: u32,
}

/// Decodes `USER.IDX`. A trailing partial entry is ignored.
pub fn read_user_index(data: &[u8]) -> Vec<UserIndexEntry> {
    data.as_chunks::<USER_INDEX_ENTRY_LEN>()
        .0
        .iter()
        .map(|&[a, b, c, d, e, f, g, h]| UserIndexEntry {
            name_hash: u32::from_le_bytes([a, b, c, d]),
            alias_hash: u32::from_le_bytes([e, f, g, h]),
        })
        .collect()
}

/// Compares `USER.IDX` with the raw `USER.BBS` bytes and reports every disagreement.
///
/// Maximus rebuilds the index when the record counts differ, and always confirms a match against
/// `USER.BBS`; an importer can therefore ignore these diagnostics, but they are worth showing.
pub fn check_user_index(users: &[u8], index: &[UserIndexEntry]) -> Vec<Diagnostic> {
    let records = users.as_chunks::<USER_RECORD_LEN>().0;
    let mut diagnostics = Vec::new();
    if records.len() != index.len() {
        diagnostics.push(Diagnostic::new(format!(
            "USER.IDX has {} entries for {} USER.BBS records",
            index.len(),
            records.len()
        )));
    }
    for (number, (record, entry)) in records.iter().zip(index).enumerate() {
        let name = raw_field(record, 0, 36).map(max_hash);
        let alias = raw_field(record, 72, 21).map(max_hash);
        if name.ok() != Some(entry.name_hash) || alias.ok() != Some(entry.alias_hash) {
            diagnostics.push(Diagnostic::at(
                number * USER_INDEX_ENTRY_LEN,
                format!("USER.IDX entry {number} does not match its record"),
            ));
        }
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_records_are_errors() {
        assert!(User::parse(&[0; USER_RECORD_LEN - 1]).is_err());
    }

    #[test]
    fn struct_len_mismatch_is_reported_not_fatal() {
        let file = read_user_file(&[0; USER_RECORD_LEN]);
        assert_eq!(file.users.len(), 1);
        assert_eq!(file.diagnostics.len(), 1);
        assert_eq!(file.users[0].password, Password::Plain(String::new()));
    }

    #[test]
    fn index_count_mismatch_is_reported() {
        let mut record = [0; USER_RECORD_LEN];
        record[161] = USER_STRUCT_LEN;
        let diagnostics = check_user_index(&record, &[]);
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].message.contains("0 entries for 1"));
    }
}
