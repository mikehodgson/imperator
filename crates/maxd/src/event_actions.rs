//! Daemon-owned dispatch of explicitly configured scheduled jobs.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use jiff::{SignedDuration, ZonedDateTime};
use max_config::{EventActionKind, MessageRenum, TossDirection};
use max_paths::SysPath;
use max_store::{Database, events, messages};
use tokio::{
    process::Command,
    sync::watch,
    task::JoinHandle,
    time::{self, MissedTickBehavior},
};

use crate::{login::Login, schedule::Schedule};

const COMMAND_TIMEOUT: Duration = Duration::from_hours(1);

#[derive(Debug)]
pub(crate) struct Runner {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Runner {
    pub(crate) fn start(
        login: Arc<Login>,
        paths: SysPath,
        root: PathBuf,
        entry: PathBuf,
        number: u8,
    ) -> Option<Self> {
        if !login.limits.schedule.enabled() {
            return None;
        }
        let jobs = Jobs {
            db: login.database.clone(),
            root,
            paths,
            entry,
            number,
            retention: login.menus.message_retention(),
        };
        let (stop, receiver) = watch::channel(false);
        let task = tokio::spawn(async move {
            jobs.run(&login.limits.schedule, receiver).await;
        });
        Some(Self { stop, task })
    }

    pub(crate) fn stop(&self) {
        self.stop.send_replace(true);
    }

    pub(crate) async fn join(self) {
        if let Err(error) = self.task.await {
            tracing::error!(%error, "event runner stopped unexpectedly");
        }
    }
}

struct Jobs {
    db: Database,
    root: PathBuf,
    paths: SysPath,
    entry: PathBuf,
    number: u8,
    retention: Vec<(String, MessageRenum)>,
}

impl Jobs {
    async fn run(self, schedule: &Schedule, mut stop: watch::Receiver<bool>) {
        let mut tick = time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = stop.wait_for(|stop| *stop) => return,
                _ = tick.tick() => {}
            }
            if let Err(error) = self.scan(schedule, &ZonedDateTime::now(), &mut stop).await {
                tracing::error!(%error, "could not read scheduled occurrences");
            }
        }
    }

    async fn scan(
        &self,
        schedule: &Schedule,
        now: &ZonedDateTime,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        for job in schedule.due(now)? {
            if *stop.borrow() {
                return Ok(());
            }
            let _exclusive = if job.action.exclusive {
                // Prevent admission until every current call has saved its accounting.
                tokio::select! {
                    biased;
                    _ = stop.wait_for(|stop| *stop) => return Ok(()),
                    guard = schedule.callers.write() => Some(guard),
                }
            } else {
                None
            };
            let (task, index, day) = (self.number, job.index, job.day);
            let claim = self
                .db
                .write_async(move |tx| events::claim(tx, task, index, day))
                .await;
            let name = &job.action.name;
            match claim {
                Ok(true) => {
                    tracing::info!(%name, task, index, %day, "starting scheduled action");
                    if let Err(error) = self.dispatch(&job.action.kind, now, stop).await {
                        tracing::error!(%name, task, index, %day, error = %format_args!("{error:#}"), "scheduled action failed");
                    } else {
                        tracing::info!(%name, task, index, %day, "scheduled action finished");
                    }
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::error!(%name, task, index, %day, %error, "could not claim scheduled action");
                }
            }
        }
        schedule.finish_scan(now.timestamp());
        Ok(())
    }

    async fn dispatch(
        &self,
        kind: &EventActionKind,
        now: &ZonedDateTime,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        let (program, args) = match kind {
            EventActionKind::Command { program, args } => (
                self.resolve_program(program).await?,
                args.iter().map(OsString::from).collect::<Vec<_>>(),
            ),
            EventActionKind::Maxtoss { direction, program } => (
                match program {
                    Some(program) => self.resolve_program(program).await?,
                    None => std::env::current_exe()?
                        .with_file_name(format!("max-tools{}", std::env::consts::EXE_SUFFIX)),
                },
                vec![
                    "maxtoss".into(),
                    match direction {
                        TossDirection::In => "in",
                        TossDirection::Out => "out",
                    }
                    .into(),
                    "--system".into(),
                    self.entry.as_os_str().to_owned(),
                ],
            ),
            EventActionKind::Maintenance => return self.maintain(now).await,
        };
        run_command(&program, &args, &self.root, stop).await
    }

    async fn resolve_program(&self, program: &str) -> Result<PathBuf> {
        let paths = self.paths.clone();
        let program = program.to_owned();
        tokio::task::spawn_blocking(move || {
            paths
                .resolve_existing(&program)
                .with_context(|| format!("locate scheduled executable {program:?}"))
        })
        .await?
    }

    async fn maintain(&self, now: &ZonedDateTime) -> Result<()> {
        let plans = self
            .retention
            .iter()
            .map(|(tag, limits)| {
                let cutoff = limits
                    .max_age_days
                    .filter(|days| *days != 0)
                    .map(|days| {
                        let elapsed = SignedDuration::from_hours(i64::from(days) * 24);
                        now.timestamp()
                            .checked_sub(elapsed)
                            .map(|at| at.to_zoned_datetime(now.time_zone().clone()).datetime())
                    })
                    .transpose()
                    .with_context(|| format!("retention cutoff for message area {tag}"))?;
                Ok::<_, anyhow::Error>((tag.clone(), limits.max_messages, cutoff))
            })
            .collect::<Result<Vec<_>>>()?;
        let (areas, pruned) = self
            .db
            .write_async(move |tx| {
                let (mut areas, mut pruned) = (0, 0);
                for (tag, count, cutoff) in plans {
                    if let Some(area) = messages::area_by_tag(tx, &tag)? {
                        pruned += messages::maintain(tx, area.id, count, cutoff)?;
                        areas += 1;
                    }
                }
                Ok((areas, pruned))
            })
            .await?;
        tracing::info!(areas, pruned, "packed scheduled message areas");
        Ok(())
    }
}

async fn run_command(
    program: &Path,
    args: &[OsString],
    root: &Path,
    stop: &mut watch::Receiver<bool>,
) -> Result<()> {
    if *stop.borrow() {
        bail!("daemon shutdown prevented scheduled executable from starting");
    }
    #[cfg(windows)]
    if !program
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        bail!("scheduled programs on Windows must be .exe files, not batch files");
    }
    let mut child = {
        let _launch = max_core::process::spawn_guard()?;
        Command::new(program)
            .args(args)
            .current_dir(root)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("start {}", program.display()))?
    };
    let status = tokio::select! {
        biased;
        () = async { drop(stop.wait_for(|stop| *stop).await); } => {
            child.kill().await.context("stop scheduled executable during shutdown")?;
            bail!("scheduled executable stopped for daemon shutdown");
        }
        result = time::timeout(COMMAND_TIMEOUT, child.wait()) => if let Ok(result) = result {
            result.context("wait for scheduled executable")?
        } else {
            child.kill().await.context("stop timed-out scheduled executable")?;
            bail!("scheduled executable exceeded the one-hour timeout");
        }
    };
    if !status.success() {
        bail!("{} exited with {status}", program.display());
    }
    Ok(())
}
