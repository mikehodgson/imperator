//! `events*.bbs` scheduled-event files.
//!
//! See `docs/v3-reference/events.md` for the format and Maximus semantics.

use std::path::Path;

use crate::{Diagnostic, Severity, SourceLocation};

/// Bit for Sunday in [`Event::days`]; Monday is `1 << 1`, through Saturday at `1 << 6`.
pub const DAY_SUNDAY: u8 = 0x01;
/// Every day of the week.
pub const DAY_ALL: u8 = 0x7f;
/// Monday through Friday.
pub const DAY_WEEKDAYS: u8 = 0x3e;
/// Saturday and Sunday.
pub const DAY_WEEKEND: u8 = 0x41;
/// Maximum tune name length kept by Maximus.
pub const MAX_TUNE_NAME: usize = 31;

const DAY_NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// Default number of yells allowed during a yell event when `bells=` gives none.
const DEFAULT_MAX_YELLS: u16 = 3;

/// An `HH:MM` event time. Values are kept as written, even when out of range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct EventTime {
    /// Hour, normally 0–23.
    pub hour: u16,
    /// Minute, normally 0–59.
    pub minute: u16,
}

impl EventTime {
    /// Minutes since midnight.
    pub fn minutes(self) -> u32 {
        u32::from(self.hour) * 60 + u32::from(self.minute)
    }
}

/// One `Event` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Zero-based position in the file; Maximus's event number.
    pub number: usize,
    /// Day bitmask, Sunday in bit 0.
    pub days: u8,
    /// Start time.
    pub start: EventTime,
    /// End time; 00:00 when omitted.
    pub end: EventTime,
    /// `exit=N`: errorlevel to exit with when the event starts (Imperator runs an action instead).
    pub exit_errorlevel: Option<u16>,
    /// `bells=N`: the event is a yell event, ringing this many times.
    pub bells: Option<u16>,
    /// `maxyell=N`: yells a caller may make during the event.
    pub max_yells: u16,
    /// `tune=name`: tune to play, at most [`MAX_TUNE_NAME`] bytes.
    pub tune: String,
    /// Where the line was read.
    pub location: SourceLocation,
}

impl Event {
    /// Whether the event covers `weekday` (0 = Sunday).
    pub fn on_day(&self, weekday: u8) -> bool {
        weekday < 7 && self.days & (1 << weekday) != 0
    }

    /// Whether the event is running at `minutes` past midnight on `weekday` (0 = Sunday).
    ///
    /// Like Maximus, the window is `start <= now < end` within a single day, so an event whose end
    /// is not after its start is never active.
    pub fn is_active(&self, weekday: u8, minutes: u32) -> bool {
        self.on_day(weekday) && minutes >= self.start.minutes() && minutes < self.end.minutes()
    }

    /// Whether this is a yell event.
    pub fn is_yell(&self) -> bool {
        self.bells.is_some()
    }
}

/// A parsed `events*.bbs` file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventFile {
    /// Events in file order.
    pub events: Vec<Event>,
    /// Warnings for lines or words Maximus would reject.
    pub diagnostics: Vec<Diagnostic>,
}

impl EventFile {
    /// Returns the Maximus file name for a task number: `events%02x.bbs`.
    pub fn file_name(task: u8) -> String {
        format!("events{task:02x}.bbs")
    }

