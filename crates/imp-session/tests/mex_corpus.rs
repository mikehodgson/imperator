//! Opt-in compatibility run of locally compiled legacy scripts; no GPL fixtures are shipped.
#![allow(clippy::unwrap_used)]

use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use imp_config::{
    AccessDefinitions, AreaDefinitions, AreaEntry, MadFile, SystemConfig, V3Platform, expand_rle,
};
use imp_core::charset::{Charset, ControlMode};
use imp_mex::{Argument, HostCall, Intrinsics, Limits, Program, VmError, compiler};
use imp_paths::SysPath;
use imp_session::mex::{
    Instance, SessionGlobals,
    files::FileIntrinsics,
    misc::{self, MiscIntrinsics, StaticData},
    scalars,
    services::{Services, Settings},
    terminal::{self, TerminalIntrinsics},
};
use imp_store::{
    Database, files, messages,
    password::PasswordHash,
    users::{self, User},
};

const SNAPSHOTS: &[(&str, i16, usize, u64)] = &[
    ("arealist", 0, 1, 0xaf63_c74c_8601_c8dd),
    ("callers", 1, 141, 0xef2d_95ed_dee4_f77c),
    ("card", 0, 1119, 0xfda4_10fd_4163_8a4f),
    ("chgdob", 0, 0, 0xcbf2_9ce4_8422_2325),
    ("chgsex", 0, 62, 0x6159_428d_1dc7_af80),
    ("class", 0, 323, 0x476f_b6ec_1cd7_23b6),
    ("dir", 0, 45, 0xea6e_4cd3_5115_8707),
    ("dorinfo", 0, 0, 0xcbf2_9ce4_8422_2325),
    ("filearea", 1, 9, 0x93e6_9e78_ec3b_f816),
    ("forcepwd", 0, 0, 0xcbf2_9ce4_8422_2325),
    ("headchat", 0, 24, 0x27b3_a70c_e642_7c13),
    ("headchg", 0, 669, 0x2e95_20e5_6a24_e0ce),
    ("headfile", 0, 71, 0x5beb_bee5_2515_7c92),
    ("headmsg", 0, 191, 0xc8b7_7d03_5f56_9e00),
    ("lastrd", 0, 32, 0x0693_5de6_d483_5cf1),
    ("logo", 0, 65, 0x3786_c760_097a_2a6b),
    ("mexbank", 0, 155, 0x1b11_29df_6dc1_78b5),
    ("mexchat", 0, 125, 0xc0d1_a4bf_70a2_fb04),
    ("msgarea", 1, 9, 0x93e6_9e78_ec3b_f816),
    ("pstat", 0, 36, 0xc03f_b835_65da_234c),
    ("regress", 0, 11951, 0x89be_95d1_e383_62d1),
    ("stats", 0, 655, 0xbea4_5e48_fc42_6aec),
    ("taglist", 0, 53, 0x97e6_6352_00fb_4394),
    ("timewarn", 0, 0, 0xcbf2_9ce4_8422_2325),
    ("userlist", 1, 101, 0xf31a_b6e4_49ec_3ed9),
];

#[derive(Clone)]
struct Endpoint {
    script: &'static str,
    output: Arc<Mutex<Vec<u8>>>,
    characters: Arc<Mutex<VecDeque<u8>>>,
}

impl terminal::Terminal for Endpoint {
    fn request(
        &mut self,
        request: terminal::Request,
        _: Duration,
    ) -> Result<terminal::Response, VmError> {
        use terminal::{Request as R, Response as V};
        Ok(match request {
            R::Output(bytes) => {
                self.output.lock().unwrap().extend(bytes);
                V::Done
            }
            R::Line { .. } => V::Bytes(match self.script {
                "chgdob" => b"01/02/1980".to_vec(),
                "arealist" => b"GENERAL".to_vec(),
                "dir" => b"Listing\\*.txt".to_vec(),
                "card" => b"0".to_vec(),
                _ => Vec::new(),
            }),
            R::Character { .. } | R::Selection { .. } => {
                V::Number(u16::from(if self.script == "chgsex" { b'M' } else { b'N' }))
            }
            R::GetCharacter => V::Number(u16::from(
                self.characters.lock().unwrap().pop_front().ok_or_else(|| {
                    VmError::Host("legacy fixture exhausted its scripted keys".into())
                })?,
            )),
            R::KeyAvailable => V::Number(0),
            R::Display { nonstop, .. } | R::More { nonstop, .. } => V::Paging {
                proceed: true,
                nonstop,
            },
            R::Flush | R::ResetMore | R::Menu { .. } => V::Done,
        })
    }
}

