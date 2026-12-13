//! The Maximus v4 server: loads configuration and hosts every node over Telnet, RLogin, and SSH.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use maxd::{Daemon, SHUTDOWN_MESSAGE};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// The system directory, or its entry control file.
    #[arg(long, short, default_value = ".")]
    system: PathBuf,
    /// Seconds that sessions get to finish after the shutdown warning.
    #[arg(long, default_value_t = 30)]
    grace: u64,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    max_core::telemetry::init("info")?;
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run(cli))
}

async fn run(cli: Cli) -> Result<()> {
    let daemon = Daemon::start(&cli.system).await?;
    tracing::info!("ready");
    maxd::shutdown_requested().await?;
    tracing::info!(grace = cli.grace, "shutting down");
    let closed = daemon
        .shutdown(SHUTDOWN_MESSAGE, Duration::from_secs(cli.grace))
        .await;
    tracing::info!(closed, "stopped");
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
