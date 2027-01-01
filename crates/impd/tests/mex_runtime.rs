//! Original packed VM programs; no compiled Maximus fixtures.
#![allow(clippy::unwrap_used)]

use imp_config::Transport;
use imp_store::{
    password::PasswordHash,
    users::{self, User},
};
use impd::Daemon;
use std::{collections::BTreeMap, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

enum Arg<'a> {
    Byte(u8),
    Word(u16),
    Dword(u32),
    Text(&'a [u8]),
    Work,
    City,
    ReturnedText,
    ReturnedNumber,
    UserWord(u32),
    UserDword(u32),
    Message(u32),
    Ref,
}

struct Image {
    code: Vec<[u8; 22]>,
    literals: Vec<(usize, Vec<u8>)>,
    imports: BTreeMap<String, Vec<u32>>,
    messages: bool,
}

impl Image {
    fn new() -> Self {
        let mut entry = [0; 22];
        entry[0] = 24;
        Self {
            code: vec![entry],
            literals: Vec::new(),
            imports: BTreeMap::new(),
            messages: false,
        }
    }

    fn call(&mut self, name: &str, arguments: &[Arg<'_>]) -> &mut Self {
        for argument in arguments.iter().rev() {
            let mut q = [0; 22];
            q[0] = 27;
            q[2] = 1;
            match argument {
                Arg::Byte(value) => {
                    q[1] = 0;
                    q[4] = *value;
                }
                Arg::Word(value) => {
                    q[1] = 1;
                    q[4..6].copy_from_slice(&value.to_le_bytes());
                }
                Arg::Dword(value) => {
                    q[1] = 2;
                    q[4..8].copy_from_slice(&value.to_le_bytes());
                }
                Arg::Text(value) => {
                    q[1] = 3;
                    let mut data = u16::try_from(value.len()).unwrap().to_le_bytes().to_vec();
                    data.extend(*value);
                    self.literals.push((self.code.len(), data));
                }
                Arg::ReturnedText => {
                    q[1] = 3;
                    q[2] = 0;
                    q[4] = 2;
                    q[6..10].copy_from_slice(&6000u32.to_le_bytes());
                }
                Arg::ReturnedNumber => {
                    q[1] = 2;
                    q[2] = 0;
                    q[4] = 2;
                    q[6..10].copy_from_slice(&4000u32.to_le_bytes());
                }
                Arg::UserWord(offset) | Arg::UserDword(offset) => {
                    q[1] = if matches!(argument, Arg::UserWord(_)) {
                        1
                    } else {
                        2
                    };
                    q[2] = 0;
                    q[6..10].copy_from_slice(&(2 + offset).to_le_bytes());
                }
                Arg::Message(offset) => {
                    q[1] = 2;
                    q[2] = 0;
                    q[6..10].copy_from_slice(&(195 + offset).to_le_bytes());
                }
                Arg::Work | Arg::City | Arg::Ref => {
                    q[1] = 3;
                    q[2] = 0;
                    q[6..10].copy_from_slice(
                        &(if matches!(argument, Arg::City) {
                            8u32
                        } else {
                            183u32
                        })
                        .to_le_bytes(),
                    );
                    if matches!(argument, Arg::Ref) {
                        q[0] = 28;
                        q[1] = 6;
                        q[2] = 2;
                    }
                }
            }
            self.code.push(q);
        }
        self.imports
            .entry(name.into())
            .or_default()
            .push(u32::try_from(self.code.len()).unwrap());
        let mut q = [0; 22];
        q[0] = 29;
        self.code.push(q);
        self
    }

    fn city(&mut self, city: &[u8]) -> &mut Self {
        let mut q = [0; 22];
        q[0] = 45;
        q[1] = 3;
        q[2] = 1;
        q[12..16].copy_from_slice(&8u32.to_le_bytes());
        let mut data = u16::try_from(city.len()).unwrap().to_le_bytes().to_vec();
        data.extend(city);
        self.literals.push((self.code.len(), data));
        self.code.push(q);
        self
    }

    fn number(&mut self, label: &[u8], name: &str, arguments: &[Arg<'_>]) -> &mut Self {
        self.call("__printSTRING", &[Arg::Text(label)])
            .call(name, arguments)
            .call("__printLONG", &[Arg::ReturnedNumber])
            .call("__printCHAR", &[Arg::Byte(b';')])
    }

    fn hotkeys(&mut self) -> &mut Self {
        let mut q = [0; 22];
        q[0] = 14;
        q[2] = 1;
        q[4] = 1;
        q[12..16].copy_from_slice(&39u32.to_le_bytes());
        self.code.push(q);
        self
    }

    fn stacked(&mut self, input: &[u8]) -> &mut Self {
        let mut q = [0; 22];
        q[0] = 45;
        q[1] = 3;
        q[2] = 1;
        q[12..16].copy_from_slice(&189u32.to_le_bytes());
        let mut data = u16::try_from(input.len()).unwrap().to_le_bytes().to_vec();
        data.extend(input);
        self.literals.push((self.code.len(), data));
        self.code.push(q);
        self
    }

    fn bytes(mut self) -> Vec<u8> {
        fn symbol(bytes: &mut Vec<u8>, name: &str, n: u32) {
            let start = bytes.len();
            bytes.extend(name.as_bytes());
            bytes.resize(start + 32, 0);
            bytes.extend(n.to_le_bytes());
        }
        let mut ret = [0; 22];
        ret[0] = 25;
        self.code.push(ret);
        let mut bytes = b"MEX Virtual Machine\x1a".to_vec();
        for n in [
            u32::try_from(self.code.len()).unwrap(),
            3 + u32::from(self.messages) + u32::try_from(self.literals.len()).unwrap(),
            1,
            u32::try_from(self.imports.len()).unwrap(),
            32768,
            4096,
            193 + u32::from(self.messages) * 14
                + self
                    .literals
                    .iter()
                    .map(|(_, bytes)| u32::try_from(bytes.len()).unwrap())
                    .sum::<u32>(),
        ] {
            bytes.extend(n.to_le_bytes());
        }
        for q in self.code {
            bytes.extend(q);
        }
        for (name, size) in [("usr", 181u32), ("work", 6), ("input", 6)]
            .into_iter()
            .chain(self.messages.then_some(("msg", 14)))
        {
            symbol(&mut bytes, name, size);
            bytes.extend([1, 0]);
            bytes.extend(0u32.to_le_bytes());
        }
        for (pc, data) in self.literals {
            symbol(&mut bytes, "", u32::try_from(data.len()).unwrap());
            bytes.extend([0, 1]);
            bytes.extend(1u32.to_le_bytes());
            bytes.extend(data);
            bytes.extend(1u16.to_le_bytes());
            bytes.extend(u32::try_from(pc).unwrap().to_le_bytes());
        }
        symbol(&mut bytes, "main", 0);
        for (name, calls) in self.imports {
            symbol(&mut bytes, &name, u32::try_from(calls.len()).unwrap());
            for pc in calls {
                bytes.extend(pc.to_le_bytes());
            }
        }
        bytes
    }
}

async fn until(client: &mut TcpStream, needle: &str) -> String {
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(12), async {
        while !String::from_utf8_lossy(&bytes).contains(needle) {
            let mut buffer = [0; 512];
            let count = client.read(&mut buffer).await.unwrap();
            assert_ne!(
                count,
                0,
                "closed before {needle}: {}",
                String::from_utf8_lossy(&bytes)
            );
            bytes.extend(&buffer[..count]);
        }
    })
    .await
    .unwrap_or_else(|_| panic!("missing {needle}: {}", String::from_utf8_lossy(&bytes)));
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn fixture(
    session: &str,
    menus: &str,
    images: Vec<(&str, Image)>,
) -> (tempfile::TempDir, Daemon, i64) {
    fixture_areas(session, menus, images, "").await
}

async fn fixture_areas(
    session: &str,
    menus: &str,
    images: Vec<(&str, Image)>,
    areas: &str,
) -> (tempfile::TempDir, Daemon, i64) {
    let root = tempfile::Builder::new()
        .prefix("mex-e2e-")
        .tempdir_in(env!("CARGO_MANIFEST_DIR"))
        .unwrap();
    std::fs::write(root.path().join("max.ctl"), format!(
        "System Section\n Name Script BBS\n Listen Telnet 127.0.0.1:0\n Path Database max.db\nEnd System Section\n\
         Session Section\n First Menu MAIN\n{session}\nEnd Session Section\n\
         Menu MAIN\n Title Script desk\n{menus}\n Goodbye \"\" \"G Goodbye\"\nEnd Menu\n{areas}"
    )).unwrap();
    for (name, image) in images {
        std::fs::write(root.path().join(format!("{name}.vm")), image.bytes()).unwrap();
    }
    let daemon = Daemon::start(root.path()).await.unwrap();
    let id = daemon
        .database()
        .write_async(|db| {
            let password = PasswordHash::from_stored("md5:5ebe2294ecd0e0f08eab7690d2a6ee69")?;
            users::insert(
                db,
                &User::new(
                    "Ada Lovelace",
                    password,
                    "2026-01-01T00:00:00".parse().unwrap(),
                ),
            )
        })
        .await
        .unwrap();
    (root, daemon, id)
}

async fn connect(daemon: &Daemon) -> TcpStream {
    let mut client = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
        .await
        .unwrap();
    until(&mut client, "Name: ").await;
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    until(&mut client, "Password: ").await;
    client.write_all(b"secret\r").await.unwrap();
    until(&mut client, "Select an option: ").await;
    client
}

#[tokio::test]
async fn mex_live_login_menu_display_and_profile_reload() {
    use Arg::*;
    let mut logo = Image::new();
    logo.call("__printSTRING", &[Text(b"Original login hook\r\n")])
        .call("prm_string", &[Word(1)])
        .call("__printSTRING", &[ReturnedText]);
    let mut welcome = Image::new();
    welcome
        .call("__printSTRING", &[Text(b"Authenticated welcome hook\r\n")])
        .hotkeys();
    let mut menu = Image::new();
    menu.call("__printSTRING", &[Text(b"Script input: ")])
        .call("input_str", &[Ref, Word(1), Byte(0), Word(32), Text(b"")]);
    menu.call("__printSTRING", &[Work])
        .call("__printINT", &[Word(65535)])
        .city(b"New City")
        .call(
            "menu_cmd",
            &[
                Word(imp_config::MenuCommand::DisplayFile.code()),
                Text(b"public"),
            ],
        );
    menu.stacked(b"d");
    let mut display = Image::new();
    display
        .call("__printSTRING", &[Text(b"Original display hook: ")])
        .call("__printSTRING", &[City]);
    let (root, daemon, id) = fixture(" Uses Logo :logo\n Uses Welcome :welcome", " Mex menu \"\" \"M Run script\"\n Display_File :display \"\" \"D Display script\"\n Display_File public \"\" \"P Public\"\n Display_File chain \"\" \"C Chained script\"", vec![
        ("logo", logo), ("welcome", welcome), ("menu", menu), ("display", display),
    ]).await;
    let mut client = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
        .await
        .unwrap();
    let initial = until(&mut client, "Name: ").await;
    assert!(
        initial.contains("Original login hook") && initial.contains("Script BBS"),
        "{initial}"
    );
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    until(&mut client, "Password: ").await;
    client.write_all(b"secret\r").await.unwrap();
    assert!(
        until(&mut client, "Select an option: ")
            .await
            .contains("Authenticated welcome hook")
    );
    std::fs::write(
        root.path().join("public.bbs"),
        "Authorized normal dispatch\r\n",
    )
    .unwrap();
    // No Enter: the welcome hook's hotkeys edit must reach the live caller.
    client.write_all(b"m").await.unwrap();
    until(&mut client, "Script input: ").await;
    client.write_all(b"Echoed\r").await.unwrap();
    let output = until(&mut client, "Select an option: ").await;
    assert!(output.contains("Echoed-1"), "{output:?}");
    assert!(output.contains("Authorized normal dispatch"), "{output:?}");
    assert!(
        output.contains("Original display hook: New City"),
        "stacked global input was not executed: {output:?}"
    );
    let user = daemon
        .database()
        .read_async(move |db| users::get_active(db, id))
        .await
        .unwrap();
    assert_eq!(user.city, "New City");
    client.write_all(b"d").await.unwrap();
    assert!(
        until(&mut client, "Select an option: ")
            .await
            .contains("Original display hook: New City")
    );
    // A MECCA invocation uses the same live endpoint, including linked :script loads.
    std::fs::write(root.path().join("chain.bbs"), b"\x17ndisplay\n").unwrap();
    client.write_all(b"c").await.unwrap();
    assert!(
        until(&mut client, "Select an option: ")
            .await
            .contains("Original display hook: New City")
    );
    client.write_all(b"g").await.unwrap();
    until(&mut client, "Log off now?").await;
    client.write_all(b"y\r").await.unwrap();
    until(&mut client, "Goodbye").await;
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn mex_live_unknown_import_and_input_deadline_leave_daemon_responsive() {
    let mut bad = Image::new();
    bad.call("not_a_real_intrinsic", &[]);
    let mut wait = Image::new();
    wait.call("__printSTRING", &[Arg::Text(b"Waiting for caller")])
        .call("getch", &[]);
    let (root, daemon, _) = fixture(
        "",
        " Mex bad \"\" \"B Bad import\"\n Mex wait \"\" \"W Wait\"",
        vec![("bad", bad), ("wait", wait)],
    )
    .await;
    let mut client = connect(&daemon).await;
    client.write_all(b"b\r").await.unwrap();
    assert!(
        until(&mut client, "Select an option: ")
            .await
            .contains("not available")
    );
    client.write_all(b"w\r").await.unwrap();
    until(&mut client, "Waiting for caller").await;
    let started = tokio::time::Instant::now();
    // A second real connection remains usable while the first VM awaits input.
    let mut other = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
        .await
        .unwrap();
    until(&mut other, "Name: ").await;
    let output = until(&mut client, "Select an option: ").await;
    assert!(output.contains("not available"));
    assert!(started.elapsed() < Duration::from_secs(8));
    drop(other);
    daemon.shutdown("done", Duration::from_secs(2)).await;
    drop(root);
}

#[tokio::test]
async fn mex_live_preauth_services_and_numeric_menu_acs_fail_closed() {
    let mut logo = Image::new();
    logo.call("__printSTRING", &[Arg::Text(b"anonymous begin")])
        .call("userfilesize", &[])
        .call("__printSTRING", &[Arg::Text(b"must-not-print")]);
    let mut bypass = Image::new();
    bypass.call(
        "menu_cmd",
        &[
            Arg::Word(imp_config::MenuCommand::DisplayFile.code()),
            Arg::Text(b"private"),
        ],
    );
    let (root, daemon, _) = fixture(
        " Uses Logo :logo",
        " Mex bypass \"\" \"B Bypass\"\n Display_File private \"65535\" \"P Private\"",
        vec![("logo", logo), ("bypass", bypass)],
    )
    .await;
    std::fs::write(root.path().join("private.bbs"), "PRIVATE SECRET").unwrap();
    let mut client = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
        .await
        .unwrap();
    let initial = until(&mut client, "Name: ").await;
    assert!(
        initial.contains("anonymous begin") && !initial.contains("must-not-print"),
        "{initial}"
    );
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    until(&mut client, "Password: ").await;
    client.write_all(b"secret\r").await.unwrap();
    until(&mut client, "Select an option: ").await;
    client.write_all(b"b\r").await.unwrap();
    let output = until(&mut client, "Select an option: ").await;
    assert!(
        output.contains("not available") && !output.contains("PRIVATE SECRET"),
        "{output}"
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

#[tokio::test]
async fn mex_live_area_selection_uses_trusted_final_message_bounds() {
    use Arg::{Message, Text};
    use imp_store::messages::{self, LastRead, MessageData};

    let mut valid = Image::new();
    valid.messages = true;
    valid
        .call("__printUNSIGNED_LONG", &[Message(0)])
        .call("__printCHAR", &[Arg::Byte(b'/')])
        .call("__printUNSIGNED_LONG", &[Message(4)])
        .call("__printCHAR", &[Arg::Byte(b'>')])
        .call("msgareaselect", &[Text(b"LARGE")])
        .call("__printUNSIGNED_LONG", &[Message(0)])
        .call("__printCHAR", &[Arg::Byte(b'/')])
        .call("__printUNSIGNED_LONG", &[Message(4)])
        .city(b"Accepted area switch");
    let mut forged = Image::new();
    forged.messages = true;
    forged.call("msgareaselect", &[Text(b"LARGE")]);
    for (offset, value) in [(0, 4u32), (4, 5000)] {
        let mut q = [0; 22];
        q[0] = 14;
        q[1] = 2;
        q[2] = 1;
        q[4..8].copy_from_slice(&value.to_le_bytes());
        q[12..16].copy_from_slice(&(195u32 + offset).to_le_bytes());
        forged.code.push(q);
    }
    forged.city(b"Must not persist");
    let (_root, daemon, id) = fixture_areas(
        "",
        " Mex valid \"\" \"V Valid switch\"\n Mex forged \"\" \"F Forged bounds\"",
        vec![("valid", valid), ("forged", forged)],
        "MsgArea SMALL\nEnd MsgArea\nMsgArea LARGE\nEnd MsgArea\n",
    )
    .await;
    daemon
        .database()
        .write_async(move |db| {
            for (tag, count) in [("SMALL", 1), ("LARGE", 3)] {
                let area = messages::ensure_area(db, tag)?;
                let mut uid = 0;
                for _ in 0..count {
                    uid = messages::append(db, area, &MessageData::default())?.uid;
                }
                messages::set_last_read(
                    db,
                    id,
                    area,
                    LastRead {
                        last_read_uid: uid,
                        high_read_uid: uid,
                    },
                )?;
            }
            let mut user = users::get_active(db, id)?;
            user.msg_area = "SMALL".into();
            users::update(db, &user)
        })
        .await
        .unwrap();
    let mut client = connect(&daemon).await;
    client.write_all(b"v\r").await.unwrap();
    let output = until(&mut client, "Select an option: ").await;
    assert!(
        output.contains("1/1>3/3") && !output.contains("not available"),
        "{output}"
    );
    let accepted = daemon
        .database()
        .read_async(move |db| users::get_active(db, id))
        .await
        .unwrap();
    assert_eq!(
        (accepted.msg_area.as_str(), accepted.city.as_str()),
        ("LARGE", "Accepted area switch")
    );

    client.write_all(b"f\r").await.unwrap();
    assert!(
        until(&mut client, "Select an option: ")
            .await
            .contains("not available")
    );
    let unchanged = daemon
        .database()
        .read_async(move |db| users::get_active(db, id))
        .await
        .unwrap();
    assert_eq!(
        (unchanged.msg_area, unchanged.city),
        (accepted.msg_area, accepted.city)
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}

fn time_service_image() -> Image {
    use Arg::{Dword, Text, UserDword, UserWord};
    let mut clock = Image::new();
    clock
        .number(b"on=", "timeon", &[])
        .number(b"left=", "timeleft", &[])
        .number(b"base=", "timeadjust", &[Dword(0)])
        .number(b"cut=", "timeadjust", &[Dword((-125i32).cast_unsigned())])
        .number(b"add=", "timeadjustsoft", &[Dword(61)])
        .number(b"second=", "timeadjustsoft", &[Dword(1)])
        .number(
            b"remove=",
            "timeadjustsoft",
            &[Dword((-59i32).cast_unsigned())],
        )
        .number(b"changed=", "timeadjust", &[Dword(0)])
        .number(
            b"capped=",
            "timeadjustsoft",
            &[Dword(i32::MAX.cast_unsigned())],
        )
        .number(b"full=", "timeadjustsoft", &[Dword(60)])
        .number(
            b"hardcap=",
            "timeadjust",
            &[Dword(i32::MAX.cast_unsigned())],
        )
        .call("__printSTRING", &[Text(b"credits=")])
        .call("__printUNSIGNED_INT", &[UserWord(163)])
        .call("__printCHAR", &[Arg::Byte(b'/')])
        .call("__printUNSIGNED_LONG", &[UserDword(85)])
        .call("__printSTRING", &[Text(b";clock-end")]);
    clock
}

#[tokio::test]
async fn mex_live_time_adjustments_return_deadlines_and_actual_capped_seconds() {
    use Arg::{Dword, Text};
    let mut guest = Image::new();
    guest
        .call("timeadjust", &[Dword(1)])
        .call("__printSTRING", &[Text(b"guest-adjusted")]);
    let (_root, daemon, id) = fixture(
        " Uses Logo :guest",
        " Mex clock \"\" \"T Time services\"",
        vec![("clock", time_service_image()), ("guest", guest)],
    )
    .await;
    daemon
        .database()
        .write_async(move |db| {
            let mut user = users::get_active(db, id)?;
            user.expiry.flags = 2;
            user.expiry.minutes = 60;
            users::update(db, &user)
        })
        .await
        .unwrap();
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut client = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
        .await
        .unwrap();
    assert!(
        !until(&mut client, "Name: ")
            .await
            .contains("guest-adjusted")
    );
    client.write_all(b"Ada Lovelace\r").await.unwrap();
    until(&mut client, "Password: ").await;
    client.write_all(b"secret\r").await.unwrap();
    until(&mut client, "Select an option: ").await;
    client.write_all(b"t\r").await.unwrap();
    let output = until(&mut client, "Select an option: ").await;
    let field = |key: &str| -> i64 {
        output
            .split_once(key)
            .unwrap_or_else(|| panic!("{output}"))
            .1
            .split(';')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    let base = field("base=");
    let after = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!((0..=i64::try_from((after - before) / 60).unwrap()).contains(&field("on=")));
    let remaining = |now: u64| base - i64::try_from(now).unwrap();
    let least = (remaining(after) - 1).max(0) / 60 + 1;
    let most = (remaining(before) + 1).max(0) / 60 + 1;
    assert!((least..=most).contains(&field("left=")));
    assert!((before + 2700..=after + 2700).contains(&u64::try_from(base).unwrap()));
    assert_eq!(field("cut="), base - 125);
    assert_eq!(field("add="), 61);
    assert_eq!(field("second="), 1);
    assert_eq!(field("remove="), -59);
    assert_eq!(field("changed="), base - 122);
    assert_eq!(field("capped="), 122);
    assert_eq!(field("full="), 0);
    assert_eq!(field("hardcap="), base);
    assert!(output.contains("credits=3/63;clock-end"), "{output}");
    assert!(!output.contains("not available"), "{output}");
    let stored = daemon
        .database()
        .read_async(move |db| users::get_active(db, id))
        .await
        .unwrap();
    assert_eq!(stored.stats.minutes_added_today, 3);
    assert_eq!(stored.expiry.minutes, 63);
    client.write_all(b"g\r").await.unwrap();
    until(&mut client, "Log off now?").await;
    client.write_all(b"y\r").await.unwrap();
    until(&mut client, "Goodbye").await;
    let database = daemon.database().clone();
    daemon.shutdown("done", Duration::from_secs(2)).await;
    let added = database
        .read_async(|db| {
            Ok(imp_store::callers::recent(db, None, 1)?
                .pop()
                .unwrap()
                .data
                .minutes_added)
        })
        .await
        .unwrap();
    assert_eq!(added, 3);
}

#[tokio::test]
async fn mex_live_transfer_estimates_use_legacy_no_baud_fallback() {
    use Arg::{Dword, Text, Word};
    let mut estimates = Image::new();
    for (label, protocol) in [
        (b"x=".as_slice(), -2i16),
        (b"y=", -3),
        (b"1k=", -4),
        (b"sea=", -5),
        (b"none=", -1),
        (b"z=", -6),
        (b"yg=", -7),
        (b"external=", 0),
        (b"unknown=", -8),
    ] {
        estimates.number(
            label,
            "xfertime",
            &[Word(protocol.cast_unsigned()), Dword(384_001)],
        );
    }
    estimates
        .number(b"zero=", "xfertime", &[Word(0), Dword(0)])
        .number(b"small=", "xfertime", &[Word(0), Dword(3839)])
        .number(b"block=", "xfertime", &[Word(0), Dword(3840)])
        .call("__printSTRING", &[Text(b"estimate-end")]);
    let mut negative = Image::new();
    negative
        .call("xfertime", &[Word(0), Dword(u32::MAX)])
        .call("__printSTRING", &[Text(b"negative-accepted")]);
    let (_root, daemon, _) = fixture(
        "",
        " Mex estimates \"\" \"E Estimates\"\n Mex negative \"\" \"N Negative size\"",
        vec![("estimates", estimates), ("negative", negative)],
    )
    .await;
    let mut client = connect(&daemon).await;
    client.write_all(b"e\r").await.unwrap();
    let output = until(&mut client, "Select an option: ").await;
    assert!(output.contains("x=138;y=110;1k=110;sea=107;none=104;z=104;yg=104;external=111;unknown=111;zero=0;small=0;block=1;estimate-end"), "{output}");
    assert!(!output.contains("not available"), "{output}");
    client.write_all(b"n\r").await.unwrap();
    let output = until(&mut client, "Select an option: ").await;
    assert!(
        output.contains("not available") && !output.contains("negative-accepted"),
        "{output}"
    );
    daemon.shutdown("done", Duration::from_secs(2)).await;
}