    /// Reads and parses an events file.
    ///
    /// # Errors
    ///
    /// Returns the I/O error if the file cannot be read.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        let bytes = std::fs::read(path)?;
        Ok(Self::parse(&bytes, path))
    }

    /// Parses events file contents. Problems are reported as warnings, as Maximus does.
    pub fn parse(bytes: &[u8], file: &Path) -> Self {
        let mut parsed = Self::default();
        let text = String::from_utf8_lossy(bytes);
        for (index, line) in text.lines().enumerate() {
            let location = SourceLocation {
                file: file.to_path_buf(),
                line: index + 1,
                column: 1,
            };
            let mut parser = LineParser {
                location,
                diagnostics: &mut parsed.diagnostics,
            };
            if let Some(event) = parser.parse(line, parsed.events.len()) {
                parsed.events.push(event);
            }
        }
        parsed
    }

    /// Returns the first event, in file order, whose flags match and that is active.
    ///
    /// With `at_time` set, the event must be running at that time; otherwise only the day
    /// must match. This mirrors Maximus's event lookup.
    pub fn find(
        &self,
        weekday: u8,
        at_time: Option<u32>,
        mut filter: impl FnMut(&Event) -> bool,
    ) -> Option<&Event> {
        self.events.iter().find(|event| {
            filter(event)
                && match at_time {
                    Some(minutes) => event.is_active(weekday, minutes),
                    None => event.on_day(weekday),
                }
        })
    }
}

struct LineParser<'a> {
    location: SourceLocation,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl LineParser<'_> {
    fn warn(&mut self, message: String) {
        self.diagnostics.push(Diagnostic {
            location: self.location.clone(),
            severity: Severity::Warning,
            message,
        });
    }

    fn parse(&mut self, line: &str, number: usize) -> Option<Event> {
        let line = line.split(';').next().unwrap_or_default();
        let mut words = line.split_ascii_whitespace();
        let keyword = words.next()?;
        if !keyword.eq_ignore_ascii_case("event") {
            self.warn(format!("event syntax error: `{keyword}`"));
            return None;
        }
        let mut event = Event {
            number,
            days: 0,
            start: EventTime::default(),
            end: EventTime::default(),
            exit_errorlevel: None,
            bells: None,
            max_yells: 0,
            tune: String::new(),
            location: self.location.clone(),
        };
        if let Some(days) = words.next() {
            event.days = self.parse_days(days);
        }
        if let Some(start) = words.next() {
            event.start = self.parse_time(start, false);
        }
        for word in words {
            if word.starts_with(|c: char| c.is_ascii_digit()) {
                event.end = self.parse_time(word, true);
            } else {
                self.parse_flag(&mut event, word);
            }
        }
        Some(event)
    }

    fn parse_days(&mut self, word: &str) -> u8 {
        let mut days = 0;
        for name in word.split('|').filter(|name| !name.is_empty()) {
            if name.eq_ignore_ascii_case("all") {
                days |= DAY_ALL;
            } else if name.eq_ignore_ascii_case("wkday") {
                days |= DAY_WEEKDAYS;
            } else if name.eq_ignore_ascii_case("wkend") {
                days |= DAY_WEEKEND;
            } else if let Some(bit) = DAY_NAMES
                .iter()
                .position(|day| day.eq_ignore_ascii_case(name))
            {
                days |= DAY_SUNDAY << bit;
            } else {
                self.warn(format!("unknown day `{name}` in `{word}`"));
            }
        }
        days
    }

    fn parse_time(&mut self, word: &str, end: bool) -> EventTime {
        let mut parts = word.split(':').filter(|part| !part.is_empty());
        let time = EventTime {
            hour: leading_number(parts.next().unwrap_or_default()),
            minute: leading_number(parts.next().unwrap_or_default()),
        };
        if (time.hour > 23 || time.minute > 59) && !(end && time.hour == 24 && time.minute == 0) {
            self.warn(format!("bad event time `{word}`"));
        }
        time
    }

    fn parse_flag(&mut self, event: &mut Event, word: &str) {
        let mut parts = word.split('=').filter(|part| !part.is_empty());
        let flag = parts.next().unwrap_or_default();
        let value = parts.next().unwrap_or_default();
        if flag.eq_ignore_ascii_case("exit") {
            event.exit_errorlevel = Some(leading_number(value));
        } else if flag.eq_ignore_ascii_case("bells") {
            event.bells = Some(leading_number(value));
            if event.max_yells == 0 {
                event.max_yells = DEFAULT_MAX_YELLS;
            }
            if event.tune.is_empty() {
                "Yell".clone_into(&mut event.tune);
            }
        } else if flag == "maxyell" {
            // Maximus matches `maxyell` and `tune` case-sensitively.
            event.max_yells = leading_number(value);
        } else if flag == "tune" {
            let end = value
                .char_indices()
                .map(|(index, c)| index + c.len_utf8())
                .take_while(|&end| end <= MAX_TUNE_NAME)
                .last()
                .unwrap_or(0);
            value[..end].clone_into(&mut event.tune);
        } else {
            self.warn(format!("event syntax error: `{flag}`"));
        }
    }
}

