//! Builds Maximus systems for the importer tests from `tests/fixtures/v3`.

#![allow(dead_code, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use imp_import::{Options, Report, run};
use imp_store::Database;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

/// The workspace fixture directory.
pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3")
}

/// Copies `from` into `to` recursively.
pub fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The fixture system with the `DOSBox` lab data in place, plus a `*.MSG` area named `SDM`.
/// Returns the temp dir (keep it alive) and the system directory inside it.
pub fn lab_system() -> (TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let system = temp.path().join("max");
    copy_dir(&fixtures().join("system"), &system);
    let lab = fixtures().join("data/dosbox-lab");
    for name in [
        "USER.BBS",
        "USER.IDX",
        "CALLERS.BBS",
        "BBSTAT01.BBS",
        "LASTUS01.BBS",
    ] {
        fs::copy(lab.join(name), system.join(name)).unwrap();
    }
    for entry in fs::read_dir(lab.join("MSG")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), system.join("Msg").join(entry.file_name())).unwrap();
        }
    }
    copy_dir(&lab.join("MSG/SDM"), &system.join("Msg/Sdm"));
    copy_dir(&lab.join("FILE/UTIL"), &system.join("File/Util"));
    append(
        &system.join("msgarea.ctl"),
        "\nMsgArea SDM\n        Desc    *.MSG test area\n        Style   *.MSG Local Pub\n        \
         Path    Msg\\Sdm\nEnd MsgArea\n",
    );
    (temp, system)
}

/// Appends text to a file.
pub fn append(path: &Path, text: &str) {
    let mut contents = fs::read_to_string(path).unwrap();
    contents.push_str(text);
    fs::write(path, contents).unwrap();
}

/// SHA-256 of every file under `dir`, by relative path.
pub fn tree_hashes(dir: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    hash_into(dir, dir, &mut out);
    out
}

fn hash_into(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            hash_into(root, &path, out);
        } else {
            let digest = Sha256::digest(fs::read(&path).unwrap());
            let hex = digest.iter().fold(String::new(), |mut s, b| {
                let _ = write!(s, "{b:02x}");
                s
            });
            out.insert(path.strip_prefix(root).unwrap().to_path_buf(), hex);
        }
    }
}

/// Imports `system` into a fresh database. Returns the report, the open database, and the
/// temp dir holding it.
pub fn import(system: &Path) -> (Report, Database, TempDir) {
    let out = tempfile::tempdir().unwrap();
    let db_path = out.path().join("v4.db");
    let report = run(
        &Options {
            system: system.to_path_buf(),
            database: Some(db_path.clone()),
            ..Options::default()
        },
        &mut |_| {},
    )
    .unwrap();
    (report, Database::open(db_path).unwrap(), out)
}

/// Adds the synthetic Squish base as area `SYN` and the synthetic `*.MSG` base as `ECHO`.
pub fn add_synthetic_message_areas(system: &Path) {
    let synthetic = fixtures().join("synthetic");
    for ext in ["SQD", "SQI", "SQL"] {
        fs::copy(
            synthetic.join(format!("squish/SYNTH.{ext}")),
            system.join(format!("Msg/SYNTH.{ext}")),
        )
        .unwrap();
    }
    copy_dir(&synthetic.join("sdm"), &system.join("Msg/Echo"));
    add_msg_area(system, "SYN", "Squish Echo Pub", "Msg\\Synth");
    add_msg_area(system, "ECHO", "*.MSG Echo Pub", "Msg\\Echo");
}

/// Appends a message area to the system's `msgarea.ctl`.
pub fn add_msg_area(system: &Path, name: &str, style: &str, path: &str) {
    append(
        &system.join("msgarea.ctl"),
        &format!(
            "\nMsgArea {name}\n        Style   {style}\n        Path    {path}\nEnd MsgArea\n"
        ),
    );
}
