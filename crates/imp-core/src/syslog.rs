//! The Maximus-compatible system log (`Log File`, usually `MAX.LOG`).
//!
//! Every line has the Maximus layout documented in `docs/v3-reference/logging.md`:
//!
//! ```text
//! + 05 Jan 14:03:22 MAX  Mike Hodgson calling (1st call today)
//! ```
//!
//! The first character is the line's [`Priority`]. Whether a line is written depends on the
//! configured [`LogMode`] (`Log Mode Terse|Verbose|Trace|<n>` in `max.ctl`).

use std::fmt;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Mutex, PoisonError};

use jiff::ZonedDateTime;
use jiff::civil::DateTime;

/// The program tag that Maximus writes after the time. It carries a trailing space, so real
/// Maximus logs have two spaces between the tag and the message.
pub const DEFAULT_TAG: &str = "MAX ";

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The priority of a log line, written as its first character.
///
/// Each priority has a minimum [`LogMode`] at which it is written, except
/// [`Priority::Critical`] (always written) and [`Priority::Debug`] (written only when debug
/// logging is enabled).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Priority {
    /// `!` — errors and anything that must stay on record. Always written.
    Critical,
    /// `+` — key events such as logins and logoffs. Mode 1 and above.
    Important,
    /// `=` — routine events. Mode 2 (Terse) and above.
    Normal,
    /// `:` — user actions. Mode 3 and above.
    Verbose,
    /// `~` — extra detail. Mode 4 (Verbose) and above.
    Detail,
    /// `#` — tracing. Mode 5 and above.
    Trace,
    /// `$` — fine tracing. Mode 6 (Trace) and above.
    TraceDetail,
    /// Space — normally never written. Mode 7 and above.
    Quiet,
    /// `@` — debugging. Written only when debug logging is enabled.
    Debug,
}

impl Priority {
    /// All priorities, in decreasing order of importance.
    pub const ALL: [Self; 9] = [
        Self::Critical,
        Self::Important,
        Self::Normal,
        Self::Verbose,
        Self::Detail,
        Self::Trace,
        Self::TraceDetail,
        Self::Quiet,
        Self::Debug,
    ];

    /// The character written at the start of the line.
    pub const fn as_char(self) -> char {
        match self {
            Self::Critical => '!',
            Self::Important => '+',
            Self::Normal => '=',
            Self::Verbose => ':',
            Self::Detail => '~',
            Self::Trace => '#',
            Self::TraceDetail => '$',
            Self::Quiet => ' ',
            Self::Debug => '@',
        }
    }

    /// Parses a priority character, as found at the start of a Maximus log line.
    pub const fn from_char(c: char) -> Option<Self> {
        Some(match c {
            '!' => Self::Critical,
            '+' => Self::Important,
            '=' => Self::Normal,
            ':' => Self::Verbose,
            '~' => Self::Detail,
            '#' => Self::Trace,
            '$' => Self::TraceDetail,
            ' ' => Self::Quiet,
            '@' => Self::Debug,
            _ => return None,
        })
    }

    /// The minimum log mode at which this priority is written, or `None` when the mode does not
    /// matter (`Critical` is always written; `Debug` depends on the debug flag).
    pub const fn min_mode(self) -> Option<u8> {
        match self {
            Self::Critical | Self::Debug => None,
            Self::Important => Some(1),
            Self::Normal => Some(2),
            Self::Verbose => Some(3),
            Self::Detail => Some(4),
            Self::Trace => Some(5),
            Self::TraceDetail => Some(6),
            Self::Quiet => Some(7),
        }
    }

    /// The `tracing` level used when the line is mirrored as a tracing event.
    pub const fn tracing_level(self) -> tracing::Level {
        match self {
            Self::Critical => tracing::Level::ERROR,
            Self::Important | Self::Normal => tracing::Level::INFO,
            Self::Verbose | Self::Detail => tracing::Level::DEBUG,
            Self::Trace | Self::TraceDetail | Self::Quiet | Self::Debug => tracing::Level::TRACE,
        }
    }
}

impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_char())
    }
}

/// The `Log Mode` setting: a verbosity level from 0 upwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogMode(pub u8);

impl LogMode {
    /// `Log Mode Terse`.
    pub const TERSE: Self = Self(2);
    /// `Log Mode Verbose`.
    pub const VERBOSE: Self = Self(4);
    /// `Log Mode Trace`.
    pub const TRACE: Self = Self(6);

    /// Whether a line of the given priority is written in this mode.
    pub const fn allows(self, priority: Priority, debug: bool) -> bool {
        match priority {
            Priority::Debug => debug,
            _ => match priority.min_mode() {
                Some(min) => self.0 >= min,
                None => true,
            },
        }
    }
}

impl Default for LogMode {
    fn default() -> Self {
        Self::TERSE
    }
}

/// An unrecognised `Log Mode` value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown log mode `{0}` (expected Terse, Verbose, Trace, or a number)")]
pub struct ParseLogModeError(pub String);

impl FromStr for LogMode {
    type Err = ParseLogModeError;

    /// Parses `Terse`, `Verbose`, `Trace` (case-insensitive), or a decimal number.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim();
        if t.eq_ignore_ascii_case("terse") {
            Ok(Self::TERSE)
        } else if t.eq_ignore_ascii_case("verbose") {
            Ok(Self::VERBOSE)
        } else if t.eq_ignore_ascii_case("trace") {
            Ok(Self::TRACE)
        } else {
            t.parse::<u8>()
                .map(Self)
                .map_err(|_| ParseLogModeError(s.to_owned()))
        }
    }
}

/// The line terminator used when writing the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    /// `\n`.
    Lf,
    /// `\r\n`, as Maximus wrote on DOS, OS/2, and Windows.
    CrLf,
    /// `CrLf` on Windows, `Lf` elsewhere.
    #[default]
    Native,
}

impl LineEnding {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Native => {
                if cfg!(windows) {
                    "\r\n"
                } else {
                    "\n"
                }
            }
        }
    }
}

/// Settings for a [`SysLog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysLogOptions {
    /// Verbosity (`Log Mode`).
    pub mode: LogMode,
    /// Whether [`Priority::Debug`] lines are written.
    pub debug: bool,
    /// Program tag written after the time; see [`DEFAULT_TAG`].
    pub tag: String,
    /// Line terminator.
    pub line_ending: LineEnding,
}

impl Default for SysLogOptions {
    fn default() -> Self {
        Self {
            mode: LogMode::default(),
            debug: false,
            tag: DEFAULT_TAG.to_owned(),
            line_ending: LineEnding::default(),
        }
    }
}

/// Errors from [`SysLog`].
#[derive(Debug, thiserror::Error)]
pub enum SysLogError {
    /// The log file could not be opened.
    #[error("cannot open system log {path}: {source}")]
    Open {
        /// The log file path.
        path: PathBuf,
        /// The underlying I/O error.
        source: io::Error,
    },
    /// A line could not be written.
    #[error("cannot write to the system log: {0}")]
    Write(#[from] io::Error),
}

/// Formats one log line (without a line terminator) in the Maximus layout.
///
/// Control characters in `message` are replaced with spaces so a message can never forge an
/// extra log line.
pub fn format_line(priority: Priority, at: &DateTime, tag: &str, message: &str) -> String {
    let month = MONTHS[usize::from(at.month().unsigned_abs()) - 1];
    let clean: String = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!(
        "{} {:02} {} {:02}:{:02}:{:02} {} {}",
        priority.as_char(),
        at.day(),
        month,
        at.hour(),
        at.minute(),
        at.second(),
        tag,
        clean
    )
}

/// A thread-safe writer for the Maximus-format system log.
pub struct SysLog {
    sink: Mutex<Box<dyn Write + Send>>,
    options: SysLogOptions,
}

impl fmt::Debug for SysLog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SysLog")
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl SysLog {
    /// Opens (or creates) a log file for appending.
    ///
    /// # Errors
    ///
    /// Returns [`SysLogError::Open`] if the file cannot be opened.
    pub fn open(path: impl AsRef<Path>, options: SysLogOptions) -> Result<Self, SysLogError> {
        let path = path.as_ref();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|source| SysLogError::Open {
                path: path.to_owned(),
                source,
            })?;
        Ok(Self::new(file, options))
    }

