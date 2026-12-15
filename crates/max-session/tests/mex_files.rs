//! Synthetic VM coverage for the confined file intrinsic group.
#![allow(clippy::unwrap_used)]

#[path = "support/mex_image.rs"]
mod mex_image;

use std::{collections::BTreeSet, fs};

use max_mex::{HostCall, Intrinsics, Limits, Program, Vm, VmError};
use max_paths::{PathRemap, SysPath};
use max_session::mex::files::FileIntrinsics;
use mex_image::{Arg, invoke, try_invoke};

fn setup() -> (tempfile::TempDir, FileIntrinsics) {
    let directory = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let host = FileIntrinsics::new(SysPath::new(directory.path()).unwrap());
    (directory, host)
}

fn open(host: &mut FileIntrinsics, path: &[u8], mode: u16) -> u16 {
    u16::from_le_bytes(
        invoke("open", &[Arg::Text(path), Arg::Word(mode)], host, |_| {}).to_le_bytes(),
    )
}

struct Prepared<'a> {
    files: &'a mut FileIntrinsics,
    string: Option<&'a [u8]>,
    record: Option<&'a [u8]>,
}

impl Intrinsics for Prepared<'_> {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let max_mex::Argument::Reference(target) = call.argument()? else {
            return Err(VmError::Arguments);
        };
        if let Some(record) = self.record {
            call.write(target, 0, record)?;
        }
        if let Some(string) = self.string {
            call.write_string(target, if self.record.is_some() { 4 } else { 0 }, string)?;
        }
        // The extra setup reference is consumed by this adapter, not the import.
        self.files.invoke(name, call)
    }
}

fn read(host: &mut FileIntrinsics, name: &str, handle: u16, length: u16) -> (i16, Vec<u8>) {
    let mut args = vec![Arg::Word(handle), Arg::Ref(0)];
    if name == "read" {
        args.push(Arg::Word(length));
    }
    let mut data = Vec::new();
    let result = invoke(name, &args, host, |vm| {
        data = vm.global_string("test", 0).unwrap().to_vec();
    });
    (result, data)
}

#[test]
fn binary_io_create_truncate_append_and_private_handle_lifecycle() {
    let (directory, mut host) = setup();
    let handle = open(&mut host, b"data.bin", 0x87);
    assert_ne!(handle, u16::MAX);
    let mut prepared = Prepared {
        files: &mut host,
        string: Some(b"ab\0cd"),
        record: None,
    };
    assert_eq!(
        invoke(
            "write",
            &[Arg::Ref(0), Arg::Word(handle), Arg::Ref(0), Arg::Word(3)],
            &mut prepared,
            |_| {}
        ),
        3
    );
    assert_eq!(number("tell", &[Arg::Word(handle)], &mut host), 3);
    assert_eq!(
        number(
            "seek",
            &[Arg::Word(handle), Arg::Dword(0), Arg::Word(0)],
            &mut host
        ),
        0
    );
    assert_eq!(read(&mut host, "read", handle, 99), (3, b"ab\0".to_vec()));
    assert_eq!(read(&mut host, "read", handle, 99), (0, Vec::new()));
    assert_eq!(invoke("close", &[Arg::Word(handle)], &mut host, |_| {}), 1);
    assert!(matches!(
        try_invoke("tell", &[Arg::Word(handle)], &mut host, |_| {}),
        Err(VmError::Host(_))
    ));
    let handle = open(&mut host, b"data.bin", 0x8c);
    assert_eq!(
        invoke(
            "writeln",
            &[Arg::Word(handle), Arg::Text(b"!")],
            &mut host,
            |_| {}
        ),
        1
    );
    assert_eq!(
        fs::read(directory.path().join("data.bin")).unwrap(),
        b"ab\0!\r\n"
    );
    drop(host);
    fs::remove_file(directory.path().join("data.bin")).unwrap();
    let mut host = FileIntrinsics::new(SysPath::new(directory.path()).unwrap());
    fs::write(directory.path().join("data.bin"), b"old").unwrap();
    assert_ne!(open(&mut host, b"data.bin", 0x85), u16::MAX);
    assert_eq!(fs::read(directory.path().join("data.bin")).unwrap(), b"");
}

