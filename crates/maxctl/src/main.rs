//! The Maximus v4 admin CLI: status, broadcast, shutdown, configuration checks, and user
//! administration.

use anyhow::Result;
use clap::Parser;

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {}

fn main() -> Result<()> {
    let _cli = Cli::parse();
    max_core::telemetry::init("info")?;
    tracing::warn!("maxctl is not implemented yet");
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
