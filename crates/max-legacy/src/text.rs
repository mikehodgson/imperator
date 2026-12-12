//! Text helpers shared by the message readers.

use max_core::charset::{Charset, ControlMode};

/// Decodes CP437 bytes, keeping control characters as themselves.
pub fn cp437(raw: &[u8]) -> String {
    // CP437 decoding cannot fail; only UTF-8 input can.
    Charset::Cp437
        .decode(raw, ControlMode::Text)
        .unwrap_or_default()
}

/// Splits Squish control information into kludge lines.
///
/// The block ends at the first NUL. Each kludge starts with SOH (0x01); the SOH is removed.
/// Empty pieces are dropped, and so are stray CRs that some writers leave between kludges.
pub fn control_kludges(control: &[u8]) -> Vec<String> {
    crate::read::until_nul(control)
        .split(|&byte| byte == 0x01)
        .map(|kludge| kludge.strip_suffix(b"\r").unwrap_or(kludge))
        .filter(|kludge| !kludge.is_empty())
        .map(cp437)
        .collect()
}

/// Separates SOH kludge lines from message text, as stored in `*.MSG` bodies and Squish text.
///
/// Lines end with CR; a LF after a CR is dropped. Lines starting with SOH are returned without
/// the SOH. The remaining lines are returned with CR line ends, in their original order.
pub fn split_kludges(text: &[u8]) -> (Vec<String>, Vec<u8>) {
    let mut kludges = Vec::new();
    let mut body = Vec::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let (line, ended, next) = match rest.iter().position(|&byte| byte == b'\r') {
            Some(cr) => {
                let after = &rest[cr + 1..];
                (
                    &rest[..cr],
                    true,
                    after.strip_prefix(b"\n").unwrap_or(after),
                )
            }
            None => (rest, false, &[][..]),
        };
        if let Some(kludge) = line.strip_prefix(b"\x01") {
            kludges.push(cp437(kludge));
        } else {
            body.extend_from_slice(line);
            if ended {
                body.push(b'\r');
            }
        }
        rest = next;
    }
    (kludges, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_information_splits_on_soh_and_stops_at_nul() {
        assert_eq!(
            control_kludges(b"\x01MSGID: 1:2/3 4\x01PID: x\r\0\x01junk"),
            ["MSGID: 1:2/3 4", "PID: x"]
        );
        assert_eq!(control_kludges(b""), Vec::<String>::new());
    }

    #[test]
    fn kludge_lines_are_separated_from_text() {
        let (kludges, body) = split_kludges(b"\x01INTL 1:2/3 1:2/4\r\nHello\r\x01PID: x\rBye");
        assert_eq!(kludges, ["INTL 1:2/3 1:2/4", "PID: x"]);
        assert_eq!(body, b"Hello\rBye");
    }
}
