//! Screen and control-flow tests for compiled displays.

use std::future::{Future, ready};
use std::io;

use max_core::access::{AccessClass, AccessContext, AccessEvaluator};
use max_display::interpreter::{Action, DisplayError, Host, Profile, Response, render};
use max_term::harness::VirtualScreen;
use max_term::{OutputCharset, TerminalEncoder, VideoMode};

struct TestHost {
    screen: VirtualScreen,
    actions: Vec<String>,
}

impl TestHost {
    fn new() -> Self {
        Self {
            screen: VirtualScreen::new(8, 24, OutputCharset::Utf8),
            actions: Vec::new(),
        }
    }
}

impl Host for TestHost {
    fn write(&mut self, bytes: &[u8]) -> impl Future<Output = io::Result<()>> {
        self.screen.feed(bytes);
        ready(Ok(()))
    }

    fn load(&mut self, name: &str) -> impl Future<Output = io::Result<Vec<u8>>> {
        ready(match name {
            "help" => Ok(b"Linked\r\n".to_vec()),
            "bye" => Ok(b"Exit\r\n".to_vec()),
            _ => Err(io::Error::new(io::ErrorKind::NotFound, name)),
        })
    }

    fn action(&mut self, action: Action<'_>) -> impl Future<Output = io::Result<Response>> {
        self.actions.push(format!("{action:?}"));
        ready(Ok(match action {
            Action::Command { code: b'R', .. } => Response::Choice(b'Y'),
            Action::Command { .. } => Response::Unsupported,
            _ => Response::Continue,
        }))
    }
}

fn caller(privilege: u16) -> AccessContext {
    AccessContext {
        privilege,
        real_privilege: privilege,
        keys: u32::from(privilege > 10),
        name: "Ada Lovelace".into(),
        alias: String::new(),
    }
}

#[tokio::test]
async fn reference_display_selects_privilege_and_terminal_mode() {
    let access = AccessEvaluator::new(vec![AccessClass {
        name: "Sysop".into(),
        aliases: vec![],
        level: 100,
    }]);
    // The independently compiled probe in max-legacy, minus its unreachable tail.
    let display = b"\x0c\x16\x01\x10\x8fDisplay\r\n\x10aSysop Restricted\r\n\
        \x17Lhelp \x0fFbye \x0fQ";
    for (mode, level, expected) in [
        (VideoMode::Tty, 10, "\nDisplay\nLinked\nExit"),
        (VideoMode::Ansi, 100, "Display\nRestricted\nLinked\nExit"),
    ] {
        let mut host = TestHost::new();
        render(
            display.to_vec(),
            TerminalEncoder::new(mode, OutputCharset::Utf8),
            &Profile {
                access: &access,
                caller: &caller(level),
                class_keys: &[],
                rip: false,
                columns: 80,
            },
            &mut host,
        )
        .await
        .unwrap();
        assert_eq!(host.screen.text().trim_end(), expected);
    }
}

#[tokio::test]
async fn actions_and_guards_keep_their_order_across_a_link() {
    let mut host = TestHost::new();
    let display = b"\x06\x06\r\n\x0fGnot RIP\x0fI\x0fRmenu \x0fUYYes\r\n\
        \x17kN1 Hidden\r\n\x17kI1 Visible\r\n\x17L:door \x17r\x01\x02 option\r\n\x04";
    render(
        display.to_vec(),
        TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8),
        &Profile {
            access: &AccessEvaluator::default(),
            caller: &caller(100),
            class_keys: &[],
            rip: false,
            columns: 80,
        },
        &mut host,
    )
    .await
    .unwrap();
    assert_eq!(host.screen.text().trim_end(), "Ada\nYes\nVisible");
    assert_eq!(
        host.actions,
        [
            "Command { family: Flow, code: 82, fixed: [], argument: [109, 101, 110, 117] }",
            "Mex(\"door\")",
            "Menu { operation: 258, argument: [32, 111, 112, 116, 105, 111, 110] }",
            "More",
        ]
    );
}

#[tokio::test]
async fn malformed_and_cyclic_gotos_fail_explicitly() {
    let caller = caller(10);
    let profile = Profile {
        access: &AccessEvaluator::default(),
        caller: &caller,
        class_keys: &[],
        rip: false,
        columns: 80,
    };
    let encoder = TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8);
    let mut host = TestHost::new();
    assert!(matches!(
        render(
            b"\x0fV99999 ".to_vec(),
            encoder.clone(),
            &profile,
            &mut host
        )
        .await,
        Err(DisplayError::Jump(0))
    ));
    assert!(matches!(
        render(b"\x0fV00000 ".to_vec(), encoder, &profile, &mut host).await,
        Err(DisplayError::Limit)
    ));
}