#[test]
fn lines_strip_terminators_preserve_empty_and_unterminated_lines_and_bound_reads() {
    let (directory, mut host) = setup();
    let mut contents = b"one\r\n\nlast\n".to_vec();
    contents.extend(vec![b'x'; 513]);
    fs::write(directory.path().join("lines"), contents).unwrap();
    let handle = open(&mut host, b"lines", 0x82);
    assert_eq!(read(&mut host, "readln", handle, 0), (3, b"one".to_vec()));
    assert_eq!(number("tell", &[Arg::Word(handle)], &mut host), 5);
    assert_eq!(read(&mut host, "readln", handle, 0), (0, Vec::new()));
    assert_eq!(read(&mut host, "readln", handle, 0), (4, b"last".to_vec()));
    assert_eq!(read(&mut host, "readln", handle, 0), (512, vec![b'x'; 512]));
    assert_eq!(read(&mut host, "readln", handle, 0), (1, b"x".to_vec()));
    assert_eq!(read(&mut host, "readln", handle, 0), (-1, Vec::new()));
}

#[test]
fn seek_offsets_write_limits_and_expected_os_failures() {
    let (directory, mut host) = setup();
    fs::write(directory.path().join("bytes"), b"abcde").unwrap();
    let handle = open(&mut host, b"bytes", 0x86);
    assert_eq!(
        number(
            "seek",
            &[Arg::Word(handle), Arg::Dword(u32::MAX), Arg::Word(2)],
            &mut host
        ),
        4
    );
    assert_eq!(
        number(
            "seek",
            &[Arg::Word(handle), Arg::Dword(u32::MAX), Arg::Word(0)],
            &mut host
        ),
        u32::MAX
    );
    assert_eq!(read(&mut host, "read", handle, 1), (1, b"e".to_vec()));
    assert_eq!(
        number(
            "seek",
            &[
                Arg::Word(handle),
                Arg::Dword((-3i32).cast_unsigned()),
                Arg::Word(1)
            ],
            &mut host
        ),
        2
    );
    let mut prepared = Prepared {
        files: &mut host,
        string: Some(b"xy"),
        record: None,
    };
    assert_eq!(
        invoke(
            "write",
            &[Arg::Ref(0), Arg::Word(handle), Arg::Ref(0), Arg::Word(10)],
            &mut prepared,
            |_| {}
        ),
        2
    );
    assert_eq!(fs::read(directory.path().join("bytes")).unwrap(), b"abxye");
    let readonly = open(&mut host, b"bytes", 0x82);
    assert_eq!(
        invoke(
            "writeln",
            &[Arg::Word(readonly), Arg::Text(b"no")],
            &mut host,
            |_| {}
        ),
        -1
    );
    assert_eq!(open(&mut host, b"missing", 0x82), u16::MAX);
    assert_eq!(open(&mut host, b"directory", 0x8c), u16::MAX);
    assert_eq!(
        number("filesize", &[Arg::Text(b"missing")], &mut host),
        u32::MAX
    );
    assert_eq!(
        invoke("fileexists", &[Arg::Text(b"missing")], &mut host, |_| {}),
        0
    );
    assert_eq!(
        invoke("remove", &[Arg::Text(b"missing")], &mut host, |_| {}),
        0
    );
}

