//! Independent packed calls exercise stateful miscellaneous imports.
#![allow(clippy::unwrap_used)]

#[path = "support/mex_image.rs"]
mod image;

use image::{Arg::*, invoke, try_invoke};
use max_mex::VmError;
use max_session::mex::misc::{MiscIntrinsics, Node, Request, Response, Services, StaticData};
use max_store::callers::CallerData;
use std::time::Duration;

struct Endpoint;
impl Services for Endpoint {
    fn request(&mut self, request: Request, remaining: Duration) -> Result<Response, VmError> {
        assert!(remaining <= Duration::from_secs(5));
        Ok(match request {
            Request::Width => Response::Number(132),
            Request::Height => Response::Number(43),
            Request::Carrier | Request::Ansi | Request::Rip | Request::RipSend(_, _) => {
                Response::Number(1)
            }
            Request::RipHasFile(_) => Response::FileSize(Some(4096)),
            Request::ChatStatus(0) => Response::Node(Some(Node {
                name: "Caller".into(),
                status: "Messages".into(),
                available: true,
            })),
            Request::ChatStatus(_) => Response::Node(None),
            Request::CallCount => Response::Number(1),
            Request::CallRead(0) => {
                let mut caller =
                    CallerData::new("Previous", 4, "2024-01-02T03:04:06".parse().unwrap());
                caller.files_up = 90_000;
                caller.minutes_added = -3;
                Response::Caller(Some(Box::new(caller)))
            }
            Request::CallRead(_) => Response::Caller(None),
            Request::TimeOn => Response::Number(123),
            Request::TimeLeft => Response::Number(456),
            Request::AdjustTime(delta, _) => Response::Number(delta.cast_unsigned()),
            Request::Protocol(_) | Request::Compressor(_) => Response::Text(b"Name".to_vec()),
            Request::TransferTime(_, _) => Response::Number(7),
            Request::ChatStart | Request::Size(_, _) | Request::Log(_) => Response::Done,
        })
    }
}

#[test]
fn shared_objects_preserve_namespaces_and_enforce_bounds() {
    let data = StaticData::default();
    let mut host = MiscIntrinsics::new(Endpoint, data.clone());
    assert_eq!(
        invoke("create_static_string", &[Text(b"key")], &mut host, |_| {}),
        0
    );
    assert_eq!(
        invoke(
            "create_static_data",
            &[Text(b"key"), Dword(4)],
            &mut host,
            |_| {}
        ),
        0
    );
    assert_eq!(
        invoke("create_static_string", &[Text(b"key")], &mut host, |_| {}),
        -3
    );
    assert_eq!(
        invoke(
            "set_static_string",
            &[Text(b"key"), Text(b"hello\0world")],
            &mut host,
            |_| {}
        ),
        0
    );
    let mut next = MiscIntrinsics::new(Endpoint, data);
    assert_eq!(
        invoke(
            "get_static_string",
            &[Text(b"key"), Ref(0)],
            &mut next,
            |vm| {
                assert_eq!(vm.global_string("test", 0).unwrap(), b"hello\0world");
            }
        ),
        0
    );
    assert_eq!(
        invoke(
            "set_static_data",
            &[Text(b"key"), Ref(0)],
            &mut next,
            |_| {}
        ),
        0
    );
    assert_eq!(
        invoke(
            "get_static_data",
            &[Text(b"key"), Ref(0)],
            &mut next,
            |vm| {
                assert_eq!(&vm.global("test").unwrap()[..4], &[0; 4]);
            }
        ),
        0
    );
    assert_eq!(
        invoke(
            "create_static_data",
            &[Text(b"huge"), Dword(u32::MAX)],
            &mut next,
            |_| {}
        ),
        -1
    );
    assert_eq!(
        invoke(
            "create_static_data",
            &[Text(b"empty"), Dword(0)],
            &mut next,
            |_| {}
        ),
        -2
    );
    for kind in ["data", "string"] {
        assert_eq!(
            invoke(
                &format!("destroy_static_{kind}"),
                &[Text(b"key")],
                &mut next,
                |_| {}
            ),
            0
        );
        assert_eq!(
            invoke(
                &format!("destroy_static_{kind}"),
                &[Text(b"key")],
                &mut next,
                |_| {}
            ),
            -1
        );
    }
}

