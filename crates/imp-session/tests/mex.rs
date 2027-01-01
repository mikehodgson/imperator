//! Packed Maximus MEX fixtures exercised against the real user repository.
#![allow(clippy::unwrap_used)]

use std::{path::PathBuf, sync::Arc};

use imp_config::{
    AreaBarricade, FileArea, FileAreaFlag, FileAreaType, MessageArea, MessageBaseFormat,
    MessageRenum, MessageStyle, MessageStyleFlag, SourceLocation,
};
use imp_mex::{Argument, HostCall, Intrinsics, Limits, Program, Reference, VmError};
use imp_session::mex::{Display, Error, Instance, MessageState, SessionGlobals};
use imp_store::{
    Database,
    password::PasswordHash,
    users::{self, User, UserId},
};
use jiff::civil::date;

fn fixture(width: u8, spins: bool, user_size: u32) -> Arc<Program> {
    fn scalar(value: u32) -> [u8; 6] {
        let [a, b, c, d] = value.to_le_bytes();
        [a, b, c, d, 0, 0]
    }
    fn slot(offset: u8) -> [u8; 6] {
        [0, 0, offset, 0, 0, 0]
    }
    fn symbol(image: &mut Vec<u8>, name: &str, value: u32) {
        image.extend(name.as_bytes());
        image.resize(image.len() + 32 - name.len(), 0);
        image.extend(value.to_le_bytes());
    }
    let city_literal = b"\x06\x00Qu\x82bec";
    let globals = [
        (
            "usr",
            user_size,
            None,
            &[(1, 7), (2, 9), (2, 10), (2, 11), (2, 12)][..],
        ),
        ("marea", 42, None, &[(1, 6)][..]),
        ("farea", 40, None, &[(1, 5)][..]),
        ("msg", 14, None, &[(1, 4), (2, 13)][..]),
        ("id", 18, None, &[(1, 3)][..]),
        ("sys", 6, None, &[(1, 2)][..]),
        ("input", 6, None, &[(1, 1), (2, 14)][..]),
        (
            "",
            8,
            Some(&city_literal[..]),
            &[(1, 9), (1, 10), (1, 14)][..],
        ),
    ];
    let mut image = b"MEX Virtual Machine\x1a".to_vec();
    for value in [
        16_u32,
        8,
        1,
        1,
        8192,
        2048,
        globals.iter().map(|g| g.1).sum(),
    ] {
        image.extend(value.to_le_bytes());
    }
    let zero = scalar(0);
    let mut quad = |op, form, flags, left, right, result| {
        image.extend([op, form, flags, 0]);
        image.extend::<[u8; 6]>(left);
        image.extend::<[u8; 6]>(right);
        image.extend::<[u8; 6]>(result);
    };
    quad(24, 0, 0, zero, zero, zero);
    for _ in 0..7 {
        quad(28, 5, 2, zero, zero, zero);
    }
    quad(29, 0, 0, zero, zero, zero);
    quad(45, 3, 1, zero, slot(6), zero);
    quad(45, 3, 1, zero, slot(26), zero);
    quad(14, 1, 1, scalar(65_535), slot(51), zero);
    quad(14, 0, 1, scalar(u32::from(width)), slot(71), zero);
    quad(14, 2, 1, scalar(7), slot(0), zero);
    quad(45, 3, 1, zero, slot(0), zero);
    if spins {
        quad(23, 0, 0, zero, zero, scalar(15));
    } else {
        quad(25, 0, 0, zero, zero, zero);
    }

    for (name, size, initializer, patches) in globals {
        symbol(&mut image, name, size);
        image.extend([u8::from(!name.is_empty()), u8::from(initializer.is_some())]);
        image.extend(u32::try_from(patches.len()).unwrap().to_le_bytes());
        if let Some(bytes) = initializer {
            image.extend(bytes);
        }
        for &(operand, ip) in patches {
            image.extend(u16::to_le_bytes(operand));
            image.extend(u32::to_le_bytes(ip));
        }
    }
    symbol(&mut image, "main", 0);
    symbol(&mut image, "inspect", 1);
    image.extend(8_u32.to_le_bytes());
    Arc::new(Program::parse(&image).unwrap())
}

