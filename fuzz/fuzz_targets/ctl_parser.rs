#![no_main]

use std::path::Path;
use std::sync::OnceLock;

use imp_config::{SystemConfig, lex};
use libfuzzer_sys::fuzz_target;

static ROOT: OnceLock<tempfile::TempDir> = OnceLock::new();

fuzz_target!(|data: &[u8]| {
    let root = ROOT.get_or_init(|| tempfile::tempdir().expect("create CTL fuzz root"));
    let entry = root.path().join("max.ctl");
    std::fs::write(&entry, []).expect("create CTL fuzz entry");
    let _ = lex(Path::new("max.ctl"), data);
    let _ = SystemConfig::load_with_reader(&entry, |_| Ok(data.to_vec()));
});
