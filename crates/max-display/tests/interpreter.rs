//! Screen and control-flow tests for compiled displays.

use std::future::{Future, ready};
use std::io;

use max_core::access::{AccessClass, AccessContext, AccessEvaluator};
use max_display::files::{self, Document, Format, Source, Variant};
use max_display::interpreter::{Action, DisplayError, Host, Profile, Response, render};
use max_paths::SysPath;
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

    fn load(&mut self, name: &str) -> impl Future<Output = io::Result<Document>> {
        ready(match name {
            "help" => Ok(b"Linked\r\n".to_vec().into()),
            "bye" => Ok(b"Exit\r\n".to_vec().into()),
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
                art: files::ArtOptions::default(),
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
            art: files::ArtOptions::default(),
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
        art: files::ArtOptions::default(),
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

#[tokio::test]
async fn resolves_localized_and_mode_specific_displays_without_leaking_rip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("Misc")).unwrap();
    for (name, bytes) in [
        ("Logo.BBS", b"Default".as_slice()),
        ("Logo.FR.BBS", b"Bonjour"),
        ("Logo.GBS", b"Graphics"),
        ("Logo.RIP", b"!|*|e\r\n"),
        ("Plain.ANS", b"\x1b[31mRed\x1b[0m\x1aEOF"),
        ("Logo.AVT", b"\x16\x01\x0fAvatar"),
    ] {
        std::fs::write(root.join("Misc").join(name), bytes).unwrap();
    }
    let paths = SysPath::new(root).unwrap();
    let tty = Variant {
        mode: VideoMode::Tty,
        rip: false,
        language: Some("fr"),
    };
    let ansi = Variant {
        mode: VideoMode::Ansi,
        ..tty
    };
    for (name, variant, expected_format, expected) in [
        ("misc\\logo", tty, Format::Compiled, b"Bonjour".as_slice()),
        ("misc\\logo", ansi, Format::Compiled, b"Graphics"),
        (
            "misc\\logo",
            Variant { rip: true, ..ansi },
            Format::Rip,
            b"!|*|e\r\n",
        ),
        ("misc\\plain.ans", tty, Format::Ansi, b"Red"),
        ("misc\\logo.avt", tty, Format::Avatar, b"Avatar"),
    ] {
        let Source::File(path, format) = files::resolve(&paths, name, variant).unwrap() else {
            panic!("expected display file");
        };
        assert_eq!(format, expected_format);
        let access = AccessEvaluator::default();
        let user = caller(10);
        let profile = Profile {
            access: &access,
            caller: &user,
            class_keys: &[],
            rip: variant.rip,
            columns: 80,
            art: files::ArtOptions::default(),
        };
        let mut host = TestHost::new();
        render(
            files::read(path, format).await.unwrap(),
            TerminalEncoder::new(variant.mode, OutputCharset::Utf8),
            &profile,
            &mut host,
        )
        .await
        .unwrap();
        assert_eq!(host.screen.raw(), expected);
    }
    assert!(files::resolve(&paths, "misc\\logo.rip", tty).is_err());
    assert!(files::resolve(&paths, "..\\logo", tty).is_err());
    assert_eq!(
        files::resolve(&paths, ":cover", tty).unwrap(),
        Source::Mex("cover".into())
    );
}

#[tokio::test]
async fn truecolour_ansi_art_is_mapped_at_each_session_depth() {
    use max_term::ColourDepth;
    use max_term::harness::CellColour;

    for (depth, expected) in [
        (ColourDepth::Classic16, CellColour::Indexed(9)),
        (ColourDepth::Indexed256, CellColour::Indexed(203)),
        (ColourDepth::TrueColor, CellColour::Rgb(255, 85, 85)),
    ] {
        let mut host = TestHost::new();
        render(
            Document {
                format: Format::Ansi,
                bytes: b"\x1b[38;2;255;85;85mA\x1b[48:5:25mB".to_vec(),
            },
            TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8).with_colour(depth, false),
            &Profile {
                access: &AccessEvaluator::default(),
                caller: &caller(10),
                class_keys: &[],
                rip: false,
                columns: 80,
                art: files::ArtOptions::default(),
            },
            &mut host,
        )
        .await
        .unwrap();
        assert_eq!(host.screen.text().trim_end(), "AB");
        assert_eq!(host.screen.cell(0, 0).unwrap().foreground, expected);
        assert_eq!(host.screen.cell(0, 1).unwrap().foreground, expected);
    }
}

#[tokio::test]
async fn sauce_metadata_is_removed_and_supported_hints_are_applied() {
    for comments in [false, true] {
        let mut record = [0; 128];
        record[..7].copy_from_slice(b"SAUCE00");
        record[94..98].copy_from_slice(&[1, 1, 4, 0]);
        record[104] = u8::from(comments);
        record[105] = 1;
        record[106..113].copy_from_slice(b"IBM VGA");
        let mut bytes = b"ABCDE\x1a".to_vec();
        if comments {
            bytes.extend_from_slice(b"COMNT");
            bytes.extend([b'X'; 64]);
        }
        bytes.extend(record);
        let (body, sauce) = max_display::sauce::split(&bytes);
        assert_eq!(body, b"ABCDE");
        assert_eq!(sauce.unwrap().comments().count(), usize::from(comments));
        let mut host = TestHost::new();
        render(
            Document {
                format: Format::Ansi,
                bytes,
            },
            TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8),
            &Profile {
                access: &AccessEvaluator::default(),
                caller: &caller(10),
                class_keys: &[],
                rip: false,
                columns: 80,
                art: files::ArtOptions {
                    ice_colour: true,
                    extensions: max_term::Extensions {
                        font_selection: true,
                        ..Default::default()
                    },
                },
            },
            &mut host,
        )
        .await
        .unwrap();
        assert_eq!(host.screen.text().trim_end(), "ABCD\nE");
        assert!(host.screen.raw().starts_with(b"\x1b[?33h\x1b[0;0 D"));
        assert!(host.screen.raw().ends_with(b"\x1b[?33l"));
    }
}
