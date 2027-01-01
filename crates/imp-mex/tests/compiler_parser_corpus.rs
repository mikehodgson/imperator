//! Opt-in acceptance check for a user-supplied Maximus 3.02 source tree.

use std::{error::Error, fs, path::PathBuf};

use imp_mex::compiler::parse;

#[test]
#[ignore = "requires a local Maximus source tree in IMP_V3_MEX_SOURCE"]
fn parses_all_shipped_scripts_and_main_header() -> Result<(), Box<dyn Error>> {
    let root = PathBuf::from(
        std::env::var_os("IMP_V3_MEX_SOURCE")
            .ok_or("set IMP_V3_MEX_SOURCE to the Maximus source root containing m and lang")?,
    );
    let scripts = root.join("m");
    let mut files = fs::read_dir(&scripts)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    files.retain(|path| {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mex"))
    });
    assert_eq!(
        files.len(),
        25,
        "expected the complete Maximus script corpus"
    );
    files.push(scripts.join("max.mh"));
    files.sort();
    let mut failures = Vec::new();
    for path in files {
        match parse(&path, &root) {
            Ok(unit) if !unit.items.is_empty() => {}
            Ok(_) => failures.push(format!("{}: parsed no declarations", path.display())),
            Err(error) => failures.push(format!("{}: {error}", path.display())),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
