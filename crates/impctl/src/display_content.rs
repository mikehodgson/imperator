use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use imp_display::compiler::{self, SourceKind};
use imp_paths::SysPath;

use crate::install::write_new;

const SOURCES: &[(&str, &str, SourceKind)] = &[
    (
        "Misc/Logo.mec",
        include_str!("content/Misc/Logo.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/Welcome.mec",
        include_str!("content/Misc/Welcome.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/Application.mec",
        include_str!("content/Misc/Application.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/NewUser1.mec",
        include_str!("content/Misc/NewUser1.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/NewUser2.mec",
        include_str!("content/Misc/NewUser2.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/ByeBye.mec",
        include_str!("content/Misc/ByeBye.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/Busy.mec",
        include_str!("content/Misc/Busy.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/TimeWarn.mec",
        include_str!("content/Misc/TimeWarn.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/DayLimit.mec",
        include_str!("content/Misc/DayLimit.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/NotFound.mec",
        include_str!("content/Misc/NotFound.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/BadLogon.mec",
        include_str!("content/Misc/BadLogon.mec"),
        SourceKind::Mec,
    ),
    (
        "Misc/Bad_Pwd.mec",
        include_str!("content/Misc/Bad_Pwd.mec"),
        SourceKind::Mec,
    ),
    (
        "Hlp/Contents.mec",
        include_str!("content/Hlp/Contents.mec"),
        SourceKind::Mec,
    ),
    (
        "Hlp/Main.mec",
        include_str!("content/Hlp/Main.mec"),
        SourceKind::Mec,
    ),
    (
        "Hlp/Files.mec",
        include_str!("content/Hlp/Files.mec"),
        SourceKind::Mec,
    ),
    (
        "Hlp/Bored.mec",
        include_str!("content/Hlp/Bored.mec"),
        SourceKind::Mec,
    ),
    (
        "Hlp/MaxEd.mec",
        include_str!("content/Hlp/MaxEd.mec"),
        SourceKind::Mec,
    ),
    (
        "Rip/Lobby.mer",
        include_str!("content/Rip/Lobby.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/Logo.mer",
        include_str!("content/Misc/Logo.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/Welcome.mer",
        include_str!("content/Misc/Welcome.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/Application.mer",
        include_str!("content/Misc/Application.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/NewUser1.mer",
        include_str!("content/Misc/NewUser1.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/NewUser2.mer",
        include_str!("content/Misc/NewUser2.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/ByeBye.mer",
        include_str!("content/Misc/ByeBye.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/Busy.mer",
        include_str!("content/Misc/Busy.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/TimeWarn.mer",
        include_str!("content/Misc/TimeWarn.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/DayLimit.mer",
        include_str!("content/Misc/DayLimit.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/NotFound.mer",
        include_str!("content/Misc/NotFound.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/BadLogon.mer",
        include_str!("content/Misc/BadLogon.mer"),
        SourceKind::Mer,
    ),
    (
        "Misc/Bad_Pwd.mer",
        include_str!("content/Misc/Bad_Pwd.mer"),
        SourceKind::Mer,
    ),
    (
        "Hlp/Contents.mer",
        include_str!("content/Hlp/Contents.mer"),
        SourceKind::Mer,
    ),
    (
        "Hlp/Main.mer",
        include_str!("content/Hlp/Main.mer"),
        SourceKind::Mer,
    ),
];

pub(super) fn output_paths() -> impl Iterator<Item = PathBuf> {
    SOURCES.iter().flat_map(|(source, _, kind)| {
        let source = PathBuf::from(source);
        let mut paths = vec![
            source.clone(),
            source.with_extension(kind.output_extension()),
        ];
        if *kind == SourceKind::Mec {
            paths.push(source.with_extension("gbs"));
        }
        paths
    })
}

pub(super) fn install(directory: &Path) -> Result<()> {
    let paths = SysPath::new(directory)?;
    for (source, text, kind) in SOURCES {
        let source_path = directory.join(source);
        write_new(&source_path, text.as_bytes())?;
        let bytes = compiler::compile(&paths, source, *kind)
            .with_context(|| format!("could not compile default display {source}"))?;
        write_new(&source_path.with_extension(kind.output_extension()), &bytes)?;
        if *kind == SourceKind::Mec {
            write_new(&source_path.with_extension("gbs"), &bytes)?;
        }
    }
    Ok(())
}
