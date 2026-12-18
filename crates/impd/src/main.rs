//! The Imperator server: hosts nodes over Telnet, RLogin, SSH, or a local console.

mod local;
#[cfg(target_os = "linux")]
mod notify;
#[cfg(windows)]
mod service;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use impd::{Daemon, SHUTDOWN_MESSAGE};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// The system directory, or its entry control file.
    #[arg(long, short, default_value = imp_core::DEFAULT_SYSTEM_DIRECTORY, global = true)]
    system: PathBuf,
    /// Run one interactive local call without opening network listeners.
    #[arg(long)]
    local: bool,
    /// Seconds that sessions get to finish after the shutdown warning.
    #[arg(long, default_value_t = 30, global = true)]
    grace: u64,
    #[cfg(windows)]
    #[command(subcommand)]
    command: Option<Command>,
}

#[cfg(windows)]
#[derive(Debug, clap::Subcommand)]
enum Command {
    /// Install or remove the Windows service.
    #[command(subcommand)]
    Service(service::Command),
}

fn main() -> Result<()> {
    #[cfg(windows)]
    {
        let mut args = std::env::args_os().skip(1);
        if args
            .next()
            .is_some_and(|arg| arg == imp_door::runner::CONSOLE_CHILD)
        {
            std::process::exit(imp_door::runner::console_child(args)?.code().unwrap_or(1));
        }
    }
    let cli = Cli::parse();
    #[cfg(windows)]
    if let Some(Command::Service(command)) = cli.command {
        anyhow::ensure!(!cli.local, "--local cannot be used with service commands");
        return service::run(command, &cli.system, Duration::from_secs(cli.grace));
    }
    imp_core::telemetry::init(if cli.local { "warn" } else { "info" })?;
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cli))
}

async fn run(cli: Cli) -> Result<()> {
    if cli.local {
        return local::run(&cli.system, Duration::from_secs(cli.grace)).await;
    }
    let mut daemon = Daemon::start(&cli.system).await?;
    #[cfg(target_os = "linux")]
    notify::systemd(b"READY=1").context("notify systemd that Imperator is ready")?;
    tracing::info!("ready");
    let (message, grace) = tokio::select! {
        result = impd::shutdown_requested() => {
            result?;
            (SHUTDOWN_MESSAGE.to_owned(), Duration::from_secs(cli.grace))
        }
        request = daemon.wait_for_admin_shutdown() => {
            let request = request.context("admin shutdown channel closed")?;
            (request.message, request.grace)
        }
    };
    #[cfg(target_os = "linux")]
    if let Err(error) = notify::systemd(b"STOPPING=1") {
        tracing::warn!(%error, "could not notify systemd that Imperator is stopping");
    }
    tracing::info!(grace = grace.as_secs(), "shutting down");
    let closed = daemon.shutdown(&message, grace).await;
    tracing::info!(closed, "stopped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::{CommandFactory, Parser};
    use std::path::PathBuf;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn system_defaults_to_data_and_accepts_override() -> Result<(), clap::Error> {
        assert_eq!(Cli::try_parse_from(["impd"])?.system, PathBuf::from("data"));
        assert_eq!(
            Cli::try_parse_from(["impd", "--system", "."])?.system,
            PathBuf::from(".")
        );
        Ok(())
    }
}
