use std::{fs, path::Path};

use anyhow::{Context as _, Result, ensure};
use jiff::ZonedDateTime;
use imp_config::FileArea;
use imp_display::language::{Param, StringId};
use imp_paths::{PathError, SysPath};
use imp_store::{
    files::{self, Entry, EntryData, FileData, FileFlags},
    security::{self, AuditEntry},
    users::{self, User},
};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{Session, area, file_prompt, prompt_line, safe_line, unavailable};

struct KillStage {
    original: std::path::PathBuf,
    staged: std::path::PathBuf,
    directory: tempfile::TempDir,
}

struct HurlPlan {
    entry_id: i64,
    source_area_id: i64,
    source_tag: String,
    target_tag: String,
    file_name: String,
    original: FileData,
    moved: FileData,
    source_path: Option<std::path::PathBuf>,
    target_path: std::path::PathBuf,
    copied: bool,
    actor: String,
    snapshot: User,
    level: u16,
}

impl Session<'_> {
    pub(super) async fn file_kill<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        argument: &str,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(operator) = self.fresh_operator(login, user).await? else {
            return unavailable(login, io).await;
        };
        let Some(area) = self.current_file_area(user).cloned() else {
            return unavailable(login, io).await;
        };
        let name = requested_name(login, io, user, argument).await?;
        let Some(entry) = self.file_entry(login, user, &area, &name).await? else {
            return unavailable(login, io).await;
        };
        let EntryData::File(file) = &entry.data else {
            return unavailable(login, io).await;
        };
        let physical = resolve_file(&self.system.paths, &area, file)?;
        let stage = stage_for_kill(physical).await?;
        let actor = operator.name.clone();
        let snapshot = user.clone();
        let target = format!("{}/{}", area.name, file.name);
        let detail = file.name.clone();
        let at = ZonedDateTime::now().datetime();
        let entry_id = entry.id;
        let area_id = entry.area_id;
        let file_data = file.clone();
        let level = self.system.sysop_level.unwrap_or(u16::MAX);
        let result = login
            .database
            .write_async(move |db| {
                if !fresh_sysop(db, &snapshot, level)? {
                    return Ok(false);
                }
                let Some(live) = files::entry(db, entry_id)? else {
                    return Ok(false);
                };
                if live.area_id != area_id || live.data != EntryData::File(file_data) {
                    return Ok(false);
                }
                files::remove(db, entry_id)?;
                security::audit(
                    db,
                    &AuditEntry {
                        at,
                        actor,
                        action: "file.kill".into(),
                        target,
                        detail,
                    },
                )?;
                Ok(true)
            })
            .await;
        match result {
            Ok(true) => {
                drop(stage);
                operation_complete(login, io, &file.name).await
            }
            Ok(false) => {
                restore_kill(stage).await?;
                unavailable(login, io).await
            }
            Err(error) => {
                restore_kill(stage).await?;
                Err(error.into())
            }
        }
    }

    pub(super) async fn file_hurl<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        argument: &str,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(operator) = self.fresh_operator(login, user).await? else {
            return unavailable(login, io).await;
        };
        let Some(plan) = self
            .prepare_hurl(login, io, user, &operator, argument)
            .await?
        else {
            return Ok(());
        };
        let result = commit_hurl(&login.database, &plan).await;
        match result {
            Ok(true) => {
                if plan.copied
                    && let Some(source) = plan.source_path
                    && let Err(error) = tokio::fs::remove_file(source).await
                {
                    tracing::warn!(%error, filename = %plan.file_name, "hurl left the source file behind");
                }
                operation_complete(login, io, &plan.file_name).await
            }
            Ok(false) => {
                if plan.copied {
                    tokio::fs::remove_file(plan.target_path).await?;
                }
                unavailable(login, io).await
            }
            Err(error) => {
                if plan.copied {
                    tokio::fs::remove_file(plan.target_path).await?;
                }
                Err(error.into())
            }
        }
    }

    async fn prepare_hurl<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        operator: &User,
        argument: &str,
    ) -> Result<Option<HurlPlan>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(source_area) = self.current_file_area(user).cloned() else {
            unavailable(login, io).await?;
            return Ok(None);
        };
        let name = requested_name(login, io, user, argument).await?;
        let Some(entry) = self.file_entry(login, user, &source_area, &name).await? else {
            unavailable(login, io).await?;
            return Ok(None);
        };
        let EntryData::File(source_file) = &entry.data else {
            unavailable(login, io).await?;
            return Ok(None);
        };
        let target_name = prompt_line(
            login,
            io,
            StringId::FileHurlAreaPrompt,
            &[],
            b"\r\nTarget file area: ",
        )
        .await?;
        let Some(target_area) = self
            .file_entries(user)
            .into_iter()
            .filter_map(area)
            .find(|area| area.name.eq_ignore_ascii_case(&target_name))
            .cloned()
        else {
            unavailable(login, io).await?;
            return Ok(None);
        };
        if target_area.name.eq_ignore_ascii_case(&source_area.name) {
            unavailable(login, io).await?;
            return Ok(None);
        }
        let Some(target_directory) = target_area.download.as_deref() else {
            unavailable(login, io).await?;
            return Ok(None);
        };
        let paths = self.system.paths.clone();
        let source_path = resolve_file(&paths, &source_area, source_file)?;
        let target_root = paths.resolve_existing(target_directory)?;
        ensure!(target_root.is_dir(), "target file area is not a directory");
        let target_path = resolve_child(&paths, target_directory, &source_file.name)?;
        if source_path.is_none() {
            match paths.resolve_existing(&target_path.to_string_lossy()) {
                Ok(_) => {
                    unavailable(login, io).await?;
                    return Ok(None);
                }
                Err(PathError::NotFound(_)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let copied = match &source_path {
            Some(source) if source != &target_path => {
                let source = source.clone();
                let destination = target_path.clone();
                tokio::task::spawn_blocking(move || copy_new_file(&source, &destination)).await??;
                true
            }
            _ => false,
        };
        let mut moved = source_file.clone();
        moved.path = None;
        if source_path.is_none() {
            moved.flags |= FileFlags::OFFLINE;
        } else {
            moved.flags.0 &= !FileFlags::OFFLINE.0;
        }
        Ok(Some(HurlPlan {
            entry_id: entry.id,
            source_area_id: entry.area_id,
            source_tag: source_area.name,
            target_tag: target_area.name,
            file_name: source_file.name.clone(),
            original: source_file.clone(),
            moved,
            source_path,
            target_path,
            copied,
            actor: operator.name.clone(),
            snapshot: user.clone(),
            level: self.system.sysop_level.unwrap_or(u16::MAX),
        }))
    }

    pub(super) async fn file_override<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        argument: &str,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(operator) = self.fresh_operator(login, user).await? else {
            return unavailable(login, io).await;
        };
        let Some(area) = self.current_file_area(user).cloned() else {
            return unavailable(login, io).await;
        };
        let name = requested_name(login, io, user, argument).await?;
        let Some(entry) = self.file_entry(login, user, &area, &name).await? else {
            return unavailable(login, io).await;
        };
        let EntryData::File(mut file) = entry.data.clone() else {
            return unavailable(login, io).await;
        };
        let path = prompt_line(
            login,
            io,
            StringId::FileOverridePathPrompt,
            &[],
            b"\r\nOverride directory: ",
        )
        .await?;
        if !valid_override_path(&self.system.paths, &path, &file.name)? {
            return unavailable(login, io).await;
        }
        file.path = Some(path.clone());
        let actor = operator.name.clone();
        let snapshot = user.clone();
        let target = format!("{}/{}", area.name, file.name);
        let name = file.name.clone();
        let detail = path;
        let at = ZonedDateTime::now().datetime();
        let entry_id = entry.id;
        let area_id = entry.area_id;
        let original = entry.data;
        let level = self.system.sysop_level.unwrap_or(u16::MAX);
        let result = login
            .database
            .write_async(move |db| {
                if !fresh_sysop(db, &snapshot, level)? {
                    return Ok(false);
                }
                let Some(live) = files::entry(db, entry_id)? else {
                    return Ok(false);
                };
                if live.area_id != area_id || live.data != original {
                    return Ok(false);
                }
                files::update(db, entry_id, &EntryData::File(file))?;
                security::audit(
                    db,
                    &AuditEntry {
                        at,
                        actor,
                        action: "file.override".into(),
                        target,
                        detail,
                    },
                )?;
                Ok(true)
            })
            .await?;
        if !result {
            return unavailable(login, io).await;
        }
        operation_complete(login, io, &name).await
    }

    async fn fresh_operator(&self, login: &Login, user: &User) -> Result<Option<User>> {
        let Some(level) = self.system.sysop_level else {
            return Ok(None);
        };
        let snapshot = user.clone();
        let id = user.id;
        let result = login
            .database
            .read_async(move |db| {
                Ok(users::get(db, id)?.filter(|current| authorized(current, &snapshot, level)))
            })
            .await?;
        Ok(result)
    }

    async fn file_entry(
        &self,
        login: &Login,
        user: &User,
        area: &FileArea,
        name: &str,
    ) -> Result<Option<Entry>> {
        let snapshot = user.clone();
        let tag = area.name.clone();
        let name = name.to_owned();
        login
            .database
            .read_async(move |db| {
                let Some(current) = users::get(db, snapshot.id)? else {
                    return Ok(None);
                };
                if !authorized_same_user(&current, &snapshot)
                    || current.file_area != snapshot.file_area
                {
                    return Ok(None);
                }
                let Some(area) = files::area_by_tag(db, &tag)? else {
                    return Ok(None);
                };
                Ok(files::find(db, area.id, &name)?
                    .filter(|entry| matches!(entry.data, EntryData::File(_))))
            })
            .await
            .map_err(Into::into)
    }
}

