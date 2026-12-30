//! Service imports use real SQLite repositories and independently built VM calls.
#![allow(clippy::unwrap_used)]

#[path = "support/mex_image.rs"]
mod image;

use image::{Arg::*, invoke, try_invoke};
use imp_config::{
    AccessDefinitions, AreaDefinitions, AreaEntry, FileArea, MessageArea, SystemConfig,
};
use imp_mex::{HostCall, Intrinsics, Reference, VmError};
use imp_session::mex::services::{Services, Settings};
use imp_store::{
    Database,
    files::{self, EntryData, FileData, FileFlags},
    messages::{self, MessageData},
    password::PasswordHash,
    users::{self, User},
};

macro_rules! check {
    ($host:expr, $name:expr, [$($arg:expr),*], $result:expr) => {
        assert_eq!(invoke($name, &[$($arg),*], $host, |_| {}), $result, "{}", $name);
    };
}

struct Fixture {
    db: Database,
    caller: i64,
    other: i64,
    settings: Settings,
    _root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::Builder::new()
            .prefix("mex-services-")
            .tempdir_in(".")
            .unwrap();
        let config_path = root.path().join("max.ctl");
        std::fs::write(
            &config_path,
            concat!(
                "Access user\n Level 10\n Desc Regular\n Time 90\nEnd Access\n",
                "Access sysop\n Level 100\n Desc Administrator\nEnd Access\n",
                "MsgArea PUBLIC\n ACS user\nEnd MsgArea\n",
                "MsgArea SECRET\n ACS sysop\nEnd MsgArea\n",
                "MsgArea HIDDEN\n Style Hidden\nEnd MsgArea\n",
                "MsgDivisionBegin NET user menu Network\n",
                "MsgArea ONE\n ACS user\nEnd MsgArea\n",
                "MsgArea TWO\n ACS user\nEnd MsgArea\nMsgDivisionEnd\n",
                "FileArea PUBLIC\n ACS user\nEnd FileArea\n",
                "FileArea SECRET\n ACS sysop\nEnd FileArea\n",
                "FileArea HIDDEN\n Type Hidden\nEnd FileArea\n",
                "FileArea OMITTED\nEnd FileArea\n",
            ),
        )
        .unwrap();
        let (config, _) = SystemConfig::load(&config_path).unwrap();
        let classes = AccessDefinitions::parse(&config).unwrap();
        let areas = AreaDefinitions::parse(&config).unwrap();
        let message_areas: Vec<MessageArea> = areas
            .message
            .into_iter()
            .flat_map(|a| match a {
                AreaEntry::Area(a) => vec![a],
                AreaEntry::Division(d) => d
                    .children
                    .into_iter()
                    .filter_map(|a| match a {
                        AreaEntry::Area(a) => Some(a),
                        AreaEntry::Division(_) => None,
                    })
                    .collect(),
            })
            .collect();
        let file_areas: Vec<FileArea> = areas
            .file
            .into_iter()
            .filter_map(|a| {
                if let AreaEntry::Area(a) = a {
                    Some(a)
                } else {
                    None
                }
            })
            .filter(|a| a.name != "OMITTED")
            .collect();
        let db = Database::open(root.path().join("bbs.db")).unwrap();
        let (caller, other) = Self::seed(&db);
        let settings = Settings {
            message_areas,
            file_areas,
            classes: classes.classes.clone(),
            access: classes.evaluator(),
            ..Settings::default()
        };
        Self {
            _root: root,
            db,
            caller,
            other,
            settings,
        }
    }

    fn seed(db: &Database) -> (i64, i64) {
        db.write(|tx| {
            let mut caller = User::new(
                "Caller",
                PasswordHash::legacy_md5([17; 16]),
                "2026-01-02T03:04:06".parse().unwrap(),
            );
            caller.priv_level = 10;
            caller.city = "Original".into();
            caller.lastread_slot = Some(0);
            let id = users::insert(tx, &caller)?;
            caller.name = "Other".into();
            caller.alias = Some("Handle".into());
            caller.lastread_slot = Some(4);
            let other = users::insert(tx, &caller)?;
            for name in ["PUBLIC", "SECRET", "HIDDEN", "NET.ONE", "NET.TWO"] {
                let area = messages::create_area(tx, name)?;
                let key = messages::append_with_uid(tx, area, 42, &MessageData::default())?;
                messages::mark_read(tx, id, area, key.uid)?;
            }
            for name in ["PUBLIC", "SECRET", "HIDDEN", "OMITTED"] {
                let area = files::create_area(tx, name)?;
                let data = FileData {
                    name: format!("{name}.ZIP"),
                    size: Some(123),
                    flags: FileFlags::FILE,
                    ..FileData::default()
                };
                files::append(tx, area, &EntryData::File(data))?;
            }
            let area = files::area_by_tag(tx, "PUBLIC")?.unwrap();
            for (name, flags, access, password) in [
                ("DENIED.ZIP", FileFlags::FILE, Some("sysop"), None),
                ("OFFLINE.ZIP", FileFlags::OFFLINE, None, None),
                ("PASSWORD.ZIP", FileFlags::FILE, None, Some("secret")),
            ] {
                files::append(
                    tx,
                    area.id,
                    &EntryData::File(FileData {
                        name: name.into(),
                        flags,
                        access: access.map(str::to_owned),
                        password: password.map(str::to_owned),
                        ..FileData::default()
                    }),
                )?;
            }
            Ok((id, other))
        })
        .unwrap()
    }

    fn host(&self, admin: bool) -> Services {
        let mut settings = self.settings.clone();
        settings.administer_users = admin;
        Services::new(self.db.clone(), self.caller, settings)
    }
}

