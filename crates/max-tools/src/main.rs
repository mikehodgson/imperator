//! Maximus v4 utilities: display compilation, file maintenance, transfers, and mail tools.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use max_display::compiler::{SourceKind, compile};
use max_paths::SysPath;

mod maxfb;
mod transfer;

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Compile a MECCA display source (`.mec` or `.mer`).
    Mecca {
        /// Source file.
        source: PathBuf,
        /// Destination; defaults to the source with a `.bbs` or `.rbs` extension.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Inspect a compiled MEX script (`.vm`).
    Mex {
        /// Disassemble a VM image.
        #[arg(long, value_name = "IMAGE")]
        disasm: PathBuf,
    },
    /// Maintain file-area indexes (`FILES.BBS`).
    Maxfb(maxfb::Options),
    /// Run a built-in file transfer over local binary stdin/stdout.
    Transfer(transfer::Options),
    /// Toss and scan FidoNet mail.
    Maxtoss,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    max_core::telemetry::init("info")?;
    let name = match cli.command {
        Command::Mecca { source, output } => return mecca(&source, output.as_deref()),
        Command::Mex { disasm } => return disassemble(&disasm),
        Command::Maxfb(options) => return maxfb::run(&options),
        Command::Transfer(options) => return transfer::run(&options),
        Command::Maxtoss => "maxtoss",
    };
    bail!("`max-tools {name}` is not implemented yet")
}

fn disassemble(path: &Path) -> Result<()> {
    use std::io::{Read as _, Write as _};

    const MAX_IMAGE: u64 = 16 * 1024 * 1024;
    let mut image = Vec::new();
    std::fs::File::open(path)
        .with_context(|| format!("open {}", path.display()))?
        .take(MAX_IMAGE + 1)
        .read_to_end(&mut image)?;
    if image.len() as u64 > MAX_IMAGE {
        bail!("MEX image {} exceeds 16 MiB", path.display());
    }
    let program =
        max_mex::Program::parse(&image).with_context(|| format!("load {}", path.display()))?;
    let mut listing = String::new();
    program.disassemble(&mut listing)?;
    std::io::stdout().lock().write_all(listing.as_bytes())?;
    Ok(())
}

fn mecca(source: &Path, output: Option<&Path>) -> Result<()> {
    let kind = SourceKind::from_path(source).context("MECCA input must be .mec or .mer")?;
    let source = source
        .canonicalize()
        .with_context(|| format!("locate {}", source.display()))?;
    let default_output = source.with_extension(kind.output_extension());
    let output = output.unwrap_or(&default_output);
    match output.canonicalize() {
        Ok(path) if path == source => bail!("MECCA output must not overwrite the source"),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("locate {}", output.display())),
    }
    let paths = SysPath::new(source.parent().context("MECCA source has no parent")?)?;
    let name = source
        .file_name()
        .and_then(|value| value.to_str())
        .context("MECCA filename is not Unicode")?;
    let bytes = compile(&paths, name, kind)?;
    std::fs::write(output, bytes).with_context(|| format!("write {}", output.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
