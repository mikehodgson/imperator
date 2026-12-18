use std::path::Path;

use anyhow::{Context as _, Result, ensure};
use imp_config::{MadFile, V3Platform};
use imp_paths::SysPath;

use crate::install::write_new;

const ENGLISH: &str = include_str!("content/english.mad");
pub(super) const ENGLISH_PATH: &str = "Lang/english.mad";

pub(super) fn install(directory: &Path) -> Result<()> {
    let paths = SysPath::new(directory)?;
    write_new(&directory.join(ENGLISH_PATH), ENGLISH.as_bytes())?;
    let language = MadFile::load(ENGLISH_PATH, &paths, V3Platform::Nt)
        .context("could not compile the default English language")?;
    ensure!(
        !language.symbols.is_empty(),
        "the default English language contains no symbols"
    );
    Ok(())
}
