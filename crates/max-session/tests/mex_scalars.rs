//! VM-level coverage of the documented byte-string and clock intrinsic ABI.
#![allow(clippy::unwrap_used)]

#[path = "support/mex_image.rs"]
mod mex_image;

use jiff::{Timestamp, civil::date, tz::TimeZone};
use max_mex::{HostCall, Intrinsics, Limits, Program, Vm, VmError};
use max_session::mex::scalars;
use mex_image::Arg::{self, Byte, Dword, Ref, Text, Word};

struct Scalars;

impl Intrinsics for Scalars {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        if scalars::invoke(name, call)? {
            Ok(())
        } else {
            Err(VmError::Import(name.to_owned()))
        }
    }
}

struct Output {
    word: u16,
    dword: u32,
    text: Vec<u8>,
    data: Vec<u8>,
}

// Unlike the shared smoke-test helper, this fixture copies the string/dword
// return registers into a global so assertions inspect actual VM results.
fn run(name: &str, args: &[Arg<'_>], setup: impl FnOnce(&mut Vm<'_>)) -> Result<Output, VmError> {
    fn symbol(bytes: &mut Vec<u8>, name: &str, number: u32) {
        bytes.extend(name.as_bytes());
        bytes.resize(bytes.len() + 32 - name.len(), 0);
        bytes.extend(number.to_le_bytes());
    }
    let mut code = vec![[0_u8; 22]];
    code[0][0] = 24;
    let mut literals = Vec::new();
    for arg in args.iter().rev() {
        let mut quad = [0; 22];
        quad[0] = 27;
        quad[2] = 1;
        match arg {
            Byte(value) => {
                quad[1] = 0;
                quad[4] = *value;
            }
            Word(value) => {
                quad[1] = 1;
                quad[4..6].copy_from_slice(&value.to_le_bytes());
            }
            Dword(value) => {
                quad[1] = 2;
                quad[4..8].copy_from_slice(&value.to_le_bytes());
            }
            Text(value) => {
                quad[1] = 3;
                let mut data = u16::try_from(value.len()).unwrap().to_le_bytes().to_vec();
                data.extend(*value);
                literals.push((code.len(), data));
            }
            Ref(offset) => {
                quad[0] = 28;
                quad[1] = 6;
                quad[2] = 2;
                quad[6..10].copy_from_slice(&(offset + 2).to_le_bytes());
            }
        }
        code.push(quad);
    }
    let mut call = [0; 22];
    call[0] = 29;
    let call_ip = u32::try_from(code.len()).unwrap();
    code.push(call);
    for (form, register, target) in [(2, 4000_u32, 900_u32), (3, 6000, 904)] {
        let mut capture = [0; 22];
        capture[0] = 14;
        capture[1] = form;
        capture[4] = 2;
        capture[6..10].copy_from_slice(&register.to_le_bytes());
        capture[12..16].copy_from_slice(&(target + 2).to_le_bytes());
        code.push(capture);
    }
    let mut ret = [0; 22];
    ret[0] = 25;
    code.push(ret);
    let mut bytes = b"MEX Virtual Machine\x1a".to_vec();
    for number in [
        u32::try_from(code.len()).unwrap(),
        1 + u32::try_from(literals.len()).unwrap(),
        1,
        1,
        262_144,
        4096,
        1024 + literals
            .iter()
            .map(|(_, data)| u32::try_from(data.len()).unwrap())
            .sum::<u32>(),
    ] {
        bytes.extend(number.to_le_bytes());
    }
    for quad in code {
        bytes.extend(quad);
    }
    symbol(&mut bytes, "test", 1024);
    bytes.extend([1, 0]);
    bytes.extend(0_u32.to_le_bytes());
    for (ip, data) in literals {
        symbol(&mut bytes, "", u32::try_from(data.len()).unwrap());
        bytes.extend([0, 1]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(data);
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend(u32::try_from(ip).unwrap().to_le_bytes());
    }
    symbol(&mut bytes, "main", 0);
    symbol(&mut bytes, name, 1);
    bytes.extend(call_ip.to_le_bytes());
    let program = Program::parse(&bytes).unwrap();
    let mut vm = Vm::new(&program)?;
    setup(&mut vm);
    let result = vm.run(b"", &mut Scalars, Limits::default())?;
    let data = vm.global("test")?.to_vec();
    Ok(Output {
        word: result.cast_unsigned(),
        dword: u32::from_le_bytes(data[900..904].try_into().unwrap()),
        text: vm.global_string("test", 904)?.to_vec(),
        data,
    })
}

fn evaluate(name: &str, args: &[Arg<'_>]) -> Output {
    run(name, args, |_| {}).unwrap()
}

#[test]
fn numeric_conversions_are_width_specific_and_parse_decimal_prefixes() {
    for (name, args, expected) in [
        ("itostr", vec![Word(32767)], "32767"),
        ("itostr", vec![Word(32768)], "-32768"),
        ("itostr", vec![Word(u16::MAX)], "-1"),
        ("uitostr", vec![Word(u16::MAX)], "65535"),
        ("ltostr", vec![Dword(0x8000_0000)], "-2147483648"),
        ("ltostr", vec![Dword(0x7fff_ffff)], "2147483647"),
        ("ultostr", vec![Dword(u32::MAX)], "4294967295"),
        ("ultostr", vec![Dword(0)], "0"),
    ] {
        assert_eq!(evaluate(name, &args).text, expected.as_bytes(), "{name}");
    }
    for (input, expected) in [
        (&b"\t\r\n -123tail"[..], (-123_i32).cast_unsigned()),
        (b"+42.75", 42),
        (b"nothing", 0),
        (b" + 10", 0),
        (b"--1", 0),
        (b"", 0),
        (b"2147483648", 0x8000_0000),
        (b"4294967296", 0),
        (b"-4294967297", u32::MAX),
        (b"21\x00009", 21),
        (b"0x20", 0),
    ] {
        assert_eq!(evaluate("strtol", &[Text(input)]).dword, expected);
        assert_eq!(
            evaluate("strtoi", &[Text(input)]).word,
            u16::from_le_bytes(expected.to_le_bytes()[..2].try_into().unwrap())
        );
    }
}

#[test]
fn lengths_and_substrings_preserve_byte_payloads_and_clamp_bounds() {
    for (input, expected) in [(&b""[..], 0), (b"a\0\xffb", 4)] {
        assert_eq!(evaluate("strlen", &[Text(input)]).word, expected);
    }
    for (start, length, expected) in [
        (1, 3, &b"a\0\xff"[..]),
        (2, 99, &b"\0\xffb"[..]),
        (5, 1, &b""[..]),
        (32767, 1, &b""[..]),
        (u16::MAX, 1, &b"a"[..]),
        (1, u16::MAX, &b""[..]),
        (3, 0, &b""[..]),
    ] {
        assert_eq!(
            evaluate("substr", &[Text(b"a\0\xffb"), Word(start), Word(length)]).text,
            expected
        );
    }
    assert!(matches!(
        run("substr", &[Text(b"abc"), Word(0), Word(1)], |_| {}),
        Err(VmError::Host(_))
    ));
    assert_eq!(evaluate("strlen", &[Text(&vec![0xff; 65000])]).word, 65000);
}

#[test]
fn searches_use_one_based_byte_positions_in_both_directions() {
    for (source, needle, expected) in [
        (&b"ababc"[..], &b"abc"[..], 3),
        (b"aaaab", b"aaab", 2),
        (b"a\0\xffb", b"\0\xff", 2),
        (b"abc", b"d", 0),
        (b"", b"x", 0),
        (b"abc", b"", 0),
        (b"", b"", 0),
        (b"a", b"longer", 0),
    ] {
        assert_eq!(
            evaluate("strfind", &[Text(source), Text(needle)]).word,
            expected
        );
    }
    for (name, start, character, expected) in [
        ("stridx", 0, b'a'.into(), 1),
        ("stridx", 2, b'a'.into(), 4),
        ("stridx", u16::MAX, b'a'.into(), 1),
        ("stridx", 8, b'a'.into(), 0),
        ("stridx", 1, 0x100, 2),
        ("strridx", 0, b'a'.into(), 4),
        ("strridx", 99, b'a'.into(), 4),
        ("strridx", 3, b'a'.into(), 1),
        ("strridx", u16::MAX, b'a'.into(), 4),
        ("strridx", 1, b'b'.into(), 0),
        ("strridx", 4, 0xff, 3),
    ] {
        assert_eq!(
            evaluate(name, &[Text(b"a\0\xffa"), Word(start), Word(character)]).word,
            expected,
            "{name} start {start}"
        );
    }
    assert_eq!(evaluate("strridx", &[Text(b""), Word(0), Word(0)]).word, 0);
}

#[test]
fn padding_preserves_contents_and_has_a_bounded_width() {
    for (name, width, fill, expected) in [
        ("strpad", 5, b'.', &b"abc.."[..]),
        ("strpadleft", 5, b'.', &b"..abc"[..]),
        ("strpad", 3, b'.', &b"abc"[..]),
        ("strpadleft", 2, b'.', &b"abc"[..]),
        ("strpad", 0, b'.', &b"abc"[..]),
        ("strpadleft", u16::MAX, b'.', &b"abc"[..]),
        ("strpad", 5, 0, &b"abc\0\0"[..]),
    ] {
        assert_eq!(
            evaluate(name, &[Text(b"abc"), Word(width), Byte(fill)]).text,
            expected
        );
    }
    let largest = evaluate("strpadleft", &[Text(b"\0\xff"), Word(32768), Byte(b'x')]);
    assert_eq!(largest.text.len(), 32768);
    assert!(largest.text[..32766].iter().all(|byte| *byte == b'x'));
    assert_eq!(&largest.text[32766..], b"\0\xff");
    assert_eq!(
        evaluate("strpad", &[Text(b"x"), Word(32769), Byte(b'.')]).text,
        b"x"
    );
}

#[test]
fn case_and_trim_are_ascii_c_string_operations() {
    for (name, input, expected) in [
        ("strupper", &b"aBz09\x82\xff"[..], &b"ABZ09\x82\xff"[..]),
        ("strlower", b"aBZ09\x82\xff", b"abz09\x82\xff"),
        ("strupper", b"abc\0def", b"ABC"),
        ("strlower", b"", b""),
    ] {
        assert_eq!(evaluate(name, &[Text(input)]).text, expected);
    }
    for (input, chars, expected) in [
        (&b".. x .."[..], &b". "[..], &b"x"[..]),
        (b"...", b".", b""),
        (b"", b".", b""),
        (b" .x. ", b".", b" .x. "),
        (b".x.", b"", b".x."),
        (b"..x..\0other", b".", b"x"),
        (b"\xffx\xff", b"\xff\0x", b"x"),
    ] {
        assert_eq!(
            evaluate("strtrim", &[Text(input), Text(chars)]).text,
            expected
        );
    }
}

#[test]
fn tokenizer_updates_only_its_cursor_and_accepts_referenced_strings() {
    for (source, separators, position, expected, next) in [
        (&b" ,one,,two "[..], &b", "[..], 0, &b"one"[..], 6),
        (b" ,one,,two ", b", ", 6, b"two", 11),
        (b" ,one,,two ", b", ", 11, b"", 12),
        (b" ,one,,two ", b", ", 12, b"", 12),
        (b"one", b"", 2, b"ne", 4),
        (b"one", b",", 99, b"", 99),
        (b"one", b",", u16::MAX, b"", u16::MAX),
        (b"", b",", 0, b"", 0),
        (b",,,", b",", 1, b"", 4),
        (b"a\0b,c", b",", 0, b"a", 2),
        (b"a,b", b"\0,", 0, b"a,b", 4),
    ] {
        let output = run("strtok", &[Ref(0), Text(separators), Ref(10)], |vm| {
            let mut data = vec![0x5a; 1024];
            data[..6].fill(0);
            data[10..12].copy_from_slice(&position.to_le_bytes());
            vm.set_global("test", &data).unwrap();
            vm.set_global_string("test", 0, source).unwrap();
        })
        .unwrap();
        assert_eq!(output.text, expected, "cursor {position}");
        assert_eq!(&output.data[10..12], &next.to_le_bytes());
        assert_eq!(&output.data[6..10], &[0x5a; 4]);
        assert_eq!(output.data[12], 0x5a);
    }
    let mut source = vec![b' '; 40000];
    source.push(b'x');
    let output = run("strtok", &[Text(&source), Text(b" "), Ref(10)], |vm| {
        let mut data = vec![0; 1024];
        data[10..12].copy_from_slice(&40000_u16.to_le_bytes());
        vm.set_global("test", &data).unwrap();
    })
    .unwrap();
    assert_eq!(output.text, b"x");
    assert_eq!(&output.data[10..12], &40002_u16.to_le_bytes());
}

fn stamp_data(vm: &mut Vm<'_>, stamp: [u8; 6]) {
    let mut data = vec![0x5a; 1024];
    data[10..16].copy_from_slice(&stamp);
    vm.set_global("test", &data).unwrap();
}

#[test]
fn stamp_format_and_epoch_conversion_use_six_byte_local_dates() {
    for (stamp, expected) in [
        ([29, 2, 44, 13, 7, 29], "Feb-29-24 13:07:58"),
        ([1, 1, 0, 0, 0, 0], "Jan-01-80 00:00:00"),
        ([31, 12, 127, 23, 59, 29], "Dec-31-07 23:59:58"),
        ([0; 6], " "),
    ] {
        assert_eq!(
            run("stamp_string", &[Ref(10)], |vm| stamp_data(vm, stamp))
                .unwrap()
                .text,
            expected.as_bytes()
        );
    }
    let local = date(2024, 2, 29).at(13, 7, 58, 0);
    let seconds =
        u32::try_from(TimeZone::system().to_timestamp(local).unwrap().as_second()).unwrap();
    let output = run("stamp_to_long", &[Ref(10)], |vm| {
        stamp_data(vm, [29, 2, 44, 13, 7, 29]);
    })
    .unwrap();
    assert_eq!(output.dword, seconds);
    assert_eq!(output.data[9], 0x5a);
    assert_eq!(output.data[16], 0x5a);
}

#[test]
fn epoch_to_stamp_rounds_seconds_and_preserves_surrounding_bytes() {
    for seconds in [1_709_210_879, 2_147_483_648, u32::MAX] {
        let local = Timestamp::from_second(i64::from(seconds))
            .unwrap()
            .to_zoned_datetime(TimeZone::system())
            .datetime();
        let output = run("long_to_stamp", &[Dword(seconds), Ref(10)], |vm| {
            stamp_data(vm, [0; 6]);
        })
        .unwrap();
        assert_eq!(
            &output.data[10..16],
            &[
                local.day().cast_unsigned(),
                local.month().cast_unsigned(),
                u8::try_from(local.year() - 1980).unwrap(),
                local.hour().cast_unsigned(),
                local.minute().cast_unsigned(),
                local.second().cast_unsigned() / 2,
            ]
        );
        assert_eq!(output.data[9], 0x5a);
        assert_eq!(output.data[16], 0x5a);
        let packed: [u8; 6] = output.data[10..16].try_into().unwrap();
        let round_trip = run("stamp_to_long", &[Ref(10)], |vm| stamp_data(vm, packed)).unwrap();
        assert_eq!(
            round_trip.dword,
            seconds - u32::from(local.second() % 2 != 0)
        );
    }
}

#[test]
fn local_stamp_conversion_uses_the_dates_own_time_zone_rules() {
    for (month, day, hour, minute) in [
        (1, 15, 12, 0),
        (7, 15, 12, 0),
        (3, 10, 2, 30),
        (11, 3, 1, 30),
    ] {
        let civil = date(2024, month, day).at(hour, minute, 0, 0);
        let expected = TimeZone::system().to_timestamp(civil).unwrap().as_second();
        let stamp = [
            day.cast_unsigned(),
            month.cast_unsigned(),
            44,
            hour.cast_unsigned(),
            minute.cast_unsigned(),
            0,
        ];
        let output = run("stamp_to_long", &[Ref(10)], |vm| stamp_data(vm, stamp)).unwrap();
        assert_eq!(i64::from(output.dword), expected);
    }
}

#[test]
fn current_clock_intrinsics_are_bounded_by_observed_local_time() {
    let before = Timestamp::now().as_second();
    let current = evaluate("time", &[]).dword;
    let after = Timestamp::now().as_second();
    assert!((before..=after).contains(&i64::from(current)));

    let before = Timestamp::now().as_second();
    let output = run("timestamp", &[Ref(10)], |vm| stamp_data(vm, [0; 6])).unwrap();
    let after = Timestamp::now().as_second();
    let packed = output.data[10..16].try_into().unwrap();
    assert_eq!(output.word, 0);
    assert_eq!(output.data[9], 0x5a);
    assert_eq!(output.data[16], 0x5a);
    let result = run("stamp_to_long", &[Ref(10)], |vm| stamp_data(vm, packed)).unwrap();
    assert!((before - 1..=after).contains(&i64::from(result.dword)));
}

#[test]
fn invalid_dates_references_and_argument_forms_fail_explicitly() {
    for stamp in [
        [0; 6],
        [29, 2, 43, 0, 0, 0],
        [31, 4, 44, 0, 0, 0],
        [1, 13, 44, 0, 0, 0],
        [1, 1, 128, 0, 0, 0],
        [1, 1, 44, 24, 0, 0],
        [1, 1, 44, 0, 60, 0],
        [1, 1, 44, 0, 0, 30],
        [31, 12, 127, 23, 59, 29],
        [255; 6],
    ] {
        assert!(matches!(
            run("stamp_to_long", &[Ref(10)], |vm| stamp_data(vm, stamp)),
            Err(VmError::Host(_))
        ));
        if stamp != [0; 6] && stamp != [31, 12, 127, 23, 59, 29] {
            assert!(matches!(
                run("stamp_string", &[Ref(10)], |vm| stamp_data(vm, stamp)),
                Err(VmError::Host(_))
            ));
        }
    }
    assert!(matches!(
        run("long_to_stamp", &[Dword(0), Ref(10)], |_| {}),
        Err(VmError::Host(_))
    ));
    assert!(matches!(
        run("stamp_to_long", &[Ref(u32::MAX - 2)], |_| {}),
        Err(VmError::Address)
    ));
    for (name, args) in [
        ("strlen", vec![Word(1)]),
        ("itostr", vec![Dword(1)]),
        ("ltostr", vec![Word(1)]),
        ("timestamp", vec![Word(1)]),
        ("substr", vec![Text(b"one")]),
        ("strpad", vec![Text(b"a"), Word(3), Word(b'.'.into())]),
        ("strtok", vec![Text(b"a"), Text(b","), Word(0)]),
    ] {
        assert!(matches!(run(name, &args, |_| {}), Err(VmError::Arguments)));
    }
}

#[test]
fn unknown_names_and_session_time_services_remain_unhandled_without_arguments() {
    struct Probe(bool);
    impl Intrinsics for Probe {
        fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
            self.0 = scalars::invoke(name, call)?;
            Ok(())
        }
    }
    for name in [
        "unknown",
        "STRLEN",
        "timeon",
        "timeleft",
        "timeadjust",
        "timeadjustsoft",
    ] {
        let mut host = Probe(true);
        mex_image::invoke(name, &[], &mut host, |_| {});
        assert!(!host.0, "{name}");
    }
}