#[test]
fn caller_cursor_chat_and_rip_write_packed_references() {
    let mut host = MiscIntrinsics::new(Endpoint, StaticData::default());
    assert_eq!(
        invoke("call_read", &[Dword(0), Ref(0)], &mut host, |_| {}),
        0
    );
    assert_eq!(invoke("call_open", &[], &mut host, |_| {}), 1);
    assert_eq!(
        invoke("call_read", &[Dword(0), Ref(0)], &mut host, |vm| {
            assert_eq!(vm.global_string("test", 0).unwrap(), b"Previous");
            let record = vm.global("test").unwrap();
            assert_eq!(&record[24..26], &4u16.to_le_bytes());
            assert_eq!(&record[44..46], &u16::MAX.to_le_bytes());
            assert_eq!(&record[60..62], &(-3i16).to_le_bytes());
        }),
        1
    );
    invoke("call_numrecs", &[], &mut host, |vm| {
        assert_eq!(&vm.global("test").unwrap()[900..904], &1u32.to_le_bytes());
    });
    assert_eq!(
        invoke("call_read", &[Dword(1), Ref(0)], &mut host, |_| {}),
        0
    );
    invoke("call_close", &[], &mut host, |_| {});
    assert_eq!(
        invoke("chat_querystatus", &[Ref(0)], &mut host, |vm| {
            assert_eq!(vm.global_string("test", 4).unwrap(), b"Caller");
            assert_eq!(vm.global_string("test", 10).unwrap(), b"Messages");
        }),
        1
    );
    assert_eq!(
        invoke(
            "rip_hasfile",
            &[Text(b"asset.ico"), Ref(0)],
            &mut host,
            |vm| {
                assert_eq!(&vm.global("test").unwrap()[..4], &4096u32.to_le_bytes());
            }
        ),
        1
    );
}

#[test]
fn services_stubs_and_sleep_obey_their_contracts() {
    let mut host = MiscIntrinsics::new(Endpoint, StaticData::default());
    for name in [
        "carrier",
        "term_width",
        "screen_width",
        "term_length",
        "screen_length",
        "ansi_detect",
        "rip_detect",
        "timeon",
        "timeleft",
        "chatstart",
    ] {
        invoke(name, &[], &mut host, |_| {});
    }

    for name in ["timeadjust", "timeadjustsoft"] {
        invoke(name, &[Dword(5)], &mut host, |_| {});
    }
    for name in ["protocol_num_to_name", "compressor_num_to_name"] {
        invoke(name, &[Byte(0)], &mut host, |_| {});
    }
    invoke("log", &[Text(b"test log")], &mut host, |_| {});
    invoke("set_textsize", &[Word(80), Word(25)], &mut host, |_| {});
    invoke(
        "rip_send",
        &[Text(b"asset.ico"), Word(1)],
        &mut host,
        |_| {},
    );
    invoke("xfertime", &[Word(0), Dword(100)], &mut host, |_| {});
    assert_eq!(
        invoke(
            "shell",
            &[Word(0), Text(b"never run this")],
            &mut host,
            |_| {}
        ),
        -1
    );
    assert_eq!(invoke("mdm_command", &[Text(b"AT")], &mut host, |_| {}), -1);
    for name in ["dcd_check", "time_check", "mdm_flow"] {
        invoke(name, &[Word(0)], &mut host, |_| {});
    }
    invoke("sleep", &[Word(0)], &mut host, |_| {});
    assert!(matches!(
        try_invoke("sleep", &[Word(u16::MAX)], &mut host, |_| {}),
        Err(VmError::TimeLimit)
    ));
}

#[test]
fn time_services_preserve_minute_results_and_signed_deltas() {
    let mut host = MiscIntrinsics::new(Endpoint, StaticData::default());
    for (name, args, expected) in [
        ("timeon", vec![], 123u32),
        ("timeleft", vec![], 456),
        (
            "timeadjust",
            vec![Dword((-60i32).cast_unsigned())],
            (-60i32).cast_unsigned(),
        ),
        ("timeadjustsoft", vec![Dword(30)], 30),
    ] {
        invoke(name, &args, &mut host, |vm| {
            assert_eq!(
                &vm.global("test").unwrap()[900..904],
                &expected.to_le_bytes()
            );
        });
    }
}