impl misc::Services for Endpoint {
    fn request(&mut self, request: misc::Request, _: Duration) -> Result<misc::Response, VmError> {
        use misc::{Request as R, Response as V};
        Ok(match request {
            R::Width => V::Number(80),
            R::Height => V::Number(25),
            R::TimeOn | R::Ansi | R::Rip | R::CallCount => V::Number(0),
            R::TimeLeft => V::Number(30),
            R::Carrier => V::Number(1),
            R::ChatStatus(_) => V::Node(None),
            R::CallRead(_) => V::Caller(None),
            R::RipHasFile(_) => V::FileSize(None),
            R::Protocol(_) | R::Compressor(_) => V::Text(b"None".to_vec()),
            R::ChatStart | R::Log(_) | R::Size(_, _) => V::Done,
            unexpected => {
                return Err(VmError::Host(format!(
                    "legacy fixture does not model {unexpected:?}"
                )));
            }
        })
    }
}

struct Host {
    terminal: TerminalIntrinsics<Endpoint>,
    misc: MiscIntrinsics<Endpoint>,
    files: FileIntrinsics,
    services: Services,
}

impl Intrinsics for Host {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        match name {
            "time" => {
                call.return_dword(946_684_800);
                return Ok(());
            }
            "timestamp" => {
                let Argument::Reference(target) = call.argument()? else {
                    return Err(VmError::Arguments);
                };
                return call.write(target, 0, &[1, 1, 20, 0, 0, 0]);
            }
            "msg_area" | "file_area" => return self.services.refresh_selection(call),
            _ => {}
        }
        if self.terminal.dispatch(name, call)?
            || scalars::invoke(name, call)?
            || self.files.dispatch(name, call)?
            || self.services.dispatch(name, call)?
            || self.misc.dispatch(name, call)?
        {
            Ok(())
        } else {
            Err(VmError::Import(name.into()))
        }
    }
}

fn settings(root: &Path, source: &Path) -> Settings {
    std::fs::write(root.join("corpus.ctl"), concat!(
        "Access Normal\n Level 30\nEnd Access\n",
        "MsgArea GENERAL\n Desc General\n ACS Normal\n Path Msg\\General\n Style Squish Public\nEnd MsgArea\n",
        "FileArea UPLOADS\n Desc Uploads\n ACS Normal\n Upload File\\Uploads\n Download File\\Uploads\nEnd FileArea\n"
    )).unwrap();
    let (config, _) = SystemConfig::load(root.join("corpus.ctl")).unwrap();
    let access = AccessDefinitions::parse(&config).unwrap();
    let areas = AreaDefinitions::parse(&config).unwrap();
    let source_paths = SysPath::new(source.parent().unwrap()).unwrap();
    let language = MadFile::load("lang\\english.mad", &source_paths, V3Platform::Nt)
        .unwrap()
        .table;
    let mut language_strings = BTreeMap::new();
    let mut language_heaps = BTreeMap::new();
    for heap in language.heaps {
        let mut strings = BTreeMap::new();
        for (index, bytes) in heap.strings.iter().enumerate() {
            let number = heap.first_number + u16::try_from(index).unwrap();
            let text = Charset::Cp437
                .decode(&expand_rle(bytes), ControlMode::Text)
                .unwrap();
            language_strings.insert(number, text.clone());
            strings.insert(u16::try_from(index).unwrap(), text);
        }
        language_heaps.insert(heap.name, strings);
    }
    let mut config_strings: BTreeMap<_, _> = (0..256).map(|key| (key, " ".to_owned())).collect();
    for (key, value) in [
        (0, "Operator"),
        (1, "Corpus BBS"),
        (3, ""),
        (4, "Misc\\"),
        (6, "Temp\\"),
        (7, "IPC\\"),
        (9, "MAX.LOG"),
    ] {
        config_strings.insert(key, value.into());
    }
    Settings {
        message_areas: areas
            .message
            .into_iter()
            .filter_map(|entry| {
                if let AreaEntry::Area(area) = entry {
                    Some(area)
                } else {
                    None
                }
            })
            .collect(),
        file_areas: areas
            .file
            .into_iter()
            .filter_map(|entry| {
                if let AreaEntry::Area(area) = entry {
                    Some(area)
                } else {
                    None
                }
            })
            .collect(),
        classes: access.classes.clone(),
        access: access.evaluator(),
        current_message_area: Some("GENERAL".into()),
        current_file_area: Some("UPLOADS".into()),
        languages: [(0, "English".into())].into(),
        language_strings,
        language_heaps,
        config_strings,
        ..Settings::default()
    }
}

fn prepare(root: &Path) {
    for directory in ["Misc", "Temp", "IPC", "Listing"] {
        std::fs::create_dir_all(root.join(directory)).unwrap();
    }
    std::fs::create_dir_all(root.join("Msg").join("General")).unwrap();
    std::fs::create_dir_all(root.join("File").join("Uploads")).unwrap();
    let listing = root.join("Listing").join("item.txt");
    std::fs::write(&listing, b"fixture").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(listing)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_hours(262_968))
        .unwrap();
}