#[test]
fn user_cursor_seek_and_credentials_are_safe() {
    let f = Fixture::new();
    let mut host = f.host(false);
    assert_eq!(
        invoke(
            "userfindopen",
            &[Text(b""), Text(b""), Ref(0)],
            &mut host,
            |vm| {
                assert_eq!(vm.global_string("test", 0).unwrap(), b"Caller");
                assert_eq!(vm.global_string("test", 26).unwrap(), []);
            }
        ),
        1
    );
    assert_eq!(
        invoke("userfindnext", &[Ref(0)], &mut host, |vm| {
            assert_eq!(vm.global_string("test", 0).unwrap(), b"Other");
        }),
        1
    );
    check!(&mut host, "userfindprev", [Ref(0)], 1);
    check!(&mut host, "userfindclose", [], 0);
    check!(&mut host, "userfindnext", [Ref(0)], 0);
    check!(
        &mut host,
        "userfindopen",
        [Text(b"Other"), Text(b"wrong"), Ref(0)],
        0
    );
    f.db.write(|tx| users::soft_delete(tx, f.other, "2026-02-01T00:00:00".parse().unwrap()))
        .unwrap();
    assert_eq!(
        invoke("userfindseek", &[Dword(1), Ref(0)], &mut host, |vm| {
            assert_eq!(vm.global_string("test", 0).unwrap(), b"Other");
            assert_eq!(vm.global("test").unwrap()[61], 1);
        }),
        1
    );
    check!(&mut host, "userfindseek", [Dword(2), Ref(0)], 0);
}

struct Edit<'a> {
    services: &'a mut Services,
    operation: &'static str,
    change: fn(&mut HostCall<'_, '_>, Reference),
}

impl Intrinsics for Edit<'_> {
    fn invoke(&mut self, _: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        self.services.dispatch("userfindseek", call)?;
        assert!(call.global_reference("absent", 181)?.is_none());
        assert!(matches!(
            call.global_reference("test", 1),
            Err(VmError::Global(_))
        ));
        let target = call.global_reference("test", 1024)?.unwrap();
        (self.change)(call, target);
        assert!(self.services.dispatch(self.operation, call)?);
        Ok(())
    }
}

fn update(
    host: &mut Services,
    index: u32,
    name: &[u8],
    change: fn(&mut HostCall<'_, '_>, Reference),
) -> i16 {
    invoke(
        "edit",
        &[Dword(index), Ref(0), Ref(0), Text(name), Text(b"")],
        &mut Edit {
            services: host,
            operation: "userupdate",
            change,
        },
        |_| {},
    )
}