#[test]
fn metadata_copy_rename_remove_and_modification_stamp() {
    let (directory, mut host) = setup();
    fs::write(directory.path().join("source"), b"12345").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(directory.path().join("source"))
        .unwrap()
        .set_times(
            fs::FileTimes::new().set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000),
            ),
        )
        .unwrap();
    assert_eq!(number("filesize", &[Arg::Text(b"source")], &mut host), 5);
    assert_eq!(
        invoke("fileexists", &[Arg::Text(b"source")], &mut host, |_| {}),
        1
    );
    let mut observed = [0; 6];
    assert_eq!(
        invoke(
            "filedate",
            &[Arg::Text(b"source"), Arg::Ref(0)],
            &mut host,
            |vm| {
                observed.copy_from_slice(&vm.global("test").unwrap()[..6]);
            }
        ),
        1
    );
    assert!((1..=31).contains(&observed[0]));
    assert!((1..=12).contains(&observed[1]));
    assert_eq!((observed[1], observed[2], observed[5]), (9, 21, 20));
    assert_eq!(
        invoke(
            "filecopy",
            &[Arg::Text(b"source"), Arg::Text(b"copy")],
            &mut host,
            |_| {}
        ),
        1
    );
    assert_eq!(
        invoke(
            "filecopy",
            &[Arg::Text(b"source"), Arg::Text(b"SOURCE")],
            &mut host,
            |_| {}
        ),
        0
    );
    assert_eq!(fs::read(directory.path().join("source")).unwrap(), b"12345");
    assert_eq!(
        invoke(
            "rename",
            &[Arg::Text(b"copy"), Arg::Text(b"renamed")],
            &mut host,
            |_| {}
        ),
        1
    );
    assert_eq!(
        invoke("remove", &[Arg::Text(b"renamed")], &mut host, |_| {}),
        1
    );
    assert!(!directory.path().join("renamed").exists());
    let mut prepared = Prepared {
        files: &mut host,
        string: None,
        record: Some(&[7; 6]),
    };
    assert_eq!(
        invoke(
            "filedate",
            &[Arg::Ref(0), Arg::Text(b"missing"), Arg::Ref(0)],
            &mut prepared,
            |vm| {
                assert_eq!(&vm.global("test").unwrap()[..6], &[7; 6]);
            }
        ),
        0
    );
}

#[test]
fn backslashes_case_lookup_and_drive_remaps_stay_in_actual_system_tree() {
    let (directory, _) = setup();
    fs::create_dir(directory.path().join("Data")).unwrap();
    fs::write(directory.path().join("Data").join("State.BIN"), b"state").unwrap();
    let mut paths = SysPath::new(directory.path()).unwrap();
    paths.add_remap(PathRemap::new(r"C:\MAX", directory.path()));
    let mut host = FileIntrinsics::new(paths);
    for path in [br"data\state.bin".as_slice(), br"c:\max\DATA\STATE.bin"] {
        let handle = open(&mut host, path, 0x82);
        assert_ne!(handle, u16::MAX);
        assert_eq!(read(&mut host, "read", handle, 5), (5, b"state".to_vec()));
    }
}

#[test]
fn escape_attempts_devices_streams_allowed_area_roots_and_root_remaps_are_rejected() {
    let (directory, _) = setup();
    let outside = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    fs::write(outside.path().join("secret"), b"private").unwrap();
    let mut paths = SysPath::new(directory.path()).unwrap();
    paths.allow_root(outside.path()).unwrap();
    paths.add_remap(PathRemap::new(r"X:\AREA", outside.path()));
    paths.add_remap(PathRemap::new(".", outside.path()));
    let mut host = FileIntrinsics::new(paths);
    let absolute = outside
        .path()
        .join("secret")
        .to_str()
        .unwrap()
        .as_bytes()
        .to_vec();
    for path in [
        b"..\\secret".as_slice(),
        b"../secret",
        br"Q:\secret",
        br"X:\AREA\secret",
        b"./secret",
        &absolute,
        b"file:stream",
        br"C:\file:stream",
        br"\\.\NUL",
        br"\\?\C:\file",
        br"\\server\share",
        b"NUL.txt",
        b"COM1",
        b"AUX",
        b"file. ",
    ] {
        assert!(
            matches!(
                try_invoke(
                    "open",
                    &[Arg::Text(path), Arg::Word(0x85)],
                    &mut host,
                    |_| {}
                ),
                Err(VmError::Host(_))
            ),
            "{path:?}"
        );
    }
    fs::write(directory.path().join("source"), b"safe").unwrap();
    for name in ["filecopy", "rename"] {
        assert!(matches!(
            try_invoke(
                name,
                &[Arg::Text(b"source"), Arg::Text(br"X:\AREA\secret")],
                &mut host,
                |_| {}
            ),
            Err(VmError::Host(_))
        ));
        assert!(matches!(
            try_invoke(
                name,
                &[Arg::Text(br"X:\AREA\secret"), Arg::Text(b"source")],
                &mut host,
                |_| {}
            ),
            Err(VmError::Host(_))
        ));
    }
    assert_eq!(fs::read(outside.path().join("secret")).unwrap(), b"private");
}

