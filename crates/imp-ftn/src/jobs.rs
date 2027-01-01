//! Shared inbound and outbound passes for standalone and automatic mail jobs.

use std::fs;

use imp_config::{
    ArchiverDefinitions, AreaDefinitions, Diagnostic, Severity, V3Platform, areafix,
    squish::{Inbound, SquishConfig},
};
use imp_paths::{PathError, SysPath};
use imp_store::Database;

use crate::{scan, toss::Tosser};

/// Failure preparing or running a mail pass.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Essential Squish settings are missing.
    #[error("{0}")]
    Config(&'static str),
    /// An archiver configuration could not be loaded.
    #[error("{0}")]
    Diagnostic(Box<Diagnostic>),
    /// An FTN path could not be resolved.
    #[error(transparent)]
    Path(#[from] PathError),
    /// A filesystem operation failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// An AreaFix database operation failed.
    #[error(transparent)]
    Store(#[from] imp_store::Error),
    /// Loading AreaFix policy or updating its include failed.
    #[error("prepare or update AreaFix: {0}")]
    AreaFix(#[from] crate::toss::Error),
    /// An outbound pass could not complete.
    #[error(transparent)]
    Scan(#[from] scan::Error),
    /// One or more inputs failed; details are logged individually.
    #[error("{0} inbound FTN inputs failed")]
    Inbound(usize),
    /// One or more deliveries failed; details are logged individually.
    #[error("{0} outbound FTN operations failed")]
    Outbound(usize),
}

/// Database and AreaFix state needed by both mail passes.
#[derive(Debug)]
pub struct Jobs {
    db: Database,
    areas: AreaDefinitions,
    areafix: areafix::Settings,
}

impl Jobs {
    /// Links Squish areas to the BBS and initializes AreaFix if enabled.
    ///
    /// # Errors
    /// Returns configuration or database errors.
    pub fn new(
        db: Database,
        areas: AreaDefinitions,
        areafix: areafix::Settings,
        config: &mut SquishConfig,
    ) -> Result<Self, Error> {
        config.link_message_areas(&areas);
        for diagnostic in areas.diagnostics.iter().chain(&config.diagnostics) {
            log_diagnostic(diagnostic);
        }
        if areafix.enabled {
            require_address(config)?;
            crate::areafix::seed(&db, config)?;
        }
        Ok(Self { db, areas, areafix })
    }

    /// Tosses all configured inboxes without removing files, or consumes successful
    /// inputs from the selected mailer inbox only. Run on a mail-job worker.
    ///
    /// # Errors
    /// Returns configuration, I/O, and input processing errors.
    pub async fn toss(
        &self,
        paths: &SysPath,
        config: &SquishConfig,
        mailer_inbox: Option<&Inbound>,
    ) -> Result<(), Error> {
        require_address(config)?;
        if config.inbound.is_empty() {
            return Err(Error::Config("configure NetFile in squish.cfg"));
        }
        let archivers = archivers(paths, config.compress.as_deref())?;
        // A listener, poll command and manual toss can all use the same inbox.
        let _lock = self.lock()?;
        let robot = (self.areafix.enabled || !self.areafix.uplinks.is_empty())
            .then(|| crate::areafix::Robot::load(&self.areafix, paths, &self.areas))
            .transpose()?;
        let mut tosser = Tosser::new(&self.db, config);
        if let Some(robot) = &robot {
            robot.sync_include(&self.db)?;
            tosser = tosser.with_robot(robot);
        }
        let report = if let Some(inbox) = mailer_inbox {
            if !paths.resolve(&inbox.path)?.try_exists()? {
                return Ok(());
            }
            tosser.toss_mailer_inbox(paths, &archivers, inbox).await
        } else {
            tosser.toss_inbound(paths, &archivers).await
        };
        for failure in &report.failures {
            tracing::error!(path = %failure.path.display(), member = ?failure.member,
                error = %failure.error, "FTN inbox input failed");
        }
        tracing::info!(counts = ?report.counts, failures = report.failures.len(), "FTN toss complete");
        if let Some(robot) = &robot {
            robot.sync_include(&self.db)?;
        }
        if report.failures.is_empty() {
            Ok(())
        } else {
            Err(Error::Inbound(report.failures.len()))
        }
    }

    /// Exports queued messages to BSO. Run on a mail-job worker.
    ///
    /// # Errors
    /// Returns errors preparing the spool or delivering messages.
    pub async fn scan(
        &self,
        paths: &SysPath,
        config: &SquishConfig,
        echoes: bool,
    ) -> Result<(), Error> {
        let archivers = archivers(paths, config.compress.as_deref())?;
        let _lock = self.lock()?;
        let scanner = scan::Scanner::new(&self.db, config, paths, &archivers);
        let failures = if echoes {
            log_scan("echo", &scanner.scan_echoes().await?)
        } else {
            0
        } + log_scan("netmail", &scanner.route_netmail().await?);
        if failures == 0 {
            Ok(())
        } else {
            Err(Error::Outbound(failures))
        }
    }

    fn lock(&self) -> Result<fs::File, Error> {
        let path = self.db.path().with_added_extension("mail-jobs.lock");
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        file.lock()?;
        Ok(file)
    }
}

fn require_address(config: &SquishConfig) -> Result<(), Error> {
    if config.addresses.is_empty() {
        return Err(Error::Config("configure Address in squish.cfg"));
    }
    Ok(())
}

/// Logs an FTN configuration diagnostic with its original severity.
pub fn log_diagnostic(diagnostic: &Diagnostic) {
    match diagnostic.severity {
        Severity::Error => tracing::error!(%diagnostic, "FTN configuration diagnostic"),
        Severity::Warning => tracing::warn!(%diagnostic, "FTN configuration diagnostic"),
        Severity::Info => tracing::info!(%diagnostic, "FTN configuration diagnostic"),
    }
}

fn archivers(paths: &SysPath, configured: Option<&str>) -> Result<ArchiverDefinitions, Error> {
    let file = match paths.resolve_existing(configured.unwrap_or("compress.cfg")) {
        Ok(file) => file,
        Err(PathError::NotFound(_)) if configured.is_none() => {
            return Ok(ArchiverDefinitions::default());
        }
        Err(error) => return Err(error.into()),
    };
    let definitions = ArchiverDefinitions::load(&file, V3Platform::Nt)
        .map_err(|error| Error::Diagnostic(Box::new(error)))?;
    for diagnostic in &definitions.diagnostics {
        log_diagnostic(diagnostic);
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