fn state() -> SessionGlobals {
    let source = SourceLocation {
        file: PathBuf::from("areas.ctl"),
        line: 1,
        column: 1,
    };
    SessionGlobals {
        message_area: Some(MessageArea {
            name: "net".to_owned(),
            access: None,
            description: Some("Netmail".to_owned()),
            path: Some(r"msg\net".to_owned()),
            tag: None,
            style: MessageStyle {
                format: MessageBaseFormat::Sdm,
                flags: vec![
                    MessageStyleFlag::Private,
                    MessageStyleFlag::Netmail,
                    MessageStyleFlag::Hidden,
                ],
            },
            origin: None,
            renum: MessageRenum::default(),
            attach_path: None,
            owner: None,
            menu_names: Vec::new(),
            overrides: Vec::new(),
            barricades: Vec::new(),
            location: source.clone(),
        }),
        file_area: Some(FileArea {
            name: "files".to_owned(),
            access: None,
            description: None,
            download: Some(r"files\download".to_owned()),
            upload: Some(r"files\upload".to_owned()),
            file_list: Some(r"files\index.bbs".to_owned()),
            kind: FileAreaType {
                flags: vec![FileAreaFlag::FreeBytes, FileAreaFlag::NoIndex],
            },
            menu_names: Vec::new(),
            overrides: Vec::new(),
            barricades: vec![AreaBarricade {
                menu: "deny".to_owned(),
                file: "bar.ctl".to_owned(),
            }],
            location: source,
        }),
        messages: MessageState {
            current: 3,
            high: 9,
            count: 3,
            forward: true,
        },
        instance: Instance {
            node: 42,
            alias_system: true,
            stable_message_ids: true,
            ..Instance::default()
        },
        display: Display {
            row: 5,
            column: 33,
            paging_lines: 2,
        },
        input: "next".to_owned(),
    }
}

fn seed() -> (tempfile::TempDir, Database, User) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("max.db")).unwrap();
    let mut user = User::new(
        "Test Caller",
        PasswordHash::legacy_md5([5; 16]),
        date(2026, 8, 7).at(6, 5, 9, 0),
    );
    "K\u{f6}ln".clone_into(&mut user.city);
    "555-0100".clone_into(&mut user.voice_phone);
    "sat \u{2603}".clone_into(&mut user.data_phone);
    user.priv_level = 20;
    user.keys = 0x8000_0101;
    "net".clone_into(&mut user.msg_area);
    "files".clone_into(&mut user.file_area);
    user.id = db.write(|tx| users::insert(tx, &user)).unwrap();
    user.password = db
        .read(|conn| users::get(conn, user.id))
        .unwrap()
        .unwrap()
        .password;
    (dir, db, user)
}

struct Inspect {
    concurrent: Option<(Database, UserId)>,
}

fn reference(call: &mut HostCall<'_, '_>) -> Result<Reference, VmError> {
    let Argument::Reference(target) = call.argument()? else {
        return Err(VmError::Arguments);
    };
    Ok(target)
}

impl Intrinsics for Inspect {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        assert_eq!(name, "inspect");
        let usr = reference(call)?;
        assert_eq!(call.read_string(usr, 6)?, b"K\x94ln");
        assert_eq!(call.read_string(usr, 26)?, b"");
        assert_eq!(call.read_string(usr, 53)?, b"sat ?");
        assert_eq!(call.read_string(usr, 100)?, b"1AX");
        assert_eq!(call.read(usr, 145, 6)?, [7, 8, 46, 6, 5, 4]);
        let marea = reference(call)?;
        assert_eq!(call.read_string(marea, 12)?, br"msg\net");
        assert_eq!(call.read(marea, 38, 4)?, [1, 0, 9, 16]);
        let farea = reference(call)?;
        assert_eq!(call.read_string(farea, 24)?, br"files\index.bbs");
        assert_eq!(call.read_string(farea, 30)?, b"bar.ctl");
        assert_eq!(call.read(farea, 38, 2)?, [0, 6]);
        let msg = reference(call)?;
        assert_eq!(
            call.read(msg, 0, 14)?,
            [3, 0, 0, 0, 9, 0, 0, 0, 3, 0, 0, 0, 1, 0]
        );
        let id = reference(call)?;
        assert_eq!(
            call.read(id, 0, 18)?,
            [1, 0, 42, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0]
        );
        let sys = reference(call)?;
        assert_eq!(call.read(sys, 0, 6)?, [5, 0, 33, 0, 2, 0]);
        let input = reference(call)?;
        assert_eq!(call.read_string(input, 0)?, b"next");

