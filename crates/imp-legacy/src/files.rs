//! File areas: `FILES.BBS` and the FB-compiled `FILES.DAT`, `FILES.DMP`, `FILES.IDX` and
//! `MAXFILES.IDX` (see `docs/v3-reference/file-areas.md`).

use imp_core::timestamp::DosStamp;

use crate::read::{slice, stamp_at, str_field, u8_at, u16_at, u32_at, until_nul};
use crate::text::cp437;
use crate::{Diagnostic, LegacyError};

/// The size of an FDAT record.
pub const FDAT_LEN: usize = 64;
/// The size of an FIDX record.
pub const FIDX_LEN: usize = 16;
/// The longest file name FB keeps.
pub const MAX_NAME_LEN: usize = 12;

/// `FDAT.flag` bits.
pub mod flags {
    /// The entry is a file.
    pub const FILE: u16 = 0x01;
    /// Listed but not present on disk.
    pub const OFFLINE: u16 = 0x02;
    /// Deleted.
    pub const DELETED: u16 = 0x04;
    /// Comment line (unused by Maximus).
    pub const COMMENT: u16 = 0x08;
    /// Downloads do not count against time.
    pub const NOTIME: u16 = 0x10;
    /// Downloads do not count against the byte limit.
    pub const NOBYTES: u16 = 0x20;
    /// The listing line had a download counter.
    pub const DLCTR: u16 = 0x40;
}

/// One logical line of `FILES.BBS`, after continuation lines are joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListingLine {
    /// A file entry.
    File(ListedFile),
    /// A comment, header or blank line, without its line ending.
    Comment(String),
}

/// A file entry from `FILES.BBS`, interpreted as FB does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFile {
    /// Upper-case file name, at most [`MAX_NAME_LEN`] characters.
    pub name: String,
    /// The directory given before the name, including its trailing separator.
    pub path: Option<String>,
    /// The description, with any `/t` `/b` switches and download counter removed.
    pub description: String,
    /// [`flags::FILE`] plus any of [`flags::NOTIME`], [`flags::NOBYTES`] and
    /// [`flags::DLCTR`].
    pub flags: u16,
    /// The download counter, or 0.
    pub times_dl: u32,
}

/// Whether a raw line can start a file entry.
fn starts_entry(line: &[u8]) -> bool {
    line.first()
        .is_some_and(|&b| b > b' ' && b != b'-' && b < 127)
}

/// Joins a continuation line onto `entry` if `next` is one, as FB does.
fn continuation(next: &[u8]) -> Option<&[u8]> {
    let first = *next.first()?;
    if !(first.is_ascii_whitespace() || first == b'+') {
        return None;
    }
    let start = next.iter().position(|&b| b != b' ' && b != b'\t')?;
    matches!(next[start], b'|' | b'+').then(|| &next[start + 1..])
}

/// Parses `FILES.BBS`.
///
/// Every line is kept, in order: file entries become [`ListingLine::File`], everything else
/// [`ListingLine::Comment`]. A line that follows an entry and starts with whitespace or `+`,
/// with `|` or `+` as its first non-blank character, continues that entry's description.
pub fn parse_files_bbs(data: &[u8]) -> Vec<ListingLine> {
    let mut lines: Vec<&[u8]> = data
        .split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .collect();
    if data.ends_with(b"\n") {
        lines.pop();
    }

    let mut out = Vec::new();
    let mut iter = lines.into_iter().peekable();
    while let Some(line) = iter.next() {
        if !starts_entry(line) {
            out.push(ListingLine::Comment(cp437(line)));
            continue;
        }
        let mut joined = line.to_vec();
        while let Some(rest) = iter.peek().and_then(|next| continuation(next)) {
            if !rest.first().is_some_and(u8::is_ascii_whitespace) {
                joined.push(b' ');
            }
            joined.extend_from_slice(rest);
            iter.next();
        }
        out.push(ListingLine::File(parse_entry(&joined)));
    }
    out
}

