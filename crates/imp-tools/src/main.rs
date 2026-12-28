//! Imperator utilities: display compilation, file maintenance, transfers, and mail tools.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use imp_config::{MaxCtlSettings, SystemConfig, system_resolver};
use imp_core::ftn_address::FtnAddress;
use imp_core::syslog::{SysLog, SysLogOptions};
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
    /// Rebuild MECCA display variants (`.bbs`, `.gbs`, and `.rbs`).
    Mecca {
        /// A `.mec` or `.mer` source; also uses its matching companion if present.
        source: PathBuf,
        /// Compile only the named source to this destination.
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
            let log = settings
                .system
                .log_file
                .as_deref()
                .map(|name| -> Result<_> {
                    let path = paths.resolve(name).context("invalid Log File path")?;
                    Ok(Arc::new(SysLog::open(
                        path,
                        SysLogOptions {
                            mode: settings.system.log_mode.into(),
                            ..SysLogOptions::default()
                        },
                    )?))
                })
                .transpose()?;
            let mailer = Mailer::load(paths, &config, &settings.v4, None)?.with_system_log(
                log,
                Some(
                    settings
                        .system
                        .name
                        .as_deref()
                        .unwrap_or("Imperator")
                        .to_owned(),
                ),
            );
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
    let paths = SysPath::new(source.parent().context("MECCA source has no parent")?)?;
    let name = source
        .file_name()
        .and_then(|value| value.to_str())
        .context("MECCA filename is not Unicode")?;
    if let Some(output) = output {
        check_mecca_output(output, &source, None)?;
        return write_mecca_output(output, &compile(&paths, name, kind)?);
    }

    let stem = source
        .file_stem()
        .and_then(|value| value.to_str())
        .context("MECCA source has no Unicode stem")?;
    let (companion_kind, extension) = match kind {
        SourceKind::Mec => (SourceKind::Mer, ".mer"),
        SourceKind::Mer => (SourceKind::Mec, ".mec"),
    };
    let companion = paths.resolve_with_extensions(stem, &[extension])?;
    let mut builds = vec![(kind, compile(&paths, name, kind)?)];
    if companion.is_some() {
        builds.push((
            companion_kind,
            compile(&paths, &format!("{stem}{extension}"), companion_kind)?,
        ));
    }
    let mut outputs = Vec::new();
    for (kind, bytes) in &builds {
        for ext in kind.output_extensions() {
            let output = paths.resolve(&format!("{stem}.{ext}"))?;
            check_mecca_output(&output, &source, companion.as_deref())?;
            outputs.push((output, bytes));
        }
    }
    for (output, bytes) in outputs {
        write_mecca_output(&output, bytes)?;
    }
    Ok(())
}

fn check_mecca_output(output: &Path, source: &Path, companion: Option<&Path>) -> Result<()> {
    match output.canonicalize() {
        Ok(path) if path == source || companion == Some(path.as_path()) => {
            bail!(
                "MECCA output {} must not overwrite a source",
                output.display()
            )
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("locate {}", output.display())),
    }
}

fn write_mecca_output(output: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(output, bytes).with_context(|| format!("write {}", output.display()))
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