#[test]
fn profile_edits_are_allowlisted_and_user_administration_is_explicit() {
    let f = Fixture::new();
    let mut host = f.host(false);
    let original_password =
        f.db.read(|conn| users::get_active(conn, f.caller))
            .unwrap()
            .password;
    assert_eq!(
        update(&mut host, 0, b"Caller", |c, r| c
            .write_string(r, 6, b"New city")
            .unwrap()),
        1
    );
    assert_eq!(
        f.db.read(|c| users::get_active(c, f.caller)).unwrap().city,
        "New city"
    );
    assert_eq!(
        update(&mut host, 1, b"Other", |c, r| c
            .write_string(r, 6, b"Unauthorized")
            .unwrap()),
        0
    );
    let edits: [fn(&mut HostCall<'_, '_>, Reference); 5] = [
        |c, r| c.write(r, 51, &100u16.to_le_bytes()).unwrap(),
        |c, r| c.write_string(r, 26, b"password").unwrap(),
        |c, r| c.write_string(r, 100, b"A").unwrap(),
        |c, r| c.write(r, 71, &[0]).unwrap(),
        |c, r| c.write_string(r, 0, b"Renamed").unwrap(),
    ];
    for edit in edits {
        assert_eq!(update(&mut host, 0, b"Caller", edit), 0);
    }
    let before = f.db.read(|c| users::get_active(c, f.caller)).unwrap();
    assert_eq!(before.priv_level, 10);
    assert_eq!(before.password, original_password);
    let mut admin = f.host(true);
    assert_eq!(
        update(&mut admin, 1, b"Other", |c, r| {
            c.write_string(r, 0, b"Renamed").unwrap();
            c.write_string(r, 6, b"Admin edit").unwrap();
        }),
        1
    );
    assert_eq!(
        f.db.read(|c| users::get_active(c, f.other)).unwrap().city,
        "Admin edit"
    );
    for (capability, index, expected) in [(false, 1, 0), (true, 0, 0), (true, 1, 1)] {
        let mut remover = f.host(capability);
        assert_eq!(
            invoke(
                "edit",
                &[Dword(index), Ref(0), Ref(0)],
                &mut Edit {
                    services: &mut remover,
                    operation: "userremove",
                    change: |_, _| {},
                },
                |_| {}
            ),
            expected
        );
    }
    assert!(
        f.db.read(|c| users::get(c, f.other))
            .unwrap()
            .unwrap()
            .is_deleted()
    );
}

#[test]
fn create_requires_capability_and_cannot_supply_a_password_or_privilege() {
    let f = Fixture::new();
    let mut denied = f.host(false);
    check!(&mut denied, "usercreate", [Ref(0)], 0);
    let mut admin = f.host(true);
    let mut creator = Edit {
        services: &mut admin,
        operation: "usercreate",
        change: |c, r| {
            c.write_string(r, 0, b"New user").unwrap();
            c.write(r, 24, &[0, 0]).unwrap();
            c.write(r, 51, &[0, 0]).unwrap();
            c.write(r, 145, &[0; 6]).unwrap();
        },
    };
    check!(&mut creator, "edit", [Dword(0), Ref(0), Ref(0)], 1);
    let new =
        f.db.read(|c| users::find_by_name(c, "New user"))
            .unwrap()
            .unwrap();
    assert_eq!((new.priv_level, new.lastread_slot), (0, Some(5)));
    assert!(!new.password.verify("").unwrap().is_match());
    check!(&mut creator, "edit", [Dword(0), Ref(0), Ref(0)], 0);
}