async fn commit_hurl(
    database: &imp_store::Database,
    plan: &HurlPlan,
) -> std::result::Result<bool, imp_store::Error> {
    let snapshot = plan.snapshot.clone();
    let level = plan.level;
    let entry_id = plan.entry_id;
    let source_area_id = plan.source_area_id;
    let original = plan.original.clone();
    let target_tag = plan.target_tag.clone();
    let file_name = plan.file_name.clone();
    let moved = plan.moved.clone();
    let actor = plan.actor.clone();
    let audit_target = format!("{}/{}", plan.source_tag, plan.file_name);
    let detail = plan.target_tag.clone();
    let at = ZonedDateTime::now().datetime();
    database
        .write_async(move |db| {
            if !fresh_sysop(db, &snapshot, level)? {
                return Ok(false);
            }
            let Some(live) = files::entry(db, entry_id)? else {
                return Ok(false);
            };
            if live.area_id != source_area_id || live.data != EntryData::File(original) {
                return Ok(false);
            }
            let Some(target) = files::area_by_tag(db, &target_tag)? else {
                return Ok(false);
            };
            if files::find(db, target.id, &file_name)?.is_some() {
                return Ok(false);
            }
            files::append(db, target.id, &EntryData::File(moved))?;
            files::remove(db, entry_id)?;
            security::audit(
                db,
                &AuditEntry {
                    at,
                    actor,
                    action: "file.hurl".into(),
                    target: audit_target,
                    detail,
                },
            )?;
            Ok(true)
        })
        .await
}

