//! Command-line entry point for the Maximus to Imperator importer.

use std::io::{IsTerminal as _, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, Result};
use clap::Parser;
use imp_import::{Options, Progress};

/// Imports a Maximus system into an Imperator database. The Maximus files are only read.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// The Maximus system directory, or its `max.ctl`.
    #[arg(default_value = imp_core::DEFAULT_SYSTEM_DIRECTORY)]
    system: PathBuf,
    /// The Imperator database to create [default: `Database` from max.ctl, else Imperator.db in the
    /// system directory].
    #[arg(long)]
    db: Option<PathBuf>,
    /// Import into a temporary database and report what would happen; nothing is written.
    #[arg(long)]
    dry_run: bool,
    /// Also write the report as JSON to this file.
    #[arg(long, value_name = "FILE")]
    report: Option<PathBuf>,
    /// Replace an existing database.
    #[arg(long)]
    force: bool,
}

fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    // Issues are collected in the report, so only errors are logged as they happen.
    imp_core::telemetry::init("error")?;
    let options = Options {
        system: cli.system,
        database: cli.db,
        dry_run: cli.dry_run,
        force: cli.force,
    };
    let terminal = std::io::stderr().is_terminal();
    let mut progress = |event: Progress<'_>| show_progress(event, terminal);
    let report = imp_import::run(&options, &mut progress)?;
    if terminal {
        eprint!("\r\x1b[K");
    }
    print!("{report}");
    if let Some(path) = cli.report {
        let json = report.to_json()?;
        std::fs::write(&path, json + "\n")
            .with_context(|| format!("cannot write {}", path.display()))?;
    }
    Ok(if report.invariant_failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn show_progress(event: Progress<'_>, terminal: bool) {
    let mut err = std::io::stderr().lock();
    match event {
        Progress::Step {
            number,
            total,
            name,
        } => {
            if terminal {
                let _ = write!(err, "\r\x1b[K");
            }
            let _ = writeln!(err, "[{number}/{total}] {name}");
        }
        Progress::Items { name, done, total } if terminal => {
            let _ = write!(err, "\r\x1b[K  {name}: {done}/{total}");
            let _ = err.flush();
        }
        Progress::Items { name, done, total } => {
            if done == total {
                let _ = writeln!(err, "  {name}: {total}");
            }
        }
    }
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
        assert_eq!(
            Cli::try_parse_from(["imp-import"])?.system,
            PathBuf::from("data")
        );
        assert_eq!(
            Cli::try_parse_from(["imp-import", "."])?.system,
            PathBuf::from(".")
        );
        Ok(())
    }
}
