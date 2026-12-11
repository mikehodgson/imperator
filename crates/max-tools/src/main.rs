//! Maximus v4 utilities: `mecca`, `mex`, `maxfb`, and `maxtoss` subcommands.

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Compile MECCA display sources (`.mec`) into display files (`.bbs`).
    Mecca,
    /// Compile MEX scripts (`.mex`) into VM images (`.vm`).
    Mex,
    /// Maintain file-area indexes (`FILES.BBS`).
    Maxfb,
    /// Toss and scan FidoNet mail.
    Maxtoss,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    max_core::telemetry::init("info")?;
    let name = match cli.command {
        Command::Mecca => "mecca",
        Command::Mex => "mex",
        Command::Maxfb => "maxfb",
        Command::Maxtoss => "maxtoss",
    };
    bail!("`max-tools {name}` is not implemented yet")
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