    /// Wraps any writer (for example a buffer in tests).
    pub fn new(writer: impl Write + Send + 'static, options: SysLogOptions) -> Self {
        Self {
            sink: Mutex::new(Box::new(writer)),
            options,
        }
    }

    /// The options this log was created with.
    pub fn options(&self) -> &SysLogOptions {
        &self.options
    }

    /// Logs a message stamped with the current local time.
    ///
    /// # Errors
    ///
    /// Returns [`SysLogError::Write`] if the line cannot be written.
    pub fn log(&self, priority: Priority, message: &str) -> Result<(), SysLogError> {
        self.log_at(priority, &ZonedDateTime::now().datetime(), message)
    }

    /// Logs a message with an explicit timestamp.
    ///
    /// The message is also emitted as a `tracing` event (target `syslog`) at
    /// [`Priority::tracing_level`], whether or not the log mode lets it into the file. Each
    /// written line is flushed immediately.
    ///
    /// # Errors
    ///
    /// Returns [`SysLogError::Write`] if the line cannot be written.
    pub fn log_at(
        &self,
        priority: Priority,
        at: &DateTime,
        message: &str,
    ) -> Result<(), SysLogError> {
        mirror_to_tracing(priority, message);
        if !self.options.mode.allows(priority, self.options.debug) {
            return Ok(());
        }
        let mut line = format_line(priority, at, &self.options.tag, message);
        line.push_str(self.options.line_ending.as_str());
        let mut sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        sink.write_all(line.as_bytes())?;
        sink.flush()?;
        Ok(())
    }
}