fn normalized(script: &str, mut bytes: Vec<u8>) -> Vec<u8> {
    if script == "dir" {
        let stamp = jiff::Timestamp::from_second(946_684_800)
            .unwrap()
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .datetime()
            .strftime("%b-%d-%y %H:%M:%S")
            .to_string();
        let position = bytes
            .windows(stamp.len())
            .position(|window| window == stamp.as_bytes())
            .unwrap();
        bytes.splice(position..position + stamp.len(), b"<STAMP>".iter().copied());
    }
    bytes
}

fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[derive(PartialEq, Eq)]
struct Outcome {
    exit: i16,
    transcript: Vec<u8>,
    user: User,
    input: String,
}

async fn run(
    script: &'static str,
    source: &Path,
    image: &[u8],
) -> Result<Outcome, imp_session::mex::Error> {
    let root = tempfile::tempdir().unwrap();
    prepare(root.path());
    let settings = settings(root.path(), source);
    let database = Database::open(root.path().join("corpus.db")).unwrap();
    let now = "2000-01-01T00:00:00".parse().unwrap();
    let mut user = User::new("Corpus Caller", PasswordHash::legacy_md5([0; 16]), now);
    user.priv_level = 30;
    user.city = "Test City".into();
    user.msg_area = "GENERAL".into();
    user.file_area = "UPLOADS".into();
    user.password_changed_at = Some(now);
    let user_id = database
        .write(|tx| {
            messages::ensure_area(tx, "GENERAL")?;
            files::ensure_area(tx, "UPLOADS")?;
            users::insert(tx, &user)
        })
        .unwrap();
    let output = Arc::new(Mutex::new(Vec::new()));
    let endpoint = Endpoint {
        script,
        output: output.clone(),
        characters: Arc::new(Mutex::new(
            if script == "card" {
                vec![b'S', b'N']
            } else {
                vec![13; 10]
            }
            .into(),
        )),
    };
    let mut state = SessionGlobals {
        instance: Instance {
            local: true,
            node: 1,
            ..Instance::default()
        },
        message_area: settings.message_areas.first().cloned(),
        file_area: settings.file_areas.first().cloned(),
        ..SessionGlobals::default()
    };
    let host = Host {
        terminal: TerminalIntrinsics::new(endpoint.clone()),
        misc: MiscIntrinsics::new(endpoint, StaticData::default()),
        files: FileIntrinsics::new(SysPath::new(root.path()).unwrap()),
        services: Services::new(database.clone(), user_id, settings),
    };
    let program = Arc::new(Program::parse(image).unwrap());
    let exit = state
        .run(&database, user_id, program, b" ", host, Limits::default())
        .await?;
    let transcript = output.lock().unwrap().clone();
    Ok(Outcome {
        exit,
        transcript,
        user: database.read(|db| users::get_active(db, user_id)).unwrap(),
        input: state.input,
    })
}

async fn compare(
    source: &Path,
    script: &'static str,
    snapshot: (i16, usize, u64),
) -> Result<(), String> {
    let legacy = std::fs::read(source.join(format!("{script}.vm")))
        .map_err(|error| format!("read legacy image: {error}"))?;
    let modern = compiler::compile(
        &source.join(format!("{script}.mex")),
        source.parent().unwrap(),
        compiler::Options::default(),
    )
    .map_err(|error| format!("Imperator compile: {error}"))?;
    let old = run(script, source, &legacy)
        .await
        .map_err(|error| format!("v3 image: {error}"))?;
    let new = run(script, source, &modern)
        .await
        .map_err(|error| format!("v4 image: {error}"))?;
    let baseline = normalized(script, old.transcript.clone());
    let observed = (old.exit, baseline.len(), fingerprint(&baseline));
    if observed != snapshot {
        return Err(format!("legacy baseline changed: {observed:?}"));
    }
    if old != new {
        let first = old
            .transcript
            .iter()
            .zip(&new.transcript)
            .position(|(a, b)| a != b)
            .unwrap_or(old.transcript.len().min(new.transcript.len()));
        return Err(format!(
            "differential mismatch: exits {} vs {}, bytes {} vs {}, common prefix {first}, profile matches {}, input matches {}",
            old.exit,
            new.exit,
            old.transcript.len(),
            new.transcript.len(),
            old.user == new.user,
            old.input == new.input,
        ));
    }
    println!(
        "{script}: {} identical transcript bytes; images {} / {} bytes (v3/v4)",
        old.transcript.len(),
        legacy.len(),
        modern.len()
    );
    Ok(())
}

#[test]
#[ignore = "requires local v3 sources, compiler outputs and English MAD; see docs/v3-reference/mex-corpus.md"]
fn all_shipped_scripts_run_in_seeded_scripted_sessions() {
    let source = std::path::PathBuf::from(std::env::var_os("IMP_V3_MEX_DIR").unwrap());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let failures = runtime.block_on(async {
        let mut failures = Vec::new();
        for &(script, exit, length, hash) in SNAPSHOTS {
            if let Err(failure) = compare(&source, script, (exit, length, hash)).await {
                failures.push(format!("{script}: {failure}"));
            }
        }
        failures
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