/// Reads leading decimal digits like C `atoi`, saturating at `u16::MAX`; no digits gives 0.
fn leading_number(text: &str) -> u16 {
    text.trim_start()
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0_u16, |value, digit| {
            value
                .saturating_mul(10)
                .saturating_add(u16::from(digit - b'0'))
        })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{DAY_ALL, DAY_WEEKDAYS, EventFile, EventTime};

    #[test]
    fn parses_days_times_and_flags() {
        let file = EventFile::parse(
            b"; comment\n\nEvent Mon|wkend 02:30 04:00 exit=7 ; nightly\n\
              event wkday 9:5 maxyell=0 bells=2\n\
              Event All 25:00 Bells=1 MaxYell=4 tune=abcdefghijklmnopqrstuvwxyz0123456789\n\
              Evnt All 00:00\nEvent Funday 00:00 colour=red\n",
            Path::new("events00.bbs"),
        );
        let [nightly, yell, odd, unknown] = file.events.as_slice() else {
            panic!("expected four events, got {:?}", file.events);
        };
        assert_eq!(nightly.days, 0x43);
        assert_eq!(
            nightly.start,
            EventTime {
                hour: 2,
                minute: 30
            }
        );
        assert_eq!(nightly.end, EventTime { hour: 4, minute: 0 });
        assert_eq!(nightly.exit_errorlevel, Some(7));
        assert_eq!(nightly.location.line, 3);
        assert_eq!((yell.days, yell.start.minutes()), (DAY_WEEKDAYS, 545));
        assert_eq!(
            (yell.bells, yell.max_yells, yell.tune.as_str()),
            (Some(2), 3, "Yell")
        );
        assert_eq!((odd.days, odd.bells, odd.max_yells), (DAY_ALL, Some(1), 3));
        assert_eq!(odd.tune, "abcdefghijklmnopqrstuvwxyz01234");
        assert_eq!((unknown.number, unknown.days), (3, 0));
        let messages: Vec<_> = file
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .collect();
        assert_eq!(
            messages,
            [
                "bad event time `25:00`",
                "event syntax error: `MaxYell`",
                "event syntax error: `Evnt`",
                "unknown day `Funday` in `Funday`",
                "event syntax error: `colour`",
            ]
        );
    }

    #[test]
    fn activity_window_matches_v3() {
        let file = EventFile::parse(
            b"Event Sat 13:00 23:00\nEvent Sat 13:00 exit=3\n",
            Path::new("e"),
        );
        let [window, no_end] = file.events.as_slice() else {
            panic!("expected two events");
        };
        assert!(window.is_active(6, 13 * 60));
        assert!(window.is_active(6, 23 * 60 - 1));
        assert!(!window.is_active(6, 23 * 60));
        assert!(!window.is_active(5, 14 * 60));
        assert!(!no_end.is_active(6, 14 * 60));
        let found = file.find(6, None, |event| event.exit_errorlevel.is_some());
        assert_eq!(found.map(|event| event.number), Some(1));
        assert_eq!(
            file.find(6, Some(14 * 60), |event| event.exit_errorlevel.is_some()),
            None
        );
        assert_eq!(EventFile::file_name(10), "events0a.bbs");
    }
}
