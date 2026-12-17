//! Fixture locations shared by the codec tests.

#![allow(clippy::unwrap_used, dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

/// `tests/fixtures/v3/` at the repository root.
pub fn v3() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3")
}

/// A file under `tests/fixtures/v3/synthetic/`.
pub fn synthetic(rel: &str) -> Vec<u8> {
    fs::read(v3().join("synthetic").join(rel)).unwrap()
}

/// A directory under `tests/fixtures/v3/synthetic/`.
pub fn synthetic_dir(rel: &str) -> PathBuf {
    v3().join("synthetic").join(rel)
}

/// A file under `tests/fixtures/v3/data/dosbox-lab/`, written by Maximus 3.01 under `DOSBox`.
pub fn lab(rel: &str) -> Vec<u8> {
    fs::read(v3().join("data/dosbox-lab").join(rel)).unwrap()
}

/// A directory under `tests/fixtures/v3/data/dosbox-lab/`.
pub fn lab_dir(rel: &str) -> PathBuf {
    v3().join("data/dosbox-lab").join(rel)
}

/// Formats a DOS stamp as `YYYY-MM-DD HH:MM:SS`.
pub fn stamp(stamp: imp_core::timestamp::DosStamp) -> String {
    stamp
        .to_datetime()
        .unwrap()
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string()
}
