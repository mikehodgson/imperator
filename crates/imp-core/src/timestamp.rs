//! DOS `stamp_combo` and FTS-0001 date conversions.

use std::fmt;
use std::str::FromStr;

use jiff::ZonedDateTime;
use jiff::civil::DateTime;

/// A Maximus DOS stamp: little-endian date word followed by little-endian time word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DosStamp(u32);

/// An invalid FTS-0001 date string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid FTS-0001 date `{0}`")]
pub struct ParseFtsDateError(String);

impl DosStamp {
    /// Constructs a stamp from its two on-disk words.
    #[must_use]
    pub fn from_words(date: u16, time: u16) -> Self {
        Self(u32::from(date) | (u32::from(time) << 16))
    }

    /// Constructs a stamp from the four on-disk bytes.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 4]) -> Self {
        Self::from_words(
            u16::from_le_bytes([bytes[0], bytes[1]]),
            u16::from_le_bytes([bytes[2], bytes[3]]),
        )
    }

    /// Returns the little-endian date word followed by the time word.
    #[must_use]
    pub const fn to_bytes(self) -> [u8; 4] {
        self.0.to_le_bytes()
    }

    /// Returns the DOS date and time words.
    #[must_use]
    pub const fn words(self) -> (u16, u16) {
        let bytes = self.0.to_le_bytes();
        (
            u16::from_le_bytes([bytes[0], bytes[1]]),
            u16::from_le_bytes([bytes[2], bytes[3]]),
        )
    }

    /// Encodes a civil date-time. Usable DOS stamps have a year range of 1981–2107
    /// because Maximus treats a zero year field as unset. Odd seconds are rounded down.
    #[must_use]
    pub fn from_datetime(datetime: &DateTime) -> Option<Self> {
        let year = datetime.year();
        if !(1981..=2107).contains(&year) {
            return None;
        }
        let date = (u16::try_from(year - 1980).ok()? << 9)
            | (u16::try_from(datetime.month()).ok()? << 5)
            | u16::try_from(datetime.day()).ok()?;
        let time = (u16::try_from(datetime.hour()).ok()? << 11)
            | (u16::try_from(datetime.minute()).ok()? << 5)
            | u16::try_from(datetime.second() / 2).ok()?;
        let stamp = Self::from_words(date, time);
        (stamp.0 != 0).then_some(stamp)
    }

    /// Decodes a stamp. Zero, invalid fields, and year-zero stamps are unset.
    #[must_use]
    pub fn to_datetime(self) -> Option<DateTime> {
        if self.0 == 0 {
            return None;
        }
        let (date, time) = self.words();
        let day = i8::try_from(date & 0x1f).ok()?;
        let month = i8::try_from((date >> 5) & 0x0f).ok()?;
        let year_bits = i16::try_from((date >> 9) & 0x7f).ok()?;
        if year_bits == 0 {
            return None;
        }
        let year = year_bits + 1980;
        let second_bits = i8::try_from(time & 0x1f).ok()?;
        let minute = i8::try_from((time >> 5) & 0x3f).ok()?;
        let hour = i8::try_from((time >> 11) & 0x1f).ok()?;
        if day == 0 || month == 0 || month > 12 || second_bits > 29 || minute > 59 || hour > 23 {
            return None;
        }
        let date = jiff::civil::Date::new(year, month, day).ok()?;
        let second = second_bits * 2;
        Some(date.at(hour, minute, second, 0))
    }

    /// Interprets this local-time stamp in the supplied time zone.
    ///
    /// # Errors
    ///
    /// Returns a jiff error if the local civil time cannot be resolved in the requested zone.
    pub fn to_zoned(self, timezone: &str) -> Result<Option<ZonedDateTime>, jiff::Error> {
        self.to_datetime()
            .map(|datetime| datetime.in_tz(timezone))
            .transpose()
    }

    /// Encodes the local civil components of a zoned date-time.
    #[must_use]
    pub fn from_zoned(datetime: &ZonedDateTime) -> Option<Self> {
        Self::from_datetime(&datetime.datetime())
    }
}

/// An FTS-0001 ASCII date with DOS-compatible local-time semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FtsDate(pub DateTime);

impl FromStr for FtsDate {
    type Err = ParseFtsDateError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let invalid = || ParseFtsDateError(input.to_owned());
        let fields: Vec<_> = input.split_whitespace().collect();
        let (day_text, month_text, year_text, clock) = match fields.as_slice() {
            [day, month, year, clock] => (*day, Some(*month), *year, *clock),
            [_weekday, day, month, year, clock] => (*day, Some(*month), *year, *clock),
            [date, clock] => {
                let parts = date.split('/').collect::<Vec<_>>();
                let [month, day, year] = parts.as_slice() else {
                    return Err(invalid());
                };
                let month = month.parse::<i8>().map_err(|_| invalid())?;
                let datetime = parse_fts_components(day, month, year, clock, &invalid)?;
                return Ok(Self(datetime));
            }
            _ => return Err(invalid()),
        };
        let month = match month_text
            .ok_or_else(invalid)?
            .to_ascii_lowercase()
            .as_str()
        {
            "jan" => 1,
            "feb" => 2,
            "mar" => 3,
            "apr" => 4,
            "may" => 5,
            "jun" => 6,
            "jul" => 7,
            "aug" => 8,
            "sep" => 9,
            "oct" => 10,
            "nov" => 11,
            "dec" => 12,
            _ => return Err(invalid()),
        };
        let datetime = parse_fts_components(day_text, month, year_text, clock, &invalid)?;
        Ok(Self(datetime))
    }
}

