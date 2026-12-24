use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use imp_mex::compiler;

use crate::install::write_new;

macro_rules! scripts {
    ($($name:literal),+ $(,)?) => {
        &[$((concat!($name, ".mex"), include_bytes!(concat!("content/M/", $name, ".mex")))),+]
    };
}

const HEADER: &str = "starter.mh";
const SCRIPTS: &[(&str, &[u8])] = scripts!(
    "AreaList", "Callers", "Card", "ChgDOB", "ChgSex", "Class", "Dir", "FileArea", "HeadChat",
    "HeadChg", "HeadFile", "HeadMsg", "LastRd", "Logo", "MexChat", "MsgArea", "Stats", "Taglist",
    "TimeWarn", "Userlist",
);

pub(super) fn output_paths() -> impl Iterator<Item = PathBuf> {
    std::iter::once(Path::new("M").join(HEADER)).chain(SCRIPTS.iter().flat_map(|(name, _)| {
        let source = Path::new("M").join(name);
        let image = source.with_extension("vm");
        [source, image]
    }))
}

pub(super) fn install(directory: &Path) -> Result<()> {
    let root = directory.join("M");
    write_new(&root.join(HEADER), include_bytes!("content/M/starter.mh"))?;
    for (name, text) in SCRIPTS {
        let source = root.join(name);
        write_new(&source, text)?;
        let image =
            compiler::compile(&source, &root, compiler::Options::default()).with_context(|| {
                format!("could not compile default MEX script {}", source.display())
            })?;
        write_new(&source.with_extension("vm"), &image)?;
    }
    Ok(())
}
