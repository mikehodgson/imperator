use imp_config::{AreaEntry, FileArea, FileAreaFlag};
use imp_store::files::{self, EntryData};
use imp_xfer::zmodem::safe_name;
use russh_sftp::{
    protocol::{File, StatusCode},
    server::StatusReply,
};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncSeekExt, SeekFrom},
};

use super::{OfflineFiles, dir_attributes, failed, file_attributes};
use crate::menu::{
    access_context,
    file_desk::{AvailableFile, entry_allowed},
};

pub(super) struct Download {
    file: AvailableFile,
    source: fs::File,
    prefix: u64,
}

impl Download {
    pub(super) const fn size(&self) -> u64 {
        self.file.size
    }

    pub(super) async fn read(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, StatusReply> {
        if offset >= self.size() {
            return Err(StatusCode::Eof.into());
        }
        if offset > self.prefix {
            return Err(
                StatusCode::Failure.with_message("Read from the start before seeking forward")
            );
        }
        let len = self
            .size()
            .saturating_sub(offset)
            .min(u64::from(len.min(64 * 1024)));
        let mut data = vec![0; usize::try_from(len).map_err(failed)?];
        self.source
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(failed)?;
        self.source.read_exact(&mut data).await.map_err(failed)?;
        self.prefix = self.prefix.max(offset + len);
        Ok(data)
    }

    pub(super) fn finish(self) -> Option<AvailableFile> {
        (self.prefix == self.file.size).then_some(self.file)
    }
}

pub(super) enum Entry<'a> {
    Directory(&'a [AreaEntry<FileArea>]),
    Area(&'a FileArea),
    File(&'a FileArea, &'a str),
}

pub(super) fn components(path: &str) -> Result<Vec<&str>, StatusReply> {
    if path.len() > 4096 {
        return Err(StatusCode::PermissionDenied.into());
    }
    let parts: Vec<_> = path
        .split('/')
        .filter(|part| !matches!(*part, "" | "."))
        .collect();
    if parts.iter().any(|part| !safe_name(part)) {
        return Err(StatusCode::PermissionDenied.into());
    }
    Ok(parts)
}

fn reserved(name: &str) -> bool {
    ["qwk", "upload"]
        .iter()
        .any(|dir| name.eq_ignore_ascii_case(dir))
}

fn label(entry: &AreaEntry<FileArea>) -> &str {
    match entry {
        AreaEntry::Division(group) => &group.name,
        AreaEntry::Area(area) => area.name.rsplit('.').next().unwrap_or(&area.name),
    }
}

impl OfflineFiles {
    fn browseable(&self, entry: &AreaEntry<FileArea>, root: bool) -> bool {
        let name = label(entry);
        safe_name(name)
            && !(root && reserved(name))
            && !matches!(entry, AreaEntry::Area(area) if area.kind.flags.contains(&FileAreaFlag::Hidden))
            && entry_allowed(
                &self.login.menus.access,
                &access_context(&self.caller),
                entry,
            )
    }

    pub(super) fn catalogue<'a>(
        &'a self,
        path: &'a str,
    ) -> Result<(String, Entry<'a>), StatusReply> {
        let parts = components(path)?;
        let mut canonical = String::new();
        let mut entries = self.login.menus.file_areas.as_slice();
        for (index, name) in parts.iter().enumerate() {
            let Some(entry) = entries
                .iter()
                .find(|entry| label(entry).eq_ignore_ascii_case(name))
            else {
                return Err(StatusCode::NoSuchFile.into());
            };
            if !self.browseable(entry, index == 0) {
                return Err(StatusCode::PermissionDenied.into());
            }
            canonical.push('/');
            canonical.push_str(label(entry));
            match entry {
                AreaEntry::Division(group) => entries = &group.children,
                AreaEntry::Area(area) => {
                    return Ok(match parts[index + 1..] {
                        [] => (canonical, Entry::Area(area)),
                        [file] => (format!("{canonical}/{file}"), Entry::File(area, file)),
                        _ => return Err(StatusCode::NoSuchFile.into()),
                    });
                }
            }
        }
        if canonical.is_empty() {
            canonical.push('/');
        }
        Ok((canonical, Entry::Directory(entries)))
    }

    pub(super) async fn list_catalogue(&self, path: &str) -> Result<Vec<File>, StatusReply> {
        match self.catalogue(path)?.1 {
            Entry::Directory(entries) => {
                let mut files = Vec::new();
                if path == "/" {
                    files.push(File::new("qwk", dir_attributes()));
                    files.push(File::new("upload", dir_attributes()));
                }
                files.extend(
                    entries
                        .iter()
                        .filter(|entry| self.browseable(entry, path == "/"))
                        .map(|entry| File::new(label(entry), dir_attributes())),
                );
                Ok(files)
            }
            Entry::Area(area) => {
                let tag = area.name.clone();
                let listing = self
                    .login
                    .database
                    .read_async(move |db| {
                        let Some(area) = files::area_by_tag(db, &tag)? else {
                            return Ok(Vec::new());
                        };
                        files::listing(db, area.id)
                    })
                    .await
                    .map_err(failed)?;
                let menu = self.menu()?;
                Ok(listing
                    .into_iter()
                    .filter_map(|entry| match entry.data {
                        EntryData::File(file)
                            if safe_name(&file.name)
                                && menu.file_downloadable(&self.caller, &file) =>
                        {
                            Some(File::new(
                                file.name,
                                file_attributes(file.size.unwrap_or_default(), false),
                            ))
                        }
                        _ => None,
                    })
                    .collect())
            }
            Entry::File(..) => Err(StatusCode::NoSuchFile.into()),
        }
    }

    pub(super) async fn lookup_file(
        &self,
        area: &FileArea,
        name: &str,
    ) -> Result<AvailableFile, StatusReply> {
        let file = self
            .menu()?
            .available_file(&self.login.database, &self.caller, area, name)
            .await
            .map_err(failed)?
            .ok_or(StatusCode::NoSuchFile)?;
        if !safe_name(&file.name) {
            return Err(StatusCode::PermissionDenied.into());
        }
        Ok(file)
    }

    pub(super) async fn open_catalogue(&self, path: &str) -> Result<Download, StatusReply> {
        let Entry::File(area, name) = self.catalogue(path)?.1 else {
            return Err(StatusCode::PermissionDenied.into());
        };
        let file = self.lookup_file(area, name).await?;
        if !self
            .menu()?
            .allow_downloads(&self.caller, std::slice::from_ref(&file))
        {
            return Err(StatusCode::PermissionDenied.with_message("Download limit reached"));
        }
        let source = fs::File::open(&file.path).await.map_err(failed)?;
        Ok(Download {
            file,
            source,
            prefix: 0,
        })
    }
}