fn parse_fts_components(
    day_text: &str,
    month: i8,
    year_text: &str,
    clock: &str,
    invalid: &impl Fn() -> ParseFtsDateError,
) -> Result<DateTime, ParseFtsDateError> {
    if day_text.is_empty()
        || day_text.len() > 2
        || !day_text.bytes().all(|byte| byte.is_ascii_digit())
        || !year_text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(invalid());
    }
    let day = day_text.parse::<i8>().map_err(|_| invalid())?;
    let year = year_text.parse::<i16>().map_err(|_| invalid())?;
    let year = match year_text.len() {
        2 if year >= 80 => year + 1900,
        2 => year + 2000,
        4 => year,
        _ => return Err(invalid()),
    };
    let (hour, minute, second) = parse_clock(clock).ok_or_else(invalid)?;
    DateTime::new(year, month, day, hour, minute, second, 0).map_err(|_| invalid())
}

impl fmt::Display for FtsDate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let datetime = self.0;
        let month = usize::try_from(datetime.month() - 1).map_err(|_| fmt::Error)?;
        let year = datetime.year().rem_euclid(100);
        write!(
            formatter,
            "{:02} {} {year:02}  {:02}:{:02}:{:02}",
            datetime.day(),
            MONTHS[month],
            datetime.hour(),
            datetime.minute(),
            datetime.second()
        )
    }
}

fn parse_clock(value: &str) -> Option<(i8, i8, i8)> {
    let mut parts = value.split(':');
    let parse_part = |part: &str| {
        (1..=2)
            .contains(&part.len())
            .then(|| part.bytes().all(|byte| byte.is_ascii_digit()))?
            .then(|| part.parse().ok())?
    };
    let hour = parse_part(parts.next()?)?;
    let minute = parse_part(parts.next()?)?;
    let second = if let Some(part) = parts.next() {
        parse_part(part)?
    } else {
        0
    };
    if parts.next().is_some() {
        return None;
    }
    Some((hour, minute, second))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn stamp_words_and_bytes_follow_v3_order() {
        let stamp = DosStamp::from_datetime(&date(2001, 1, 5).at(14, 3, 23, 0)).unwrap();
        assert_eq!(stamp.words(), (0x2a25, 0x706b));
        assert_eq!(stamp.to_bytes(), [0x25, 0x2a, 0x6b, 0x70]);
        assert_eq!(DosStamp::from_bytes(stamp.to_bytes()), stamp);
    }

    #[test]
    fn valid_dates_round_trip_at_two_second_precision() {
        for year in 1981..=2107 {
            for month in 1..=12 {
                let datetime = date(year, month, 1).at(23, 59, 59, 0);
                let stamp = DosStamp::from_datetime(&datetime).unwrap();
                assert_eq!(
                    stamp.to_datetime(),
                    Some(date(year, month, 1).at(23, 59, 58, 0))
                );
            }
        }
    }

    #[test]
    fn zero_and_invalid_fields_are_unset() {
        assert_eq!(DosStamp::from_bytes([0; 4]).to_datetime(), None);
        assert_eq!(DosStamp::from_words(0x0020, 0).to_datetime(), None);
        assert_eq!(DosStamp::from_words(0x0021, 0xfc00).to_datetime(), None);
        assert_eq!(DosStamp::from_words(0x0221, 30).to_datetime(), None);
        assert_eq!(
            DosStamp::from_datetime(&date(1979, 12, 31).at(0, 0, 0, 0)),
            None
        );
        assert_eq!(DosStamp::from_words(0x0021, 0x0001).to_datetime(), None);
        assert_eq!(
            DosStamp::from_datetime(&date(1980, 1, 1).at(0, 0, 0, 0)),
            None
        );
    }

    #[test]
    fn synthetic_user_fixture_stamp_matches_documented_layout() {
        let user_file = include_bytes!("../../../tests/fixtures/v3/synthetic/users/USER.BBS");
        let bytes: [u8; 4] = user_file[240..244].try_into().unwrap();
        assert_eq!(
            DosStamp::from_bytes(bytes).to_datetime(),
            Some(date(2001, 1, 5).at(14, 3, 22, 0))
        );
    }

    #[test]
    fn parses_and_formats_fts_dates_and_common_spacing_variants() {
        let parsed: FtsDate = "01 Jan 99  12:34:56".parse().unwrap();
        assert_eq!(parsed.to_string(), "01 Jan 99  12:34:56");
        assert_eq!(
            "1 jAN 00 12:34:56".parse::<FtsDate>().unwrap().0,
            date(2000, 1, 1).at(12, 34, 56, 0)
        );
        assert!("31 Foo 99 12:34:56".parse::<FtsDate>().is_err());
        assert!("01 Jan 99 25:34:56".parse::<FtsDate>().is_err());
        assert_eq!(
            "Fri 01 Jan 99 12:34".parse::<FtsDate>().unwrap().0,
            date(1999, 1, 1).at(12, 34, 0, 0)
        );
        assert_eq!(
            "1/5/2001 12:34:56".parse::<FtsDate>().unwrap().0,
            date(2001, 1, 5).at(12, 34, 56, 0)
        );
        assert!("01 Jan +9 12:34:56".parse::<FtsDate>().is_err());
        assert!("01 Jan 999 12:34:56".parse::<FtsDate>().is_err());
    }

    #[test]
    fn converts_through_jiff_time_zones() {
        let stamp = DosStamp::from_datetime(&date(2024, 1, 1).at(12, 0, 0, 0)).unwrap();
        let zoned = stamp.to_zoned("UTC").unwrap().unwrap();
        assert_eq!(DosStamp::from_zoned(&zoned), Some(stamp));
    }
}