fn find(
    host: &mut FileIntrinsics,
    name: &str,
    record: &mut [u8; 22],
    text: &mut Vec<u8>,
    spec: &[u8],
    attrs: u16,
) -> i16 {
    let previous = *record;
    let previous_text = text.clone();
    let mut prepared = Prepared {
        files: host,
        string: Some(&previous_text),
        record: Some(&previous),
    };
    let mut args = vec![Arg::Ref(0), Arg::Ref(0)];
    if name == "filefindfirst" {
        args.extend([Arg::Text(spec), Arg::Word(attrs)]);
    }
    invoke(name, &args, &mut prepared, |vm| {
        let data = vm.global("test").unwrap();
        record.copy_from_slice(&data[..22]);
        // Descriptors refer to this VM; only the token/scalars survive calls.
        record[4..10].fill(0);
        *text = vm.global_string("test", 4).unwrap().to_vec();
    })
}

#[test]
fn find_records_wildcards_attributes_next_exhaustion_and_idempotent_close() {
    let (directory, mut host) = setup();
    fs::write(directory.path().join("A.TXT"), b"abc").unwrap();
    fs::write(directory.path().join("b.txt"), b"12345").unwrap();
    fs::write(directory.path().join("extensionless"), b"x").unwrap();
    fs::create_dir(directory.path().join("subdir")).unwrap();
    let (mut record, mut text, mut names) = ([0; 22], Vec::new(), BTreeSet::new());
    let mut result = find(
        &mut host,
        "filefindfirst",
        &mut record,
        &mut text,
        b"*.t?t",
        0,
    );
    while result == 1 {
        names.insert(text.clone());
        assert!(u32::from_le_bytes(record[10..14].try_into().unwrap()) >= 3);
        assert!((1..=31).contains(&record[14]));
        assert_eq!(
            u16::from_le_bytes(record[20..22].try_into().unwrap()) & 0x10,
            0
        );
        result = find(&mut host, "filefindnext", &mut record, &mut text, b"", 0);
    }
    assert_eq!(
        names,
        BTreeSet::from([b"A.TXT".to_vec(), b"b.txt".to_vec()])
    );
    assert_eq!(
        find(&mut host, "filefindclose", &mut record, &mut text, b"", 0),
        0
    );
    assert_eq!(&record[..4], &[0; 4]);
    assert_eq!(
        find(&mut host, "filefindclose", &mut record, &mut text, b"", 0),
        0
    );
    names.clear();
    result = find(
        &mut host,
        "filefindfirst",
        &mut record,
        &mut text,
        b"*.*",
        0x10,
    );
    while result == 1 {
        names.insert(text.clone());
        result = find(&mut host, "filefindnext", &mut record, &mut text, b"", 0);
    }
    assert!(names.contains(b"extensionless".as_slice()));
    assert!(names.contains(b"subdir".as_slice()));
    assert_eq!(
        find(
            &mut host,
            "filefindfirst",
            &mut record,
            &mut text,
            b"none*",
            0
        ),
        0
    );
    assert_eq!(&record[..4], &[0; 4]);
}

