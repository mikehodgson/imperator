//! Terminal imports exercised using independently encoded VM calls.
#![allow(clippy::unwrap_used)]

#[path = "support/mex_image.rs"]
mod image;

use image::{Arg::*, invoke, try_invoke};
use imp_mex::VmError;
use imp_session::mex::terminal::{Request, Response, Terminal, TerminalIntrinsics};
use std::{collections::VecDeque, time::Duration};

struct Endpoint(VecDeque<(Request, Response)>);

impl Terminal for Endpoint {
    fn request(&mut self, request: Request, remaining: Duration) -> Result<Response, VmError> {
        assert!(remaining > Duration::ZERO && remaining <= Duration::from_secs(5));
        let (expected, response) = self.0.pop_front().unwrap();
        assert_eq!(request, expected);
        Ok(response)
    }
}

#[test]
fn typed_printing_preserves_bytes_and_integer_signs() {
    for (name, args, bytes) in [
        ("__printCHAR", vec![Byte(130)], vec![130]),
        ("__printUNSIGNED_CHAR", vec![Byte(255)], vec![255]),
        ("__printINT", vec![Word(65535)], b"-1".to_vec()),
        ("__printUNSIGNED_INT", vec![Word(65535)], b"65535".to_vec()),
        ("__printLONG", vec![Dword(u32::MAX)], b"-1".to_vec()),
        (
            "__printUNSIGNED_LONG",
            vec![Dword(u32::MAX)],
            b"4294967295".to_vec(),
        ),
        (
            "__printSTRING",
            vec![Text(b"\x16\x01\x1fhello\r\n")],
            b"\x16\x01\x1fhello\r\n".to_vec(),
        ),
    ] {
        let mut host = TerminalIntrinsics::new(Endpoint(VecDeque::from([(
            Request::Output(bytes),
            Response::Done,
        )])));
        invoke(name, &args, &mut host, |_| {});
        assert!(host.terminal.0.is_empty());
    }
}

#[test]
fn input_display_menu_and_paging_reach_the_endpoint() {
    let cases = [
        ("vidsync", vec![], Request::Flush, Response::Done),
        (
            "input_str",
            vec![Ref(0), Word(1), Byte(0), Word(0), Text(b"Name: ")],
            Request::Line {
                initial: Vec::new(),
                flags: 1,
                character: 0,
                maximum: 256,
                prompt: b"Name: ".to_vec(),
            },
            Response::Bytes(b"Caller".to_vec()),
        ),
        (
            "input_ch",
            vec![Word(2), Text(b"YN")],
            Request::Character {
                flags: 2,
                options: b"YN".to_vec(),
            },
            Response::Number(89),
        ),
        (
            "input_list",
            vec![
                Text(b"AB"),
                Word(4),
                Text(b"help"),
                Text(b"bad"),
                Text(b">"),
            ],
            Request::Selection {
                choices: b"AB".to_vec(),
                flags: 4,
                help: b"help".to_vec(),
                invalid: b"bad".to_vec(),
                prompt: b">".to_vec(),
            },
            Response::Number(65),
        ),
        (
            "getch",
            vec![],
            Request::GetCharacter,
            Response::Number(130),
        ),
        ("kbhit", vec![], Request::KeyAvailable, Response::Number(1)),
        (
            "display_file",
            vec![Text(br"misc\hello"), Ref(0)],
            Request::Display {
                name: br"misc\hello".to_vec(),
                nonstop: 0,
            },
            Response::Paging {
                proceed: true,
                nonstop: 1,
            },
        ),
        (
            "menu_cmd",
            vec![Word(12), Text(b"arguments")],
            Request::Menu {
                command: 12,
                arguments: b"arguments".to_vec(),
            },
            Response::Done,
        ),
        (
            "reset_more",
            vec![Ref(0)],
            Request::ResetMore,
            Response::Done,
        ),
        (
            "do_more",
            vec![Ref(0), Text(b"\x16\x01\x1f")],
            Request::More {
                nonstop: 0,
                colour: b"\x16\x01\x1f".to_vec(),
            },
            Response::Paging {
                proceed: false,
                nonstop: 1,
            },
        ),
    ];
    for (name, args, request, response) in cases {
        let mut host = TerminalIntrinsics::new(Endpoint(VecDeque::from([(request, response)])));
        invoke(name, &args, &mut host, |vm| {
            if name == "input_str" {
                assert_eq!(vm.global_string("test", 0).unwrap(), b"Caller");
            }
            if matches!(name, "display_file" | "do_more") {
                assert_eq!(vm.global("test").unwrap()[0], 1);
            }
        });
        assert!(host.terminal.0.is_empty());
    }
}

#[test]
fn local_state_and_output_mask_are_invocation_scoped() {
    let mut host = TerminalIntrinsics::new(Endpoint(VecDeque::new()));
    assert_eq!(invoke("set_output", &[Word(3)], &mut host, |_| {}), 0);
    invoke("__printSTRING", &[Text(b"hidden")], &mut host, |_| {});
    assert_eq!(invoke("set_output", &[Word(0)], &mut host, |_| {}), 3);
    assert_eq!(invoke("keyboard", &[Word(0)], &mut host, |_| {}), 1);
    assert_eq!(invoke("iskeyboard", &[], &mut host, |_| {}), 0);
    assert_eq!(invoke("snoop", &[Word(0)], &mut host, |_| {}), 1);
    assert_eq!(invoke("issnoop", &[], &mut host, |_| {}), 0);
    invoke("localkey", &[], &mut host, |_| {});
}

#[test]
fn endpoint_failures_and_oversized_input_abort_the_vm() {
    struct Disconnected;
    impl Terminal for Disconnected {
        fn request(&mut self, _: Request, _: Duration) -> Result<Response, VmError> {
            Err(VmError::Host("caller disconnected".to_owned()))
        }
    }
    let mut host = TerminalIntrinsics::new(Disconnected);
    assert!(matches!(
        try_invoke("getch", &[], &mut host, |_| {}),
        Err(VmError::Host(message)) if message == "caller disconnected"
    ));
    let mut host = TerminalIntrinsics::new(Endpoint(VecDeque::from([(
        Request::Line {
            initial: Vec::new(),
            flags: 0,
            character: 0,
            maximum: 3,
            prompt: Vec::new(),
        },
        Response::Bytes(b"too long".to_vec()),
    )])));
    assert!(matches!(
        try_invoke("input_str", &[Ref(0), Word(0), Byte(0), Word(3), Text(b"")], &mut host, |_| {}),
        Err(VmError::Host(message)) if message.contains("maximum")
    ));
}
