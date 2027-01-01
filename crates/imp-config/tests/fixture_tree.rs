//! Checks that `tests/fixtures/v3/system` is a complete Maximus install: every path the shipped
//! control files name exists once `Path System` (`C:\Max\`) is remapped onto the fixture
//! directory.
//!
//! This test uses a deliberately simple line scanner and resolver. The real ones are the
//! `imp-config` lexer and `imp-paths` (later stories).

// Integration-test helpers are test code; a missing fixture should panic.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

const PATH_SYSTEM: &str = r"C:\Max\";

fn system_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

/// Reads a control file and returns its non-comment lines, trimmed.
fn ctl_lines(name: &str) -> Vec<String> {
    let bytes = fs::read(system_root().join(name)).unwrap();
    String::from_utf8_lossy(&bytes)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with(['%', ';']))
        .map(str::to_owned)
        .collect()
}

/// If `line` starts with the (possibly multi-word) `keyword`, returns the remaining words.
fn args_after<'a>(line: &'a str, keyword: &str) -> Option<Vec<&'a str>> {
    let mut words = line.split_whitespace();
    for want in keyword.split_whitespace() {
        if !words.next()?.eq_ignore_ascii_case(want) {
            return None;
        }
    }
    Some(words.collect())
}

fn first_arg<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    args_after(line, keyword).and_then(|a| a.first().copied())
}

/// Applies the test remap (`C:\Max\` -> fixture root), then resolves each component
/// case-insensitively.
fn resolve(v3_path: &str) -> Option<PathBuf> {
    let relative = if v3_path.len() >= PATH_SYSTEM.len()
        && v3_path[..PATH_SYSTEM.len()].eq_ignore_ascii_case(PATH_SYSTEM)
    {
        &v3_path[PATH_SYSTEM.len()..]
    } else {
        v3_path
    };
    let mut current = system_root();
    for part in relative.split(['\\', '/']).filter(|p| !p.is_empty()) {
        let found = fs::read_dir(&current)
            .ok()?
            .filter_map(Result::ok)
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))?;
        current = found.path();
    }
    Some(current)
}

/// Resolves a display-file reference, which has no extension in Maximus.
fn resolve_display(v3_path: &str) -> Option<PathBuf> {
    let (dir, stem) = v3_path.rsplit_once('\\').unwrap_or(("", v3_path));
    let dir = resolve(dir)?;
    fs::read_dir(&dir)
        .ok()?
        .filter_map(Result::ok)
        .find_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let file_stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
            file_stem.eq_ignore_ascii_case(stem).then(|| e.path())
        })
}

#[test]
fn path_system_is_the_default_install_dir() {
    let system = ctl_lines("max.ctl")
        .iter()
        .find_map(|l| first_arg(l, "Path System").map(str::to_owned));
    assert_eq!(system.as_deref(), Some(PATH_SYSTEM));
}

#[test]
fn shipped_control_files_keep_their_maximus_names() {
    let mut names: Vec<_> = fs::read_dir(system_root())
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ctl"))
        })
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "access.ctl",
            "colors.ctl",
            "filearea.ctl",
            "language.ctl",
            "max.ctl",
            "menus.ctl",
            "mexbank.ctl",
            "msgarea.ctl",
            "protocol.ctl",
            "reader.ctl",
        ]
    );
}

#[test]
fn max_ctl_directories_exist() {
    let keywords = [
        "Path Misc",
        "Path Language",
        "Path Temp",
        "Path IPC",
        "Menu Path",
        "RIP Path",
        "Stage Path",
    ];
    let lines = ctl_lines("max.ctl");
    for keyword in keywords {
        let value = lines
            .iter()
            .find_map(|l| first_arg(l, keyword))
            .unwrap_or_else(|| panic!("max.ctl has no `{keyword}`"));
        let path = resolve(value).unwrap_or_else(|| panic!("`{keyword} {value}` is missing"));
        assert!(path.is_dir(), "`{keyword} {value}` is not a directory");
    }
}

#[test]
fn included_control_files_exist() {
    let includes: Vec<_> = ctl_lines("max.ctl")
        .iter()
        .filter_map(|l| first_arg(l, "Include").map(str::to_owned))
        .collect();
    assert!(includes.len() >= 8, "expected the shipped Include list");
    for name in includes {
        assert!(resolve(&name).is_some_and(|p| p.is_file()), "{name}");
    }
}

#[test]
fn uses_display_files_exist() {
    let mut checked = 0;
    for line in ctl_lines("max.ctl") {
        // `Uses <screen> <file>`
        let Some(args) = args_after(&line, "Uses") else {
            continue;
        };
        let file = args
            .get(1)
            .unwrap_or_else(|| panic!("`{line}` has no file"));
        assert!(
            resolve_display(file).is_some(),
            "`{line}`: display file missing"
        );
        checked += 1;
    }
    assert!(checked >= 25, "only {checked} Uses lines found");
}

#[test]
fn area_directories_exist() {
    let mut checked = 0;
    for (file, keywords) in [
        ("msgarea.ctl", &["Path"][..]),
        ("filearea.ctl", &["Download", "Upload"][..]),
        ("reader.ctl", &["Work Directory"][..]),
    ] {
        for line in ctl_lines(file) {
            for keyword in keywords {
                if let Some(value) = first_arg(&line, keyword) {
                    let path =
                        resolve(value).unwrap_or_else(|| panic!("{file}: `{line}` is missing"));
                    assert!(path.is_dir(), "{file}: `{line}` is not a directory");
                    checked += 1;
                }
            }
        }
    }
    assert!(checked >= 10, "only {checked} area paths found");
}

#[test]
fn manifest_lists_every_file() {
    let manifest = fs::read_to_string(system_root().join("../system.MANIFEST.txt")).unwrap();
    let listed = manifest.lines().filter(|l| !l.starts_with('#')).count();
    let mut on_disk = 0;
    let mut stack = vec![system_root()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name().is_some_and(|n| n != ".gitkeep") {
                on_disk += 1;
            }
        }
    }
    assert_eq!(listed, on_disk);
}
