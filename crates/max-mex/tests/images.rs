//! Independently encoded fixture: a zero-argument main calling a host routine with a literal.
#![allow(clippy::unwrap_used)]

use max_mex::Program;

const CALL_FIXUP: usize = 48 + 4 * 22 + 42 + 5 + 6 + 36 + 36;

fn fixture() -> Vec<u8> {
    fn record(bytes: &mut Vec<u8>, name: &[u8], number: u32) {
        bytes.extend_from_slice(name);
        bytes.resize(bytes.len() + 32 - name.len(), 0);
        bytes.extend_from_slice(&number.to_le_bytes());
    }
    let mut image = b"MEX Virtual Machine\x1a".to_vec();
    for value in [4_u32, 1, 1, 1, 8192, 2048, 5] {
        image.extend(value.to_le_bytes());
    }
    for (op, form, flags) in [(24, 0, 0), (27, 3, 1), (29, 0, 0), (25, 0, 0)] {
        image.extend([op, form, flags]);
        image.resize(image.len() + 19, 0);
    }
    record(&mut image, b"", 5);
    image.extend([0, 1]);
    image.extend(1_u32.to_le_bytes());
    image.extend([3, 0, b'A', 0x82, b'\n']);
    image.extend(1_u16.to_le_bytes());
    image.extend(1_u32.to_le_bytes());
    record(&mut image, b"main", 0);
    record(&mut image, b"emit", 1);
    image.extend(2_u32.to_le_bytes());
    image
}

#[test]
fn disassembly_identifies_literals_function_labels_and_named_calls() {
    let program = Program::parse(&fixture()).unwrap();
    let mut listing = String::new();
    program.disassemble(&mut listing).unwrap();
    assert!(listing.contains("MEX 4 quads, 5 global bytes, 2048 stack bytes, 8192 heap bytes"));
    assert!(listing.contains(r#"global $0 [5] = b"\x03\x00A\x82\n""#));
    assert!(listing.contains("\nmain:\n00000 Enter"));
    assert!(listing.contains("00001 Arg        String $0+0x0"));
    assert!(listing.contains("00002 Call       Byte emit"));
}

#[test]
fn rejects_invalid_fixups_and_truncation() {
    let valid = fixture();
    for end in 0..valid.len() {
        assert!(Program::parse(&valid[..end]).is_err(), "prefix {end}");
    }
    for site in [0_u32, 4, u32::MAX] {
        let mut malformed = valid.clone();
        malformed[CALL_FIXUP..].copy_from_slice(&site.to_le_bytes());
        assert!(Program::parse(&malformed).is_err());
    }
}

#[test]
fn mutated_records_never_panic() {
    let valid = fixture();
    for index in 0..valid.len() {
        let mut mutated = valid.clone();
        for byte in [0, 0x1a, 0x7f, 0xff] {
            mutated[index] = byte;
            if let Ok(program) = Program::parse(&mutated) {
                program.disassemble(&mut String::new()).unwrap();
            }
        }
    }
}