#[test]
fn bounded_resources_invalid_arguments_and_unrelated_imports() {
    let (directory, mut host) = setup();
    fs::write(directory.path().join("file"), b"untouched").unwrap();
    let handles: Vec<_> = (0..16).map(|_| open(&mut host, b"file", 0x82)).collect();
    assert!(handles.iter().all(|handle| *handle != u16::MAX));
    assert_eq!(open(&mut host, b"file", 0x85), u16::MAX);
    assert_eq!(
        fs::read(directory.path().join("file")).unwrap(),
        b"untouched"
    );
    invoke("close", &[Arg::Word(handles[0])], &mut host, |_| {});
    assert_ne!(open(&mut host, b"file", 0x82), u16::MAX);
    for name in [
        "read", "readln", "write", "writeln", "seek", "tell", "close",
    ] {
        let args = match name {
            "read" | "write" => vec![Arg::Word(0), Arg::Ref(0), Arg::Word(1)],
            "readln" => vec![Arg::Word(0), Arg::Ref(0)],
            "writeln" => vec![Arg::Word(0), Arg::Text(b"x")],
            "seek" => vec![Arg::Word(0), Arg::Dword(0), Arg::Word(0)],
            _ => vec![Arg::Word(0)],
        };
        assert!(
            matches!(
                try_invoke(name, &args, &mut host, |_| {}),
                Err(VmError::Host(_))
            ),
            "{name}"
        );
    }
    assert_eq!(
        try_invoke(
            "open",
            &[Arg::Text(b"file"), Arg::Byte(2)],
            &mut host,
            |_| {}
        ),
        Err(VmError::Arguments)
    );
    assert_eq!(
        try_invoke(
            "read",
            &[Arg::Word(handles[1]), Arg::Ref(u32::MAX - 2), Arg::Word(1)],
            &mut host,
            |_| {}
        ),
        Err(VmError::Address)
    );
    assert_eq!(
        try_invoke("not_a_file_import", &[], &mut host, |_| {}),
        Err(VmError::Import("not_a_file_import".into()))
    );
    let (mut record, mut text) = ([0; 22], Vec::new());
    record[..4].copy_from_slice(&1234u32.to_le_bytes());
    let mut prepared = Prepared {
        files: &mut host,
        string: None,
        record: Some(&record),
    };
    assert!(matches!(
        try_invoke(
            "filefindnext",
            &[Arg::Ref(0), Arg::Ref(0)],
            &mut prepared,
            |_| {}
        ),
        Err(VmError::Host(_))
    ));
    record.fill(0);
    for _ in 0..16 {
        record.fill(0);
        assert_eq!(
            find(&mut host, "filefindfirst", &mut record, &mut text, b"*", 0),
            1
        );
    }
    record.fill(0);
    assert_eq!(
        find(&mut host, "filefindfirst", &mut record, &mut text, b"*", 0),
        0
    );
}

#[test]
fn unrelated_dispatch_preserves_arguments_for_the_next_group() {
    struct Fallback(FileIntrinsics);
    impl Intrinsics for Fallback {
        fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
            assert!(!self.0.dispatch(name, call)?);
            let max_mex::Argument::Word(value) = call.argument()? else {
                return Err(VmError::Arguments);
            };
            call.return_word(value);
            Ok(())
        }
    }
    let (_directory, host) = setup();
    assert_eq!(
        invoke(
            "another_group",
            &[Arg::Word(123)],
            &mut Fallback(host),
            |_| {}
        ),
        123
    );
}