fn mirror_to_tracing(priority: Priority, message: &str) {
    let p = priority.as_char();
    match priority.tracing_level() {
        tracing::Level::ERROR => tracing::error!(target: "syslog", priority = %p, "{message}"),
        tracing::Level::WARN => tracing::warn!(target: "syslog", priority = %p, "{message}"),
        tracing::Level::INFO => tracing::info!(target: "syslog", priority = %p, "{message}"),
        tracing::Level::DEBUG => tracing::debug!(target: "syslog", priority = %p, "{message}"),
        tracing::Level::TRACE => tracing::trace!(target: "syslog", priority = %p, "{message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use std::sync::Arc;

    fn at(month: i8, day: i8, h: i8, m: i8, s: i8) -> DateTime {
        date(2026, month, day).at(h, m, s, 0)
    }

    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Shared {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    #[test]
    fn formats_like_v3() {
        let line = format_line(
            Priority::Important,
            &at(1, 5, 14, 3, 22),
            DEFAULT_TAG,
            "Mike Hodgson calling (1st call today)",
        );
        assert_eq!(
            line,
            "+ 05 Jan 14:03:22 MAX  Mike Hodgson calling (1st call today)"
        );
    }

    #[test]
    fn zero_pads_day_and_time() {
        let line = format_line(Priority::Critical, &at(3, 1, 0, 0, 9), "MAX ", "x");
        assert_eq!(line, "! 01 Mar 00:00:09 MAX  x");
    }

    #[test]
    fn month_abbreviations() {
        let expected = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        for (i, name) in expected.iter().enumerate() {
            let month = i8::try_from(i + 1).unwrap();
            let line = format_line(Priority::Normal, &at(month, 15, 12, 0, 0), "MAX ", "m");
            assert_eq!(&line[5..8], *name, "month {month}");
        }
    }

    #[test]
    fn control_characters_cannot_forge_lines() {
        let line = format_line(
            Priority::Normal,
            &at(1, 1, 1, 1, 1),
            "MAX ",
            "evil\r\n! 01 Jan 00:00:00 MAX  forged",
        );
        assert!(!line.contains('\n') && !line.contains('\r'));
    }

    #[test]
    fn priority_chars_round_trip() {
        for p in Priority::ALL {
            assert_eq!(Priority::from_char(p.as_char()), Some(p));
        }
        assert_eq!(Priority::from_char('x'), None);
    }

    #[test]
    fn log_mode_thresholds_match_v3() {
        let cases = [
            (Priority::Critical, 0),
            (Priority::Important, 1),
            (Priority::Normal, 2),
            (Priority::Verbose, 3),
            (Priority::Detail, 4),
            (Priority::Trace, 5),
            (Priority::TraceDetail, 6),
            (Priority::Quiet, 7),
        ];
        for (priority, min) in cases {
            for mode in 0..=8u8 {
                assert_eq!(
                    LogMode(mode).allows(priority, false),
                    mode >= min,
                    "{priority:?} at mode {mode}"
                );
            }
        }
        assert!(!LogMode(255).allows(Priority::Debug, false));
        assert!(LogMode(0).allows(Priority::Debug, true));
    }

    #[test]
    fn parses_log_mode_keywords() {
        assert_eq!("Terse".parse(), Ok(LogMode::TERSE));
        assert_eq!("VERBOSE".parse(), Ok(LogMode::VERBOSE));
        assert_eq!(" trace ".parse(), Ok(LogMode::TRACE));
        assert_eq!("5".parse(), Ok(LogMode(5)));
        assert!("chatty".parse::<LogMode>().is_err());
    }

    #[test]
    fn writes_only_lines_allowed_by_mode() {
        let buf = Shared::default();
        let log = SysLog::new(
            buf.clone(),
            SysLogOptions {
                mode: LogMode::TERSE,
                line_ending: LineEnding::Lf,
                ..SysLogOptions::default()
            },
        );
        let t = at(12, 11, 9, 30, 0);
        log.log_at(Priority::Important, &t, "kept").unwrap();
        log.log_at(Priority::Detail, &t, "dropped").unwrap();
        log.log_at(Priority::Debug, &t, "dropped").unwrap();
        log.log_at(Priority::Critical, &t, "kept too").unwrap();
        assert_eq!(
            buf.text(),
            "+ 11 Dec 09:30:00 MAX  kept\n! 11 Dec 09:30:00 MAX  kept too\n"
        );
    }

    #[test]
    fn crlf_line_endings() {
        let buf = Shared::default();
        let log = SysLog::new(
            buf.clone(),
            SysLogOptions {
                line_ending: LineEnding::CrLf,
                ..SysLogOptions::default()
            },
        );
        log.log_at(Priority::Critical, &at(1, 2, 3, 4, 5), "x")
            .unwrap();
        assert_eq!(buf.text(), "! 02 Jan 03:04:05 MAX  x\r\n");
    }

    #[test]
    fn open_appends_to_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("max.log");
        std::fs::write(&path, "existing\n").unwrap();
        let options = SysLogOptions {
            line_ending: LineEnding::Lf,
            ..SysLogOptions::default()
        };
        let log = SysLog::open(&path, options).unwrap();
        log.log_at(Priority::Critical, &at(6, 30, 23, 59, 59), "appended")
            .unwrap();
        drop(log);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "existing\n! 30 Jun 23:59:59 MAX  appended\n"
        );
    }

    #[test]
    fn open_reports_path_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").join("max.log");
        let err = SysLog::open(&path, SysLogOptions::default()).unwrap_err();
        assert!(matches!(err, SysLogError::Open { .. }));
        assert!(err.to_string().contains("max.log"));
    }
}