async fn requested_name<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    user: &User,
    argument: &str,
) -> Result<String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if argument.trim().is_empty() {
        file_prompt(
            login,
            io,
            user,
            imp_config::DisplayFileKeyword::FilenameFormat,
        )
        .await
    } else {
        Ok(argument.trim().to_owned())
    }
}

fn authorized(current: &User, snapshot: &User, level: u16) -> bool {
    !current.is_deleted()
        && current.file_area == snapshot.file_area
        && current.priv_level >= level
        && authorized_same_user(current, snapshot)
}

fn authorized_same_user(current: &User, snapshot: &User) -> bool {
    super::super::message_actions::same_access(current, snapshot)
}

fn fresh_sysop(
    db: &imp_store::rusqlite::Transaction<'_>,
    snapshot: &User,
    level: u16,
) -> Result<bool, imp_store::Error> {
    Ok(users::get(db, snapshot.id)?.is_some_and(|current| authorized(&current, snapshot, level)))
}

fn resolve_file(
    paths: &SysPath,
    area: &FileArea,
    file: &FileData,
) -> Result<Option<std::path::PathBuf>> {
    let Some(directory) = file.path.as_deref().or(area.download.as_deref()) else {
        return Ok(None);
    };
    let directory_path = match paths.resolve_existing(directory) {
        Ok(path) => path,
        Err(PathError::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let candidate = resolve_child(paths, directory, &file.name)?;
    match paths.resolve_existing(&candidate.to_string_lossy()) {
        Ok(path)
            if path.parent() == Some(directory_path.as_path())
                && fs::metadata(&path)?.is_file() =>
        {
            Ok(Some(path))
        }
        Ok(_) | Err(PathError::NotFound(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn resolve_child(paths: &SysPath, directory: &str, name: &str) -> Result<std::path::PathBuf> {
    ensure!(super::filename(name) && !name.contains(['*', '?']));
    let path = paths.resolve(&format!(
        "{}\\{}",
        directory.trim_end_matches(['\\', '/']),
        name
    ))?;
    Ok(path)
}

async fn stage_for_kill(path: Option<std::path::PathBuf>) -> Result<Option<KillStage>> {
    tokio::task::spawn_blocking(move || {
        let Some(original) = path else {
            return Ok(None);
        };
        let parent = original.parent().context("file has no parent directory")?;
        let directory = tempfile::Builder::new()
            .prefix(".max-kill-")
            .tempdir_in(parent)?;
        let staged = directory.path().join("payload");
        fs::rename(&original, &staged)?;
        Ok(Some(KillStage {
            original,
            staged,
            directory,
        }))
    })
    .await?
}

async fn restore_kill(stage: Option<KillStage>) -> Result<()> {
    if let Some(stage) = stage {
        tokio::task::spawn_blocking(move || {
            fs::rename(&stage.staged, &stage.original)?;
            drop(stage.directory);
            Ok::<_, std::io::Error>(())
        })
        .await??;
    }
    Ok(())
}

fn valid_override_path(paths: &SysPath, directory: &str, name: &str) -> Result<bool> {
    let directory_path = match paths.resolve_existing(directory) {
        Ok(path) if path.is_dir() => path,
        Ok(_) | Err(PathError::NotFound(_)) => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    let candidate = resolve_child(paths, directory, name)?;
    match paths.resolve_existing(&candidate.to_string_lossy()) {
        Ok(path) => Ok(path.parent() == Some(directory_path.as_path()) && path.is_file()),
        Err(PathError::NotFound(_)) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn copy_new_file(source: &Path, destination: &Path) -> std::io::Result<()> {
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let result = (|| {
        let mut input = fs::File::open(source)?;
        std::io::copy(&mut input, &mut output)?;
        output.sync_all()
    })();
    if result.is_err() {
        drop(output);
        let _ = fs::remove_file(destination);
    }
    result
}

async fn operation_complete<R, W>(login: &Login, io: &mut LoginIo<R, W>, name: &str) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let name = safe_line(name);
    io.prompt(
        &login.displays,
        StringId::FileOperationComplete,
        &[Param::Text(&name)],
        b"\r\nFile operation completed for %s.\r\n",
    )
    .await
}