fn parse_entry(line: &[u8]) -> ListedFile {
    let is_delim = |b: &u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let word_end = line.iter().position(is_delim).unwrap_or(line.len());
    let word = &line[..word_end];
    let rest = &line[word_end..];
    let mut desc = rest
        .iter()
        .position(|b| !is_delim(b))
        .map_or(&[][..], |i| &rest[i..]);

    let (path, name) = match word.iter().rposition(|&b| b == b'/' || b == b'\\') {
        Some(sep) => (Some(cp437(&word[..=sep])), &word[sep + 1..]),
        None => (None, word),
    };
    let name = &name[..name.len().min(MAX_NAME_LEN)];

    let mut flag = flags::FILE;
    if let Some(switches) = desc.strip_prefix(b"/") {
        let count = switches
            .iter()
            .take_while(|b| matches!(b.to_ascii_lowercase(), b't' | b'b'))
            .inspect(|b| {
                flag |= if b.eq_ignore_ascii_case(&b't') {
                    flags::NOTIME
                } else {
                    flags::NOBYTES
                };
            })
            .count();
        desc = &switches[count..];
        while let Some(rest) = desc.strip_prefix(b" ") {
            desc = rest;
        }
    }

    let mut times_dl = 0;
    let close = match desc.first() {
        Some(b'(') => Some(b')'),
        Some(b'[') => Some(b']'),
        Some(b'<') => Some(b'>'),
        _ => None,
    };
    if let Some(close) = close {
        let body = &desc[1..];
        let end = body
            .iter()
            .position(|&b| !(b == b' ' || b == b'\t' || b.is_ascii_digit()))
            .unwrap_or(body.len());
        if body.get(end) == Some(&close) {
            let digits: Vec<u8> = body[..end]
                .iter()
                .skip_while(|b| !b.is_ascii_digit())
                .take_while(|b| b.is_ascii_digit())
                .copied()
                .collect();
            times_dl = std::str::from_utf8(&digits)
                .ok()
                .and_then(|d| d.parse().ok())
                .unwrap_or(0);
            desc = &body[end + 1..];
            while let Some(rest) = desc.strip_prefix(b" ") {
                desc = rest;
            }
            flag |= flags::DLCTR;
        }
    }

    ListedFile {
        name: cp437(name).to_uppercase(),
        path,
        description: cp437(desc),
        flags: flag,
        times_dl,
    }
}

/// An FDAT record with its `FILES.DMP` strings resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRecord {
    /// File name.
    pub name: String,
    /// `struct_len` (64).
    pub struct_len: u8,
    /// [`flags`] bits.
    pub flag: u16,
    /// Access string.
    pub acs: Option<String>,
    /// Download count.
    pub times_dl: u32,
    /// The file's own date.
    pub fdate: DosStamp,
    /// Upload date.
    pub udate: DosStamp,
    /// Size in bytes.
    pub fsize: u32,
    /// Uploader's name.
    pub uploader: Option<String>,
    /// Description.
    pub description: String,
    /// Explicit directory, when the file is not in the area directory.
    pub path: Option<String>,
    /// Download password.
    pub password: Option<String>,
}

/// A decoded `FILES.DAT`.
#[derive(Debug, Clone, Default)]
pub struct FileDat {
    /// Records in `FILES.BBS` order.
    pub records: Vec<FileRecord>,
    /// Bad `FILES.DMP` offsets and a truncated final record.
    pub diagnostics: Vec<Diagnostic>,
}

/// Reads a `FILES.DMP` string. Offset 0 means "absent".
///
/// # Errors
///
/// Returns [`LegacyError::Truncated`] when the offset or length runs past the end of `dmp`.
pub fn read_dmp_string(dmp: &[u8], offset: u32) -> Result<Option<String>, LegacyError> {
    if offset == 0 {
        return Ok(None);
    }
    let offset = offset as usize;
    let len = usize::from(u16_at(dmp, offset)?);
    Ok(Some(cp437(until_nul(slice(dmp, offset + 2, len)?))))
}

/// Decodes `FILES.DAT`, resolving strings from `FILES.DMP`.
///
/// A record whose strings cannot be resolved is kept with those strings empty and reported.
pub fn read_files_dat(dat: &[u8], dmp: &[u8]) -> FileDat {
    let mut out = FileDat::default();
    let (records, tail) = dat.as_chunks::<FDAT_LEN>();
    for (number, record) in records.iter().enumerate() {
        let mut string = |field: usize, name: &str| {
            let offset = u32_at(record, field).unwrap_or(0);
            read_dmp_string(dmp, offset).unwrap_or_else(|_| {
                out.diagnostics.push(Diagnostic::at(
                    number * FDAT_LEN + field,
                    format!("record {number}: {name} offset {offset} is outside FILES.DMP"),
                ));
                None
            })
        };
        let acs = string(16, "access string");
        let uploader = string(38, "uploader");
        let description = string(42, "description").unwrap_or_default();
        let path = string(46, "path");
        let password = string(50, "password");
        let fixed = || -> Result<_, LegacyError> {
            Ok((
                str_field(record, 0, 13)?,
                u8_at(record, 13)?,
                u16_at(record, 14)?,
                u32_at(record, 22)?,
                stamp_at(record, 26)?,
                stamp_at(record, 30)?,
                u32_at(record, 34)?,
            ))
        };
        // A 64-byte chunk always holds every fixed field.
        let Ok((name, struct_len, flag, times_dl, fdate, udate, fsize)) = fixed() else {
            continue;
        };
        out.records.push(FileRecord {
            name,
            struct_len,
            flag,
            acs,
            times_dl,
            fdate,
            udate,
            fsize,
            uploader,
            description,
            path,
            password,
        });
    }
    if !tail.is_empty() {
        out.diagnostics.push(Diagnostic::at(
            dat.len() - tail.len(),
            format!("truncated final record of {} bytes skipped", tail.len()),
        ));
    }
    out
}