#[test]
fn area_iteration_selection_and_message_bounds_filter_access() {
    let f = Fixture::new();
    let mut host = f.host(false);
    for prefix in ["msgarea", "filearea"] {
        assert_eq!(
            invoke(
                &format!("{prefix}findfirst"),
                &[Ref(0), Text(b""), Word(0)],
                &mut host,
                |vm| assert_eq!(vm.global_string("test", 0).unwrap(), b"PUBLIC")
            ),
            1
        );
        for name in [b"SECRET".as_slice(), b"HIDDEN"] {
            check!(&mut host, &format!("{prefix}select"), [Text(name)], 0);
        }
        check!(
            &mut host,
            &format!("{prefix}findfirst"),
            [Ref(0), Text(b"SECRET"), Word(0)],
            0
        );
        check!(
            &mut host,
            &format!("{prefix}findfirst"),
            [Ref(0), Text(b""), Word(8)],
            0
        );
    }
    check!(&mut host, "fileareaselect", [Text(b"OMITTED")], 0);
    check!(
        &mut host,
        "msgareafindfirst",
        [Ref(0), Text(b"PUBLIC"), Word(0)],
        1
    );
    assert_eq!(
        invoke("msgareafindnext", &[Ref(0)], &mut host, |vm| assert_eq!(
            vm.global_string("test", 0).unwrap(),
            b"NET.ONE"
        )),
        1
    );
    check!(&mut host, "msgareafindprev", [Ref(0)], 1);
    check!(&mut host, "msgareaselect", [Text(b"NET.ONE")], 1);
    check!(&mut host, "msgareaselect", [Text(b"TWO")], 1);
    assert_eq!(host.selected_message_area.as_ref().unwrap().name, "NET.TWO");
    assert_eq!(
        (
            host.messages.current,
            host.messages.high,
            host.messages.count
        ),
        (1, 1, 1)
    );
    check!(&mut host, "fileareaselect", [Text(b"PUBLIC")], 1);
    assert_eq!(host.selected_file_area.as_ref().unwrap().name, "PUBLIC");
    let mut empty = Services::new(f.db.clone(), f.caller, Settings::default());
    check!(&mut empty, "msgareaselect", [Text(b"PUBLIC")], 0);
    let mut settings = f.settings.clone();
    settings.stable_message_ids = true;
    let mut stable = Services::new(f.db.clone(), f.caller, settings);
    invoke("msgareaselect", &[Text(b"PUBLIC")], &mut stable, |_| {});
    assert_eq!((stable.messages.current, stable.messages.high), (42, 42));
}

#[test]
fn tags_use_the_persistent_authorized_queue_and_validate_indices() {
    let f = Fixture::new();
    let mut host = f.host(false);
    for name in [
        b"SECRET.ZIP".as_slice(),
        b"HIDDEN.ZIP",
        b"OMITTED.ZIP",
        b"DENIED.ZIP",
        b"OFFLINE.ZIP",
        b"PASSWORD.ZIP",
        b"..\\PUBLIC.ZIP",
    ] {
        check!(&mut host, "tag_queue_file", [Text(name), Word(0)], 0);
    }
    for _ in 0..2 {
        check!(
            &mut host,
            "tag_queue_file",
            [Text(b"public.zip"), Word(2)],
            1
        );
    }
    check!(&mut host, "tag_queue_size", [], 1);
    assert_eq!(
        invoke(
            "tag_get_name",
            &[Word(0), Ref(0), Ref(2)],
            &mut host,
            |vm| {
                assert_eq!(&vm.global("test").unwrap()[..2], &0x43u16.to_le_bytes());
                assert_eq!(vm.global_string("test", 2).unwrap(), b"PUBLIC.ZIP");
            }
        ),
        1
    );
    assert_eq!(f.host(false).queued_files().unwrap().len(), 1);
    assert_eq!(
        invoke(
            "tag_get_name",
            &[Word(1), Ref(0), Ref(2)],
            &mut host,
            |vm| assert_eq!(vm.global_string("test", 2).unwrap(), [])
        ),
        0
    );
    check!(&mut host, "tag_dequeue_file", [Word(1)], 0);
    check!(&mut host, "tag_dequeue_file", [Word(0)], 1);
    assert_eq!(f.host(false).queued_files().unwrap(), []);
}

#[test]
fn invalid_references_and_real_database_faults_are_not_legacy_failures() {
    let f = Fixture::new();
    let mut host = f.host(false);
    assert!(
        try_invoke(
            "userfindseek",
            &[Dword(0), Ref(u32::MAX - 2)],
            &mut host,
            |_| {}
        )
        .is_err()
    );
    assert!(matches!(
        try_invoke("message_read", &[], &mut host, |_| {}),
        Err(VmError::Import(_))
    ));
    f.db.write(|tx| {
        tx.execute_batch("DROP TABLE file_queue")?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        try_invoke("tag_queue_size", &[], &mut host, |_| {}),
        Err(VmError::Host(_))
    ));
}

