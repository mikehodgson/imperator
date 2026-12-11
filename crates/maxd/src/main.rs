//! The Maximus v4 server: loads configuration and hosts every node over Telnet, RLogin, and SSH.

use anyhow::Result;
use clap::Parser;

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {}

fn main() -> Result<()> {
    let _cli = Cli::parse();
    max_core::telemetry::init("info")?;
    tracing::warn!("maxd is not implemented yet");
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
