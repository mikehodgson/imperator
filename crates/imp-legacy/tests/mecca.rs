//! Compiled display format compatibility.

use std::path::Path;

use imp_legacy::mecca::{Decoder, Family, Token};

// Output from the lab Win32 MECCA 3.01 compiler for our original probe:
// [cls][white]Display
// [acs Sysop]Restricted
// [link]help [onexit]bye [quit]
// [repeat 88 4][locate 3 2]
const PROBE: &[u8] = b"\x0c\x16\x01\x10\x8fDisplay\r\n\x10aSysop Restricted\r\n\
    \x17Lhelp \x0fFbye \x0fQ\r\n\x19X\x04\x16\x08\x03\x02\r\n";

#[test]
fn decodes_reference_compiler_output_without_unknowns() {
    let items = Decoder::new(PROBE).collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(items.first().unwrap().token, Token::Clear);
    assert_eq!(items.last().unwrap().end, PROBE.len());
    assert!(items.windows(2).all(|pair| pair[0].end == pair[1].offset));
    assert!(
        items
            .iter()
            .all(|item| !matches!(item.token, Token::Unknown { .. }))
    );
    assert_eq!(
        items[3].token,
        Token::Command {
            family: Family::Access,
            code: b'a',
            fixed: b"",
            argument: b"Sysop".to_vec(),
        }
    );
    assert_eq!(
        items[9].token,
        Token::Repeat {
            byte: b'X',
            count: 4
        }
    );
}

#[test]
fn separates_binary_operands_and_reports_truncation() {
    let input = b"\x17r\x19\x0f my option\r\n\x16\x19\x03a\x19b\x04\x06\xff\x19X";
    let mut decoder = Decoder::new(input);
    let menu = decoder.next().unwrap().unwrap();
    assert_eq!(
        menu.token,
        Token::Command {
            family: Family::Maximus,
            code: b'r',
            fixed: b"\x19\x0f",
            argument: b" my option".to_vec(),
        }
    );
    assert_eq!(decoder.next().unwrap().unwrap().offset, menu.end);
    assert_eq!(
        decoder.next().unwrap().unwrap().token,
        Token::Unknown {
            family: Family::Data,
            code: 255
        }
    );
    assert!(decoder.next().unwrap().is_err());
    assert!(decoder.next().is_none());
}

#[test]
fn every_short_input_advances_or_reports_an_error() {
    for leading in 0..=255 {
        for following in 0..=255 {
            let bytes = [leading, following];
            assert!(Decoder::new(&bytes).count() <= bytes.len());
        }
    }
}

#[test]
#[ignore = "requires locally generated reference files; set MAX_MECCA_REFERENCE"]
fn decodes_lab_displays() {
    let root = std::env::var_os("MAX_MECCA_REFERENCE").expect("set MAX_MECCA_REFERENCE");
    let mut count = 0;
    for subdir in ["Hlp", "Misc", "Rip"] {
        for entry in Path::new(&root).join(subdir).read_dir().unwrap() {
            let path = entry.unwrap().path();
            if !path.extension().is_some_and(|ext| {
                ["bbs", "gbs", "rbs"]
                    .iter()
                    .any(|kind| ext.eq_ignore_ascii_case(kind))
            }) {
                continue;
            }
            count += 1;
            let input = std::fs::read(&path).unwrap();
            for item in Decoder::new(&input) {
                let item = item.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                assert!(
                    !matches!(item.token, Token::Unknown { .. }),
                    "{}: {item:?}",
                    path.display()
                );
            }
        }
    }
    assert!(count >= 77, "decoded only {count} reference files");
}
