//! Checks `tests/fixtures/v3/data/MANIFEST.md` against the committed authentic files.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

fn files_under(dir: &Path, prefix: &str, out: &mut BTreeSet<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if entry.file_type().unwrap().is_dir() {
            files_under(&entry.path(), &format!("{name}/"), out);
        } else {
            out.insert(name);
        }
    }
}

#[test]
fn dosbox_lab_manifest_matches_the_files() {
    let data = common::v3().join("data");
    let manifest = fs::read_to_string(data.join("MANIFEST.md")).unwrap();
    let mut listed = BTreeSet::new();
    for line in manifest.lines().filter(|l| l.starts_with("| `dosbox-lab/")) {
        let cells: Vec<&str> = line
            .split('|')
            .map(|c| c.trim().trim_matches('`'))
            .collect();
        let (path, size, sha) = (cells[1], cells[2], cells[3]);
        let bytes = fs::read(data.join(path)).unwrap();
        assert_eq!(bytes.len().to_string(), size, "{path}");
        let digest = Sha256::digest(&bytes)
            .iter()
            .fold(String::new(), |mut s, b| {
                write!(s, "{b:02x}").unwrap();
                s
            });
        assert_eq!(digest, sha, "{path}");
        listed.insert(path.to_owned());
    }
    let mut present = BTreeSet::new();
    files_under(&data.join("dosbox-lab"), "dosbox-lab/", &mut present);
    assert_eq!(listed, present);
}
