//! Byte-string and local-clock MEX intrinsics, described in `mex-scalars.md`.

use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use max_mex::{HostCall, Reference, VmError};

use super::arguments::Arguments;

/// Dispatches a string or clock intrinsic, leaving unknown names untouched.
///
/// # Errors
///
/// Returns a VM error for invalid arguments, inaccessible references, allocation
/// failure, or a date that cannot be represented by the MEX stamp/epoch ABI.
pub fn invoke(name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
    match name {
        "strlen" => {
            let bytes = call.bytes()?;
            call.return_word(u16::try_from(bytes.len()).map_err(|_| VmError::Operand)?);
        }
        "strtoi" | "strtol" => {
            let value = decimal(&call.bytes()?);
            if name == "strtoi" {
                let bytes = value.to_le_bytes();
                call.return_word(u16::from_le_bytes([bytes[0], bytes[1]]));
            } else {
                call.return_dword(value);
            }
        }
        "itostr" | "uitostr" | "ltostr" | "ultostr" => {
            let text = match name {
                "itostr" => call.word()?.cast_signed().to_string(),
                "uitostr" => call.word()?.to_string(),
                "ltostr" => call.dword()?.cast_signed().to_string(),
                _ => call.dword()?.to_string(),
            };
            call.return_string(text.as_bytes())?;
        }
        "strfind" => {
            let source = call.bytes()?;
            let needle = call.bytes()?;
            let position = if needle.is_empty() {
                None
            } else {
                source
                    .windows(needle.len())
                    .position(|window| window == needle)
            };
            call.return_word(position_word(position)?);
        }
        "stridx" | "strridx" => {
            let source = call.bytes()?;
            let start = call.word()?.cast_signed();
            let character = call.word()?.to_le_bytes()[0];
            let position = if name == "stridx" {
                let offset = usize::try_from(start.max(1) - 1).map_err(|_| VmError::Operand)?;
                source
                    .get(offset..)
                    .and_then(|suffix| suffix.iter().position(|byte| *byte == character))
                    .map(|found| offset + found)
            } else {
                let end = usize::try_from(start)
                    .ok()
                    .filter(|value| *value != 0)
                    .unwrap_or(source.len())
                    .min(source.len());
                source[..end].iter().rposition(|byte| *byte == character)
            };
            call.return_word(position_word(position)?);
        }
        "strpad" | "strpadleft" => {
            let mut source = call.bytes()?;
            let width = usize::from(call.word()?);
            let fill = call.byte()?;
            if (1..=32768).contains(&width) && source.len() < width {
                let added = width - source.len();
                if name == "strpadleft" {
                    source.splice(..0, std::iter::repeat_n(fill, added));
                } else {
                    source.resize(width, fill);
                }
            }
            call.return_string(&source)?;
        }
        "substr" => {
            let source = call.bytes()?;
            let start = call.word()?.cast_signed();
            let length = call.word()?.cast_signed();
            if start == 0 {
                return Err(invalid("substr start must not be zero"));
            }
            let offset = usize::try_from(start.max(1) - 1)
                .map_err(|_| VmError::Operand)?
                .min(source.len());
            let length = usize::try_from(length).unwrap_or(0);
            let end = (offset + length).min(source.len());
            call.return_string(&source[offset..end])?;
        }
        "strtok" => tokenize(call)?,
        "strupper" | "strlower" => {
            let source = call.bytes()?;
            let mut result = c_string(&source).to_vec();
            if name == "strupper" {
                result.make_ascii_uppercase();
            } else {
                result.make_ascii_lowercase();
            }
            call.return_string(&result)?;
        }
        "strtrim" => trim(call)?,
        _ => return clock(name, call),
    }
    Ok(true)
}