        if let Some((db, id)) = self.concurrent.take() {
            db.write(|tx| {
                let mut latest = users::get_active(tx, id)?;
                latest.stats.calls_today += 1;
                "555-0123".clone_into(&mut latest.voice_phone);
                users::update(tx, &latest)
            })
            .unwrap();
        }
        call.return_word(42);
        Ok(())
    }
}

#[test]
fn packed_globals_round_trip_without_overwriting_credentials_or_concurrent_edits() {
    let (_dir, db, mut expected) = seed();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut globals = state();
    let host = Inspect {
        concurrent: Some((db.clone(), expected.id)),
    };
    assert_eq!(
        rt.block_on(globals.run(
            &db,
            expected.id,
            fixture(132, false, 181),
            b"",
            host,
            Limits::default()
        ))
        .unwrap(),
        42
    );
    "Qu\u{e9}bec".clone_into(&mut expected.city);
    expected.settings.screen_width = 132;
    expected.stats.calls_today = 1;
    "555-0123".clone_into(&mut expected.voice_phone);
    assert_eq!(
        db.read(|conn| users::get_active(conn, expected.id))
            .unwrap(),
        expected
    );
    assert_eq!(globals.input, "Qu\u{e9}bec");
    assert_eq!(globals.messages.current, 7);
    assert_eq!(globals.messages.high, 9);
}

#[test]
fn malformed_globals_invalid_edits_and_vm_errors_do_not_persist() {
    let (_dir, db, expected) = seed();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let limits = Limits {
        instructions: 32,
        ..Limits::default()
    };
    for (width, spins, size) in [(0, false, 181), (132, true, 181), (132, false, 180)] {
        let mut globals = state();
        let result = rt.block_on(globals.run(
            &db,
            expected.id,
            fixture(width, spins, size),
            b"",
            Inspect { concurrent: None },
            limits,
        ));
        assert!(match (size, spins, result) {
            (180, _, Err(Error::Vm(VmError::Global(name)))) => name == "usr",
            (_, true, Err(Error::Vm(VmError::InstructionLimit)))
            | (_, false, Err(Error::InvalidField("usr.width"))) => true,
            _ => false,
        });
        assert_eq!(
            db.read(|conn| users::get_active(conn, expected.id))
                .unwrap(),
            expected
        );
        assert_eq!(globals.input, "next");
        assert_eq!(globals.messages.current, 3);
    }
}

struct SetDob(&'static [u8]);

impl Intrinsics for SetDob {
    fn invoke(&mut self, _: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let usr = reference(call)?;
        call.write_string(usr, 133, self.0)?;
        for _ in 0..6 {
            reference(call)?;
        }
        Ok(())
    }
}

#[test]
fn birthday_edits_accept_legacy_unpadded_components_and_reject_invalid_dates() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    for (text, expected) in [
        (b"1980.1.2".as_slice(), Some((1980, 1, 2))),
        (b"1980.01.02", Some((1980, 1, 2))),
        (b"2000.2.29", Some((2000, 2, 29))),
        (b"2001.2.29", None),
        (b"1980..2", None),
        (b"1980.1.2x", None),
        (b"1980.1.2.3", None),
    ] {
        let (_dir, db, before) = seed();
        let result = rt.block_on(state().run(
            &db,
            before.id,
            fixture(80, false, 181),
            b"",
            SetDob(text),
            Limits::default(),
        ));
        let after = db.read(|conn| users::get_active(conn, before.id)).unwrap();
        if let Some((year, month, day)) = expected {
            result.unwrap();
            assert_eq!(
                (after.dob_year, after.dob_month, after.dob_day),
                (Some(year), Some(month), Some(day)),
            );
        } else {
            assert!(matches!(result, Err(Error::InvalidField("usr.dob"))));
            assert_eq!(after, before);
        }
    }
}
