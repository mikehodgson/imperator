use imp_config::{AreaEntry, FileArea, FileAreaFlag};
use imp_store::{files, users};
use imp_xfer::zmodem::{self, ReceivedFile};
use russh_sftp::{
    protocol::{File, StatusCode},
    server::StatusReply,
};
use tokio::time::Instant;

use super::{OfflineFiles, dir_attributes, failed};
use crate::menu::{
    file_desk::{
        MAX_DIZ_BYTES, MAX_UPLOAD_BYTES, UPLOAD_TIME_LIMIT, UploadOutcome, clean_description,
    },
    message_actions::same_access,
};

pub(super) struct Upload {
    area: String,
    name: String,
    description: bool,
    started: Instant,
    bytes: Vec<u8>,
    failed: bool,
}

impl Upload {
    pub(super) fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    pub(super) fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), StatusReply> {
        let max_bytes = if self.description {
            MAX_DIZ_BYTES
        } else {
            MAX_UPLOAD_BYTES as u64
        };
        if self.failed
            || self.started.elapsed() > UPLOAD_TIME_LIMIT
            || offset != self.len()
            || data.len() as u64 > max_bytes - self.len()
        {
            self.failed = true;
            return Err(StatusCode::Failure.with_message(
                "Upload exceeded its size or time limit, or used non-sequential writes",
            ));
        }
        self.bytes.extend_from_slice(data);
        Ok(())
    }
}

impl OfflineFiles {
    fn upload_areas(&self) -> Result<Vec<&FileArea>, StatusReply> {
        let menu = self.menu()?;
        Ok(menu
            .file_entries(&self.caller)
            .into_iter()
            .filter_map(|entry| match entry {
                AreaEntry::Area(area)
                    if area.upload.is_some()
                        && area.barricades.is_empty()
                        && zmodem::safe_name(&area.name)
                        && !area.kind.flags.contains(&FileAreaFlag::Hidden) =>
                {
                    Some(area)
                }
                _ => None,
            })
            .collect())
    }

    pub(super) fn upload_area(&self, tag: &str) -> Result<&FileArea, StatusReply> {
        self.upload_areas()?
            .into_iter()
            .find(|area| area.name.eq_ignore_ascii_case(tag))
            .ok_or_else(|| StatusCode::PermissionDenied.into())
    }

    pub(super) fn list_uploads(&self) -> Result<Vec<File>, StatusReply> {
        Ok(self
            .upload_areas()?
            .into_iter()
            .map(|area| File::new(&area.name, dir_attributes()))
            .collect())
    }

    pub(super) fn open_upload(
        &self,
        tag: &str,
        name: &str,
        description: bool,
    ) -> Result<Upload, StatusReply> {
        let area = self.upload_area(tag)?;
        if !zmodem::safe_name(name) || self.login.menus.file_access_class(&self.caller).is_none() {
            return Err(StatusCode::PermissionDenied.into());
        }
        Ok(Upload {
            area: area.name.clone(),
            name: name.to_owned(),
            description,
            started: Instant::now(),
            bytes: Vec::new(),
            failed: false,
        })
    }

    pub(super) async fn finish_upload(&mut self, upload: Upload) -> Result<(), StatusReply> {
        let elapsed = upload.started.elapsed();
        if upload.failed || elapsed > UPLOAD_TIME_LIMIT {
            return Err(StatusCode::Failure.with_message("Incomplete file upload"));
        }
        self.refresh_caller().await?;
        let area = self.upload_area(&upload.area)?;
        if upload.description {
            return self.finish_description(upload).await;
        }
        let directory = area.upload.as_deref().ok_or(StatusCode::PermissionDenied)?;
        let staged = zmodem::stage_received_to_area(
            ReceivedFile {
                name: upload.name,
                modified: None,
                bytes: upload.bytes,
            },
            &self.login.menus.paths,
            directory,
        )
        .await
        .map_err(failed)?;
        let mut user = self.caller.clone();
        let result = self
            .login
            .menus
            .publish_upload(&self.login, &mut user, area, staged, elapsed, async || {
                Ok(None)
            })
            .await
            .map_err(failed)?;
        match result {
            UploadOutcome::Published => {
                self.caller = user;
                Ok(())
            }
            UploadOutcome::Unavailable => {
                Err(StatusCode::PermissionDenied.with_message("Upload rejected by BBS file policy"))
            }
            UploadOutcome::Quarantined => Err(StatusCode::Failure
                .with_message("Upload could not be verified and was quarantined")),
        }
    }

    async fn finish_description(&self, upload: Upload) -> Result<(), StatusReply> {
        let description = std::str::from_utf8(&upload.bytes)
            .ok()
            .and_then(clean_description)
            .ok_or_else(|| {
                StatusCode::Failure.with_message("Expected a nonempty UTF-8 description")
            })?;
        let snapshot = self.caller.clone();
        let changed = self
            .login
            .database
            .write_async(move |db| {
                let account = users::get_active(db, snapshot.id)?;
                if !same_access(&account, &snapshot) {
                    return Ok(false);
                }
                let Some(area) = files::area_by_tag(db, &upload.area)? else {
                    return Ok(false);
                };
                let Some(file) = files::find(db, area.id, &upload.name)? else {
                    return Ok(false);
                };
                files::finish_description(db, file.id, account.id, &description)
            })
            .await
            .map_err(failed)?;
        if changed {
            Ok(())
        } else {
            Err(StatusCode::PermissionDenied
                .with_message("No pending description for this account and file"))
        }
    }
}
