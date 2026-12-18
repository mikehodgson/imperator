//! Imperator utilities: display compilation, file maintenance, transfers, and mail tools.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use imp_config::{MaxCtlSettings, SystemConfig, system_resolver};
use imp_core::ftn_address::FtnAddress;
use imp_display::compiler::{SourceKind, compile};
use imp_ftn::binkp::Mailer;
use imp_paths::SysPath;

mod maxfb;
mod maxtoss;
mod mex;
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
    /// Compile MEX source or inspect a VM image.
    Mex(mex::Options),
    /// Maintain file-area indexes (`FILES.BBS`).
    #[command(name = "impfb", visible_alias = "maxfb")]
    Maxfb(maxfb::Options),
    /// Run a built-in file transfer over local binary stdin/stdout.
    Transfer(transfer::Options),
    /// Toss and scan FidoNet mail.
    #[command(name = "imptoss", visible_alias = "maxtoss")]
    Maxtoss(maxtoss::Options),
    /// Exchange queued mail with a configured binkp peer.
    Binkp {
        /// The configured FTN address to call.
        peer: FtnAddress,
        /// System directory or entry control file.
        #[arg(long, default_value = imp_core::DEFAULT_SYSTEM_DIRECTORY)]
        system: PathBuf,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    imp_core::telemetry::init("info")?;
    match cli.command {
        Command::Mecca { source, output } => mecca(&source, output.as_deref()),
        Command::Mex(options) => mex::run(&options),
        Command::Maxfb(options) => maxfb::run(&options),
        Command::Transfer(options) => transfer::run(&options),
        Command::Maxtoss(options) => maxtoss::run(&options),
        Command::Binkp { peer, system } => {
            let (config, diagnostics) = SystemConfig::load(system).map_err(anyhow::Error::msg)?;
            let settings = MaxCtlSettings::parse(&config).map_err(anyhow::Error::msg)?;
            for diagnostic in diagnostics.iter().chain(&settings.diagnostics) {
                tracing::warn!(%diagnostic, "binkp configuration diagnostic");
            }
            let paths = system_resolver(&config, Some(&settings))?;
            let mailer = Mailer::load(paths, &settings.v4.binkp)?;
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(mailer.poll(&peer))?;
            Ok(())
        }
    }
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
    use super::{Cli, Command};
    use clap::{CommandFactory, Parser};

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn binkp_uses_default_system_and_accepts_override() -> Result<(), clap::Error> {
        for (args, expected) in [
            (vec!["imp-tools", "binkp", "2:244/1"], "data"),
            (vec!["imp-tools", "binkp", "2:244/1", "--system", "."], "."),
        ] {
            assert!(matches!(
                Cli::try_parse_from(args)?.command,
                Command::Binkp { system, .. } if system == std::path::Path::new(expected)
            ));
        }
        Ok(())
    }

    #[test]
    fn utility_names_and_legacy_aliases_parse() {
        for name in ["impfb", "maxfb"] {
            assert!(
                Cli::try_parse_from(["imp-tools", name])
                    .is_ok_and(|cli| matches!(cli.command, Command::Maxfb(_)))
            );
        }
        for name in ["imptoss", "maxtoss"] {
            assert!(
                Cli::try_parse_from(["imp-tools", name, "in"])
                    .is_ok_and(|cli| matches!(cli.command, Command::Maxtoss(_)))
            );
        }
    }
}
