//! Reference compiler parity without redistributing compiled legacy assets.

use std::{fmt::Write as _, path::Path};

use max_display::compiler::{SourceKind, compile};
use max_legacy::mecca::{Decoder, Token};
use max_paths::SysPath;
use sha2::{Digest, Sha256};

#[test]
fn all_shipped_sources_match_lab_mecca() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system");
    let paths = SysPath::new(&root).unwrap();
    for (subdir, count, hash) in [
        (
            "Hlp",
            14,
            "092b0367437df62706f881cba68f83b343e294afb83d5540b92cf9fb73e8648f",
        ),
        (
            "Misc",
            63,
            "f83f44c41f09a70999a7d6a7f261d76e99003158ab927bd0ef1c209854541605",
        ),
        (
            "Rip",
            7,
            "a59387bc2c5049324570a4e14be2465c7ffef06086e3d05e1b2785f9b72e12df",
        ),
    ] {
        let mut sources: Vec<_> = root
            .join(subdir)
            .read_dir()
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter_map(|path| SourceKind::from_path(&path).map(|kind| (path, kind)))
            .collect();
        sources.sort_by(|(left, _), (right, _)| left.file_name().cmp(&right.file_name()));
        assert_eq!(sources.len(), count, "{subdir}");
        let mut digest = Sha256::new();
        for (file, kind) in sources {
            let name = file.file_name().unwrap().to_str().unwrap();
            let output = compile(&paths, &format!("{subdir}\\{name}"), kind).unwrap();
            for item in Decoder::new(&output) {
                let item = item.unwrap_or_else(|error| panic!("{name}: {error}"));
                assert!(
                    !matches!(item.token, Token::Unknown { .. }),
                    "{name}: {item:?}"
                );
            }
            digest.update(name.as_bytes());
            digest.update(b"\0");
            digest.update(Sha256::digest(&output));
        }
        let mut actual = String::new();
        for byte in digest.finalize() {
            write!(actual, "{byte:02x}").unwrap();
        }
        assert_eq!(actual, hash, "{subdir}");
    }
}

#[test]
fn rejects_unknown_directives_and_include_cycles_with_locations() {
    let dir = tempfile::tempdir().unwrap();
    let paths = SysPath::new(dir.path()).unwrap();
    for (input, message) in [
        (
            "first\r\n[typo]",
            "probe.mec:2: unknown MECCA directive `typo`",
        ),
        (
            "[include probe.mec]",
            "cyclic or excessively nested MECCA include",
        ),
        ("[goto absent]", "undefined MECCA label `absent`"),
    ] {
        std::fs::write(dir.path().join("probe.mec"), input).unwrap();
        let error = compile(&paths, "probe.mec", SourceKind::Mec).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
}
