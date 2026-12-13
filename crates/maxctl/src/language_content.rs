use std::path::Path;

use anyhow::{Context as _, Result, ensure};
use max_config::{MadFile, V3Platform};
use max_paths::SysPath;

use crate::install::write_new;

const ENGLISH: &str = include_str!("content/english.mad");

pub(super) fn install(directory: &Path) -> Result<()> {
    let paths = SysPath::new(directory)?;
    write_new(&directory.join("Lang/english.mad"), ENGLISH.as_bytes())?;
    let language = MadFile::load("Lang/english.mad", &paths, V3Platform::Nt)
        .context("could not compile the default English language")?;
    ensure!(
        !language.symbols.is_empty(),
        "the default English language contains no symbols"
    );
    Ok(())
}