/// An FIDX record from `FILES.IDX` or `MAXFILES.IDX`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileIndexEntry {
    /// File name (the field may fill all 12 bytes with no NUL).
    pub name: String,
    /// Area record number in the compiled area file.
    pub area: u16,
    /// Record number of the file's FDAT.
    pub position: u16,
}

/// Decodes `FILES.IDX` or `MAXFILES.IDX`. A trailing partial record is ignored.
pub fn read_file_index(data: &[u8]) -> Vec<FileIndexEntry> {
    data.as_chunks::<FIDX_LEN>()
        .0
        .iter()
        .map(|record| FileIndexEntry {
            name: cp437(until_nul(&record[..MAX_NAME_LEN])),
            area: u16::from_le_bytes([record[12], record[13]]),
            position: u16::from_le_bytes([record[14], record[15]]),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(line: &str) -> ListedFile {
        match parse_files_bbs(line.as_bytes()).remove(0) {
            ListingLine::File(file) => file,
            ListingLine::Comment(text) => panic!("comment: {text}"),
        }
    }

    #[test]
    fn switches_and_counters() {
        let f = file("a.zip /TB (  7) Desc");
        assert_eq!(
            f.flags,
            flags::FILE | flags::NOTIME | flags::NOBYTES | flags::DLCTR
        );
        assert_eq!(
            (f.times_dl, f.description.as_str(), f.name.as_str()),
            (7, "Desc", "A.ZIP")
        );
        let f = file("a.zip <> empty counter");
        assert_eq!((f.times_dl, f.flags & flags::DLCTR), (0, flags::DLCTR));
        let f = file("a.zip [12x] not a counter");
        assert_eq!(
            (f.times_dl, f.description.as_str()),
            (0, "[12x] not a counter")
        );
        assert_eq!(file("a.zip").description, "");
    }

    #[test]
    fn long_names_and_paths() {
        let f = file("c:/dl/averyverylongname.zip x");
        assert_eq!(f.name, "AVERYVERYLON");
        assert_eq!(f.path.as_deref(), Some("c:/dl/"));
    }

    #[test]
    fn continuations_join_with_one_space() {
        let lines = parse_files_bbs(b"A.ZIP one\r\n +two\r\n\t| three\r\n|four\r\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            ListingLine::File(ListedFile {
                name: "A.ZIP".into(),
                path: None,
                description: "one two three".into(),
                flags: flags::FILE,
                times_dl: 0,
            })
        );
        // Without leading blanks it starts a new entry, exactly as FB reads it.
        assert!(matches!(&lines[1], ListingLine::File(f) if f.name == "|FOUR"));
    }

    #[test]
    fn comment_lines() {
        let lines = parse_files_bbs(b"-- header\n\nnot\xb0ascii\n\xb0x\n");
        assert_eq!(lines.len(), 4);
        assert!(matches!(lines[0], ListingLine::Comment(_)));
        assert_eq!(lines[1], ListingLine::Comment(String::new()));
        assert!(matches!(lines[2], ListingLine::File(_)));
        assert!(matches!(lines[3], ListingLine::Comment(_)));
    }

    #[test]
    fn dmp_offsets_are_checked() {
        assert_eq!(read_dmp_string(b"\0\0\0", 0).ok(), Some(None));
        assert!(read_dmp_string(b"\0\0\0\x05\0ab", 3).is_err());
        assert_eq!(
            read_dmp_string(b"\0\0\0\x03\0ab\0", 3).ok(),
            Some(Some("ab".to_owned()))
        );
    }
}