#[test]
fn registry_service_names_have_real_dispatchers() {
    use imp_session::mex::registry::{self, Binding};
    let f = Fixture::new();
    let mut host = f.host(false);
    for (name, _) in registry::legacy().filter(|(_, group)| *group == Binding::Service) {
        assert!(
            !matches!(
                try_invoke(name, &[], &mut host, |_| {}),
                Err(VmError::Import(_))
            ),
            "unhandled service import {name}",
        );
    }
}

struct Refresh<'a>(&'a mut Services);
impl Intrinsics for Refresh<'_> {
    fn invoke(&mut self, _: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        self.0.refresh_selection(call)
    }
}

#[test]
fn menu_area_refresh_reloads_only_authorized_persisted_selections() {
    let f = Fixture::new();
    let mut host = f.host(false);
    for (message, files) in [("NET.TWO", "PUBLIC"), ("SECRET", "OMITTED"), ("", "")] {
        f.db.write(|tx| {
            let mut caller = users::get_active(tx, f.caller)?;
            caller.msg_area = message.into();
            caller.file_area = files.into();
            users::update(tx, &caller)
        })
        .unwrap();
        invoke("refresh", &[], &mut Refresh(&mut host), |_| {});
        if message.is_empty() {
            assert!(host.selected_message_area.is_none());
            assert!(host.selected_file_area.is_none());
        } else {
            assert_eq!(host.selected_message_area.as_ref().unwrap().name, "NET.TWO");
            assert_eq!(host.selected_file_area.as_ref().unwrap().name, "PUBLIC");
        }
    }
}

fn returned(host: &mut Services, name: &str, args: &[image::Arg<'_>]) -> (u32, Vec<u8>) {
    let mut value = (0, Vec::new());
    invoke(name, args, host, |vm| {
        value = (
            u32::from_le_bytes(vm.global("test").unwrap()[900..904].try_into().unwrap()),
            vm.global_string("test", 904).unwrap().to_vec(),
        );
    });
    value
}

#[test]
fn class_access_and_configured_language_lookups_use_real_return_registers() {
    let f = Fixture::new();
    let mut settings = f.settings.clone();
    settings.languages.insert(0, "english".into());
    settings.languages.insert(1, "french".into());
    settings.config_strings.insert(7, "Configuration".into());
    settings.language_strings.insert(8, "Bienvenue".into());
    settings
        .language_heaps
        .insert("custom".into(), [(9, "Heap".into())].into());
    let mut host = Services::new(f.db.clone(), f.caller, settings);
    assert_eq!(returned(&mut host, "userfilesize", &[]).0, 2);
    for (level, query, expected) in [
        (0, 65535, 2),
        (50, 12, 10),
        (1, 0x800c, 100),
        (50, 14, 0),
        (50, 999, 0),
    ] {
        assert_eq!(
            returned(&mut host, "class_info", &[Word(level), Word(query)]).0,
            expected
        );
    }
    assert_eq!(returned(&mut host, "class_abbrev", &[Word(50)]).1, b"user");
    assert_eq!(
        returned(&mut host, "class_name", &[Word(100)]).1,
        b"Administrator"
    );
    check!(&mut host, "class_to_priv", [Text(b"sysop")], 100);
    check!(&mut host, "class_to_priv", [Text(b"50")], 10);
    check!(&mut host, "class_to_priv", [Text(b"unknown")], -1);
    for (acs, expected) in [
        (b"user".as_slice(), 1),
        (b"sysop", 0),
        (b"missing", 0),
        (b"user/A", 0),
    ] {
        check!(&mut host, "privok", [Text(acs)], expected);
    }
    for (name, args, expected) in [
        ("language_num_to_name", vec![Byte(1)], b"french".as_slice()),
        ("language_num_to_name", vec![Byte(255)], b"english"),
        ("prm_string", vec![Word(7)], b"Configuration"),
        ("prm_string", vec![Word(99)], b""),
        ("lstr", vec![Word(8)], b"Bienvenue"),
        ("hstr", vec![Text(b"CUSTOM"), Word(9)], b"Heap"),
    ] {
        assert_eq!(returned(&mut host, name, &args).1, expected);
    }
}
