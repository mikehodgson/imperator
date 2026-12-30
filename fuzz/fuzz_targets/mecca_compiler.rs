#![no_main]

use std::sync::{Mutex, OnceLock};

use imp_display::compiler::{self, SourceKind};
use imp_paths::SysPath;
use libfuzzer_sys::fuzz_target;

static ROOT: OnceLock<Mutex<tempfile::TempDir>> = OnceLock::new();

fuzz_target!(|data: &[u8]| {
    let root =
        ROOT.get_or_init(|| Mutex::new(tempfile::tempdir().expect("create MECCA fuzz root")));
    let root = root.lock().expect("lock MECCA fuzz root");
    std::fs::write(root.path().join("fuzz.mec"), data).expect("write MECCA fuzz input");
    if let Ok(paths) = SysPath::new(root.path()) {
        let _ = compiler::compile(&paths, "fuzz.mec", SourceKind::Mec);
    }
});
