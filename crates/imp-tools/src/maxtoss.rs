use std::{fs, path::PathBuf};

use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use imp_config::{
    AreaDefinitions, MaxCtlSettings, SystemConfig, squish::SquishConfig, system_resolver,
};
use imp_ftn::{
    jobs::{Jobs, log_diagnostic},
    link,
};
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
    for diagnostic in diagnostics.iter().chain(&settings.diagnostics) {
        log_diagnostic(diagnostic);
    }
    let location = paths
        .resolve(&settings.v4.database_path)
        .context("resolve Path Database")?;
    if let Some(parent) = location.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let db = Database::open(&location).with_context(|| format!("open {}", location.display()))?;
    let jobs = Jobs::new(db.clone(), areas, settings.v4.areafix, &mut squish)?;
    if matches!(options.job, Job::Link) {
        let report = link::relink(&db, &squish)?;
        tracing::info!(
            linked = report.linked,
            unresolved = report.unresolved,
            "FTN reply linking complete"
        );
    } else {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                if matches!(options.job, Job::In) {
                    jobs.toss(&paths, &squish, None).await
                } else {
                    jobs.scan(&paths, &squish, matches!(options.job, Job::Out))
                        .await
                }
            })?;
    }
    Ok(())
}
