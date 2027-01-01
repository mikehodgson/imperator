//! The Imperator admin CLI: status, broadcast, shutdown, configuration checks, and user
//! administration.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use imp_admin::{
    Command as AdminCommand, Endpoint, Message, PROTOCOL_VERSION, Reply, Request, Response,
    read_frame, write_frame,
};
use imp_config::system_resolver;
use imp_config::{ConfigCheck, MaxCtlSettings, Severity, SystemConfig};
use imp_store::Database;

mod areafix;
mod ban;
mod install;
mod user_keys;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// System directory or its max.ctl entry file.
    #[arg(long, global = true, default_value = imp_core::DEFAULT_SYSTEM_DIRECTORY)]
    system: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a fresh Imperator system or explicitly upgrade from Maximus.
    Init(Box<install::Init>),
    /// Configuration tools.
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Manage registered public keys for a BBS account.
    #[command(subcommand)]
    UserKeys(user_keys::Command),
    /// Set an account password directly in the local database (stop the daemon first).
    SetPassword {
        /// BBS account name (not an alias).
        user: String,
        /// Read one line from standard input instead of prompting twice.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Manage local FTN links and echo subscriptions.
    AreaFix(areafix::Options),
    /// Show server and node status.
    Status,
    /// List active nodes.
    Nodes,
    /// Broadcast a message to connected callers.
    Broadcast {
        /// Message to display.
        message: String,
    },
    /// Disconnect one node.
    Kick {
        /// One-based node number.
        node: u16,
    },
    /// Request a configuration reload.
    Reload,
    /// Gracefully stop the server.
    Shutdown {
        /// Message shown to connected callers.
        #[arg(long, default_value = "The system is shutting down.")]
        message: String,
        /// Maximum seconds to let sessions finish.
        #[arg(long, default_value_t = 30)]
        grace: u64,
    },
    /// Stream server control events until Ctrl-C.
    Events,
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Validates a system directory offline and summarises its configuration.
    ///
    /// Exits with status 1 when any error is found; warnings alone exit with status 0.
    Check {
        /// The entry control file, or a system directory containing `max.ctl`.
        path: Option<PathBuf>,
    },
    /// Edit IP bans, rate limits and failed-login protection offline.
    #[command(subcommand)]
    Ban(ban::Command),
}

fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    imp_core::telemetry::init("warn")?;
    match cli.command {
        Command::Init(options) => {
            install::run(&cli.system, *options)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Config(ConfigCommand::Check { path }) => {
            let check = ConfigCheck::run(path.as_deref().unwrap_or(&cli.system));
            print!("{}", render(&check));
            Ok(if check.has_errors() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            })
        }
        Command::Config(ConfigCommand::Ban(command)) => {
            ban::run(&cli.system, command)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::UserKeys(command) => {
            user_keys::run(&cli.system, command)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::SetPassword {
            user,
            password_stdin,
        } => {
            install::set_password(&cli.system, &user, password_stdin)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::AreaFix(options) => {
            areafix::run(&cli.system, options)?;
            Ok(ExitCode::SUCCESS)
        }
        command => {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            runtime.block_on(run_admin(&cli.system, command))?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

async fn run_admin(system: &Path, command: Command) -> Result<()> {
    if matches!(&command, Command::Events) {
        let endpoint = resolve_endpoint(system)?;
        let mut stream = imp_admin::connect(&endpoint)
            .await
            .with_context(|| format!("cannot connect to admin endpoint {}", endpoint.address()))?;
        send_request(&mut stream, 1, AdminCommand::Subscribe).await?;
        match read_frame(&mut stream).await? {
            Some(Message::Response(Response {
                id: 1,
                result: Ok(Reply::Subscribed),
                ..
            })) => println!("Subscribed; press Ctrl-C to stop."),
            Some(Message::Response(response)) => {
                bail!("admin subscription failed: {:?}", response.result)
            }
            other => bail!("unexpected admin subscription response: {other:?}"),
        }
        loop {
            tokio::select! {
                result = read_frame(&mut stream) => match result? {
                    Some(Message::Event(event)) => println!("{event:?}"),
                    Some(message) => println!("{message:?}"),
                    None => bail!("admin connection closed"),
                },
                result = tokio::signal::ctrl_c() => {
                    result?;
                    return Ok(());
                }
            }
        }
    }

    let admin_command = match command {
        Command::Status => AdminCommand::Status,
        Command::Nodes => AdminCommand::Nodes,
        Command::Broadcast { message } => AdminCommand::Broadcast { message },
        Command::Kick { node } => AdminCommand::Kick { node },
        Command::Reload => AdminCommand::Reload,
        Command::Shutdown { message, grace } => AdminCommand::Shutdown {
            message,
            grace_seconds: grace,
        },
        Command::Config(_)
        | Command::Events
        | Command::Init(_)
        | Command::UserKeys(_)
        | Command::SetPassword { .. }
        | Command::AreaFix(_) => {
            bail!("invalid admin command")
        }
    };
    let endpoint = resolve_endpoint(system)?;
    let mut stream = imp_admin::connect(&endpoint)
        .await
        .with_context(|| format!("cannot connect to admin endpoint {}", endpoint.address()))?;
    send_request(&mut stream, 1, admin_command).await?;
    match read_frame(&mut stream).await? {
        Some(Message::Response(response))
            if response.version == PROTOCOL_VERSION && response.id == 1 =>
        {
            match response.result {
                Ok(Reply::Status(status)) => {
                    println!(
                        "Imperator v{} — up {}s — {} of {} nodes in use",
                        status.version,
                        status.uptime_seconds,
                        status.nodes_in_use,
                        status.node_capacity
                    );
                    for listener in status.listeners {
                        println!("  {listener}");
                    }
                }
                Ok(Reply::Nodes(nodes)) if nodes.is_empty() => println!("No nodes are in use."),
                Ok(Reply::Nodes(nodes)) => {
                    println!("Node  Transport  Peer  Connected");
                    for node in nodes {
                        println!(
                            "{:<5} {:<10} {:<24} {}s",
                            node.number, node.transport, node.peer, node.connected_seconds
                        );
                    }
                }
                Ok(Reply::Accepted { message }) => println!("{message}"),
                Ok(
                    Reply::Subscribed
                    | Reply::LogTail(_)
                    | Reply::LogPage(_)
                    | Reply::Snooping { .. },
                ) => {
                    bail!("unexpected admin response")
                }
                Err(message) => bail!("admin command failed: {message}"),
            }
        }
        Some(message) => bail!("unexpected admin response: {message:?}"),
        None => bail!("admin connection closed before replying"),
    }
    Ok(())
}

async fn send_request<W>(stream: &mut W, id: u64, command: AdminCommand) -> Result<()>
where
    W: tokio::io::AsyncWrite + Unpin,
{
    write_frame(
        stream,
        &Message::Request(Request {
            version: PROTOCOL_VERSION,
            id,
            command,
        }),
    )
    .await?;
    Ok(())
}

fn system_database(system: &Path) -> Result<Database> {
    let (config, _) = SystemConfig::load(system)
        .map_err(|error| anyhow!("{}: {}", error.location, error.message))?;
    let settings = MaxCtlSettings::parse(&config)
        .map_err(|error| anyhow!("{}: {}", error.location, error.message))?;
    let paths = system_resolver(&config, Some(&settings))?;
    let path = paths
        .resolve(&settings.v4.database_path)
        .context("invalid Path Database")?;
    anyhow::ensure!(path.is_file(), "no BBS database at {}", path.display());
    Ok(Database::open(path)?)
}

fn resolve_endpoint(system: &Path) -> Result<Endpoint> {
    let (config, diagnostics) = SystemConfig::load(system)
        .map_err(|error| anyhow!("{}: {}", error.location, error.message))?;
    let settings = MaxCtlSettings::parse(&config)
        .map_err(|error| anyhow!("{}: {}", error.location, error.message))?;
    for diagnostic in diagnostics.iter().chain(&settings.diagnostics) {
        match diagnostic.severity {
            Severity::Error => {
                tracing::error!(location = %diagnostic.location, "{}", diagnostic.message);
            }
            Severity::Warning => {
                tracing::warn!(location = %diagnostic.location, "{}", diagnostic.message);
            }
            Severity::Info => {
                tracing::info!(location = %diagnostic.location, "{}", diagnostic.message);
            }
        }
    }
    let system_root = config.entry.parent().unwrap_or(&config.entry);
    #[cfg(unix)]
    {
        match settings.v4.admin_socket.as_deref() {
            Some(path) => {
                let resolver = system_resolver(&config, Some(&settings))
                    .context("cannot resolve Admin Socket from max.ctl")?;
                let path = resolver
                    .resolve(path)
                    .with_context(|| format!("invalid Admin Socket {path:?}"))?;
                Ok(Endpoint::Unix(path))
            }
            None => Ok(Endpoint::for_system(system_root, None)?),
        }
    }
    #[cfg(windows)]
    {
        Ok(Endpoint::for_system(
            system_root,
            settings.v4.admin_socket.as_deref(),
        )?)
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
        "\n{}: {errors} error(s), {} warning(s), {} ignored Maximus feature(s)",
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