#[cfg(any(unix, windows))]
#[test]
fn symlink_escape_is_rejected_even_to_an_allowed_area_root() {
    let (directory, _) = setup();
    let outside = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    fs::write(outside.path().join("secret"), b"private").unwrap();
    let link = directory.path().join("escape");
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_dir(outside.path(), &link) {
        if error.raw_os_error() == Some(1314) {
            let junction = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(&link)
                .arg(outside.path())
                .output()
                .unwrap();
            assert!(
                junction.status.success(),
                "junction creation failed: {junction:?}"
            );
        } else {
            panic!("{error}");
        }
    }
    let mut paths = SysPath::new(directory.path()).unwrap();
    paths.allow_root(outside.path()).unwrap();
    let mut host = FileIntrinsics::new(paths);
    assert!(matches!(
        try_invoke(
            "open",
            &[Arg::Text(br"escape\secret"), Arg::Word(0x85)],
            &mut host,
            |_| {}
        ),
        Err(VmError::Host(_))
    ));
    assert!(matches!(
        try_invoke(
            "filefindfirst",
            &[Arg::Ref(0), Arg::Text(br"escape\*"), Arg::Word(0)],
            &mut host,
            |_| {}
        ),
        Err(VmError::Host(_))
    ));
    assert_eq!(fs::read(outside.path().join("secret")).unwrap(), b"private");
}

// A small VM image that copies the dword return register into a checked global.
// The common image helper deliberately returns only the legacy word exit code.
fn number(name: &str, args: &[Arg<'_>], host: &mut FileIntrinsics) -> u32 {
    fn symbol(bytes: &mut Vec<u8>, name: &str, number: u32) {
        bytes.extend(name.as_bytes());
        bytes.resize(bytes.len() + 32 - name.len(), 0);
        bytes.extend(number.to_le_bytes());
    }
    let mut code = vec![[0u8; 22]];
    code[0][0] = 24;
    let mut literals = Vec::new();
    for arg in args.iter().rev() {
        let mut quad = [0; 22];
        quad[0] = 27;
        quad[2] = 1;
        match arg {
            Arg::Word(value) => {
                quad[1] = 1;
                quad[4..6].copy_from_slice(&value.to_le_bytes());
            }
            Arg::Dword(value) => {
                quad[1] = 2;
                quad[4..8].copy_from_slice(&value.to_le_bytes());
            }
            Arg::Text(text) => {
                quad[1] = 3;
                let mut data = u16::try_from(text.len()).unwrap().to_le_bytes().to_vec();
                data.extend(*text);
                literals.push((code.len(), data));
            }
            _ => panic!("unsupported numeric test argument"),
        }
        code.push(quad);
    }
    let call_ip = u32::try_from(code.len()).unwrap();
    let mut call = [0; 22];
    call[0] = 29;
    code.push(call);
    let mut assign = [0; 22];
    assign[0] = 14;
    assign[1] = 2;
    assign[4..6].copy_from_slice(&2u16.to_le_bytes());
    assign[6..10].copy_from_slice(&4000u32.to_le_bytes());
    assign[12..16].copy_from_slice(&2u32.to_le_bytes());
    code.push(assign);
    let mut ret = [0; 22];
    ret[0] = 25;
    code.push(ret);
    let mut image = b"MEX Virtual Machine\x1a".to_vec();
    for value in [
        u32::try_from(code.len()).unwrap(),
        1 + u32::try_from(literals.len()).unwrap(),
        1,
        1,
        32768,
        4096,
        1024 + literals
            .iter()
            .map(|(_, data)| u32::try_from(data.len()).unwrap())
            .sum::<u32>(),
    ] {
        image.extend(value.to_le_bytes());
    }
    for quad in code {
        image.extend(quad);
    }
    symbol(&mut image, "test", 1024);
    image.extend([1, 0]);
    image.extend(0u32.to_le_bytes());
    for (ip, data) in literals {
        symbol(&mut image, "", u32::try_from(data.len()).unwrap());
        image.extend([0, 1]);
        image.extend(1u32.to_le_bytes());
        image.extend(data);
        image.extend(1u16.to_le_bytes());
        image.extend(u32::try_from(ip).unwrap().to_le_bytes());
    }
    symbol(&mut image, "main", 0);
    symbol(&mut image, name, 1);
    image.extend(call_ip.to_le_bytes());
    let program = Program::parse(&image).unwrap();
    let mut vm = Vm::new(&program).unwrap();
    vm.run(b"", host, Limits::default()).unwrap();
    u32::from_le_bytes(vm.global("test").unwrap()[..4].try_into().unwrap())
}
