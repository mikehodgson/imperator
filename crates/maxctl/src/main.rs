//! The Maximus v4 admin CLI: status, broadcast, shutdown, configuration checks, and user
//! administration.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};
use max_config::{ConfigCheck, Severity};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Configuration tools.
    #[command(subcommand)]
    Config(ConfigCommand),
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Validates a system directory offline and summarises its configuration.
    ///
    /// Exits with status 1 when any error is found; warnings alone exit with status 0.
    Check {
        /// The entry control file, or a system directory containing `max.ctl`.
        #[arg(default_value = "max.ctl")]
        path: PathBuf,
    },
}

fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    max_core::telemetry::init("warn")?;
    match cli.command {
        Command::Config(ConfigCommand::Check { path }) => {
            let entry = if path.is_dir() {
                path.join("max.ctl")
            } else {
                path
            };
            let check = ConfigCheck::run(&entry);
            print!("{}", render(&check));
            Ok(if check.has_errors() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            })
        }
    }
}

/// Formats a check as diagnostics grouped by file, a summary, and a result line.
fn render(check: &ConfigCheck) -> String {
    let root = check
        .files
        .first()
        .and_then(|entry| entry.parent())
        .map(Path::to_path_buf);
    let display = |file: &Path| {
        root.as_deref()
            .and_then(|root| file.strip_prefix(root).ok())
            .unwrap_or(file)
            .display()
            .to_string()
    };
    let mut out = String::new();
    let _ = writeln!(out, "Checking {}", check.entry.display());
    for (file, diagnostics) in check.by_file() {
        let _ = writeln!(out, "\n{}", display(file));
        for diagnostic in diagnostics {
            let severity = match diagnostic.severity {
                Severity::Info => "ignored",
                Severity::Warning => "warning",
                Severity::Error => "error",
            };
            let _ = writeln!(
                out,
                "  {}:{}: {severity}: {}",
                diagnostic.location.line, diagnostic.location.column, diagnostic.message
            );
        }
    }
    let summary = &check.summary;
    let _ = writeln!(out, "\nSummary");
    let rows = [
        ("Control files", summary.control_files.to_string()),
        (
            "Message areas",
            format!(
                "{} in {} divisions",
                summary.message_areas, summary.message_divisions
            ),
        ),
        (
            "File areas",
            format!(
                "{} in {} divisions",
                summary.file_areas, summary.file_divisions
            ),
        ),
        (
            "Menus",
            format!("{} with {} options", summary.menus, summary.menu_options),
        ),
        ("Access classes", summary.access_classes.to_string()),
        (
            "Languages",
            format!(
                "{} ({} loaded)",
                summary.languages, summary.languages_loaded
            ),
        ),
        ("Protocols", summary.protocols.to_string()),
        ("Archivers", summary.archivers.to_string()),
        ("Events", summary.events.to_string()),
    ];
    for (label, value) in rows {
        let _ = writeln!(out, "  {label:<15} {value}");
    }
    let errors = check.count(Severity::Error);
    let _ = writeln!(
        out,
        "\n{}: {errors} error(s), {} warning(s), {} ignored v3 feature(s)",
        if errors > 0 { "FAILED" } else { "OK" },
        check.count(Severity::Warning),
        check.count(Severity::Info)
    );
    out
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
