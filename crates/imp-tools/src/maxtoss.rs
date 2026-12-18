use std::{fs, path::PathBuf};

use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use imp_config::{
    ArchiverDefinitions, AreaDefinitions, Diagnostic, MaxCtlSettings, Severity, SystemConfig,
    V3Platform, squish::SquishConfig, system_resolver,
};
use imp_ftn::{link, scan, toss::Tosser};
use imp_paths::{PathError, SysPath};
use imp_store::Database;

#[cfg(test)]
mod tests {
    use crate::{Cli, Command};
    use clap::Parser;
    use std::path::Path;

    #[test]
    fn system_defaults_to_data_and_accepts_override() -> Result<(), clap::Error> {
        for (args, expected) in [
            (vec!["imp-tools", "imptoss", "in"], "data"),
            (vec!["imp-tools", "imptoss", "in", "--system", "."], "."),
        ] {
            assert!(matches!(
                Cli::try_parse_from(args)?.command,
                Command::Maxtoss(options) if options.system == Path::new(expected)
            ));
        }
        Ok(())
    }
}

#[derive(Args, Debug)]
pub(super) struct Options {
    /// System directory or entry control file.
    #[arg(long, global = true, default_value = imp_core::DEFAULT_SYSTEM_DIRECTORY)]
    system: PathBuf,
    /// Squish config path relative to the system or resolved via Path Remap.
    #[arg(long, global = true, default_value = "squish.cfg")]
    squish: String,
    #[command(subcommand)]
    job: Job,
}

#[derive(Subcommand, Debug)]
enum Job {
    /// Toss received packets and `ARCmail` bundles.
    In,
    /// Scan echomail and route new outbound netmail.
    Out,
    /// Pack and route queued netmail without scanning echoes.
    Squash,
    /// Rebuild missing reply links using FTN message IDs.
    Link,
}

pub(super) fn run(options: &Options) -> Result<()> {
    let (control, diagnostics) = SystemConfig::load(&options.system).map_err(anyhow::Error::msg)?;
    let settings = MaxCtlSettings::parse(&control).map_err(anyhow::Error::msg)?;
    let areas = AreaDefinitions::parse(&control).map_err(anyhow::Error::msg)?;
    let paths = system_resolver(&control, Some(&settings))?;
    let mut squish = SquishConfig::load(&paths, &options.squish)
        .with_context(|| format!("load {}", options.squish))?;
    squish.link_message_areas(&areas);
    for diagnostic in diagnostics
        .iter()
        .chain(&settings.diagnostics)
        .chain(&areas.diagnostics)
        .chain(&squish.diagnostics)
    {
        log(diagnostic);
    }
    let location = paths
        .resolve(&settings.v4.database_path)
        .context("resolve Path Database")?;
    if let Some(parent) = location.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let db = Database::open(&location).with_context(|| format!("open {}", location.display()))?;
    if settings.v4.areafix.enabled {
        ensure!(
            !squish.addresses.is_empty(),
            "configure Address in squish.cfg"
        );
        imp_ftn::areafix::seed(&db, &squish)?;
    }
    tokio::runtime::Builder::new_current_thread().enable_all().build()?
        .block_on(async {
            match options.job {
                Job::In => {
                    let archivers = archivers(&paths, squish.compress.as_deref())?;
                    ensure!(!squish.addresses.is_empty(), "configure Address in squish.cfg");
                    ensure!(!squish.inbound.is_empty(), "configure NetFile in squish.cfg");
                    let robot = settings.v4.areafix.enabled.then(||
                        imp_ftn::areafix::Robot::load(&settings.v4.areafix, &paths, &areas)
                    ).transpose().context("load AreaFix settings")?;
                    let mut tosser = Tosser::new(&db, &squish);
                    if let Some(robot) = &robot {
                        robot.sync_include(&db).context("initialize AreaFix include")?;
                        tosser = tosser.with_robot(robot);
                    }
                    let report = tosser.toss_inbound(&paths, &archivers).await;
                    for failure in &report.failures {
                        tracing::error!(path = %failure.path.display(), member = ?failure.member,
                            error = %failure.error, "FTN inbox input failed");
                    }
                    tracing::info!(counts = ?report.counts, failures = report.failures.len(), "FTN toss complete");
                    if let Some(robot) = &robot {
                        robot.sync_include(&db).context("update AreaFix include")?;
                    }
                    ensure!(report.failures.is_empty(), "{} inbound FTN inputs failed", report.failures.len());
                }
                Job::Out | Job::Squash => {
                    let archivers = archivers(&paths, squish.compress.as_deref())?;
                    let scanner = scan::Scanner::new(&db, &squish, &paths, &archivers);
                    let failures = if matches!(options.job, Job::Out) {
                        log_scan("echo", &scanner.scan_echoes().await?)
                    } else { 0 };
                    let failures = failures + log_scan("netmail", &scanner.route_netmail().await?);
                    ensure!(failures == 0, "{failures} outbound FTN operations failed");
                }
                Job::Link => {
                    let report = link::relink(&db, &squish)?;
                    tracing::info!(linked = report.linked, unresolved = report.unresolved,
                        "FTN reply linking complete");
                }
            }
            Ok(())
        })
}

fn log(diagnostic: &Diagnostic) {
    match diagnostic.severity {
        Severity::Error => tracing::error!(%diagnostic, "FTN configuration diagnostic"),
        Severity::Warning => tracing::warn!(%diagnostic, "FTN configuration diagnostic"),
        Severity::Info => tracing::info!(%diagnostic, "FTN configuration diagnostic"),
    }
}

fn archivers(paths: &SysPath, configured: Option<&str>) -> Result<ArchiverDefinitions> {
    let file = match paths.resolve_existing(configured.unwrap_or("compress.cfg")) {
        Ok(file) => file,
        Err(PathError::NotFound(_)) if configured.is_none() => {
            return Ok(ArchiverDefinitions::default());
        }
        Err(error) => return Err(error).context("resolve FTN archiver definitions"),
    };
    let definitions =
        ArchiverDefinitions::load(&file, V3Platform::Nt).map_err(anyhow::Error::msg)?;
    for diagnostic in &definitions.diagnostics {
        log(diagnostic);
    }
    Ok(definitions)
}

fn log_scan(job: &str, report: &scan::Report) -> usize {
    for failure in &report.failures {
        tracing::error!(job, message_id = failure.message_id, link = ?failure.link,
            error = %failure.error, "FTN outbound operation failed");
    }
    tracing::info!(
        job,
        deliveries = report.deliveries,
        completed = report.completed,
        failures = report.failures.len(),
        "FTN outbound pass complete"
    );
    report.failures.len()
}