fn clock(name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
    match name {
        "time" => call.return_dword(epoch(Timestamp::now())?),
        "timestamp" => {
            let target = call.reference()?;
            let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
            call.write(target, 0, &encode_stamp(now.datetime())?)?;
            call.return_word(0);
        }
        "stamp_to_long" => {
            let target = call.reference()?;
            let date = read_stamp(call, target)?;
            let timestamp = TimeZone::system()
                .to_timestamp(date)
                .map_err(|error| invalid(&error.to_string()))?;
            call.return_dword(epoch(timestamp)?);
        }
        "long_to_stamp" => {
            let seconds = call.dword()?;
            let target = call.reference()?;
            let timestamp = Timestamp::from_second(i64::from(seconds))
                .map_err(|error| invalid(&error.to_string()))?;
            let date = timestamp.to_zoned_datetime(TimeZone::system()).datetime();
            call.write(target, 0, &encode_stamp(date)?)?;
        }
        "stamp_string" => {
            let target = call.reference()?;
            let text = if call.read(target, 0, 6)? == [0; 6] {
                " ".to_owned()
            } else {
                read_stamp(call, target)?
                    .strftime("%b-%d-%y %H:%M:%S")
                    .to_string()
            };
            call.return_string(text.as_bytes())?;
            call.return_word(0);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn invalid(message: &str) -> VmError {
    VmError::Host(message.to_owned())
}

fn c_string(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len())]
}

fn decimal(bytes: &[u8]) -> u32 {
    let bytes = c_string(bytes).trim_ascii_start();
    let (negative, digits) = match bytes.split_first() {
        Some((b'-', rest)) => (true, rest),
        Some((b'+', rest)) => (false, rest),
        _ => (false, bytes),
    };
    let number = digits
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .fold(0_u32, |value, byte| {
            value.wrapping_mul(10).wrapping_add(u32::from(byte - b'0'))
        });
    if negative {
        number.wrapping_neg()
    } else {
        number
    }
}

fn position_word(position: Option<usize>) -> Result<u16, VmError> {
    position.map_or(Ok(0), |index| {
        u16::try_from(index + 1).map_err(|_| VmError::Operand)
    })
}

fn trim(call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
    let source = call.bytes()?;
    let removable = call.bytes()?;
    let source = c_string(&source);
    let removable = c_string(&removable);
    let start = source
        .iter()
        .position(|byte| !removable.contains(byte))
        .unwrap_or(source.len());
    let end = source
        .iter()
        .rposition(|byte| !removable.contains(byte))
        .map_or(start, |position| position + 1);
    call.return_string(&source[start..end])
}

fn tokenize(call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
    let source = call.bytes()?;
    let separators = call.bytes()?;
    let cursor = call.reference()?;
    let raw = call.read(cursor, 0, 2)?;
    let position = usize::from(u16::from_le_bytes([raw[0], raw[1]]));
    let source = c_string(&source);
    let separators = c_string(&separators);
    let mut start = position.saturating_sub(1).min(source.len());
    if start == source.len() {
        return call.return_string(b"");
    }
    while start < source.len() && separators.contains(&source[start]) {
        start += 1;
    }
    let end = source[start..]
        .iter()
        .position(|byte| separators.contains(byte))
        .map_or(source.len(), |length| start + length);
    let next = u16::try_from(end + 1).map_err(|_| VmError::Operand)?;
    call.write(cursor, 0, &next.to_le_bytes())?;
    call.return_string(&source[start..end])
}

fn read_stamp(call: &HostCall<'_, '_>, target: Reference) -> Result<DateTime, VmError> {
    let fields = call.read(target, 0, 6)?;
    if fields[2] > 127 || fields[5] > 29 {
        return Err(invalid("invalid MEX stamp year or two-second field"));
    }
    let component = |value| i8::try_from(value).map_err(|_| invalid("invalid MEX stamp field"));
    DateTime::new(
        1980 + i16::from(fields[2]),
        component(fields[1])?,
        component(fields[0])?,
        component(fields[3])?,
        component(fields[4])?,
        component(fields[5] * 2)?,
        0,
    )
    .map_err(|error| invalid(&error.to_string()))
}

fn encode_stamp(date: DateTime) -> Result<[u8; 6], VmError> {
    if !(1980..=2107).contains(&date.year()) {
        return Err(invalid("date is outside the MEX stamp range 1980-2107"));
    }
    Ok([
        date.day().cast_unsigned(),
        date.month().cast_unsigned(),
        (date.year() - 1980).to_le_bytes()[0],
        date.hour().cast_unsigned(),
        date.minute().cast_unsigned(),
        date.second().cast_unsigned() / 2,
    ])
}

fn epoch(timestamp: Timestamp) -> Result<u32, VmError> {
    u32::try_from(timestamp.as_second())
        .map_err(|_| invalid("time is outside unsigned 32-bit Unix seconds"))
}
