use std::{
    collections::VecDeque,
    fs, io,
    io::Read as _,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use max_config::squish::SquishConfig;
use max_core::ftn_address::FtnAddress;
use max_paths::SysPath;
use sha2::{Digest as _, Sha256};

use crate::bso::{self, AfterSend, Destination, Flavour};

use super::{Error, FileId, MAX_FILE};

const MAX_FLOW_BYTES: u64 = 1024 * 1024;
const MAX_QUEUE_FILES: usize = 1024;

pub(super) struct Item {
    pub(super) path: PathBuf,
    pub(super) id: FileId,
    mtime: SystemTime,
    action: AfterSend,
    flow: Option<(PathBuf, Vec<u8>)>,
}

impl Item {
    pub(super) fn check_file(&self, metadata: &fs::Metadata) -> Result<(), Error> {
        if !metadata.is_file()
            || metadata.len() != self.id.size
            || metadata.modified()? != self.mtime
        {
            return Err(Error::Spool(self.path.clone(), "file changed while queued"));
        }
        Ok(())
    }
}

pub(super) struct Queue {
    pub(super) items: VecDeque<Item>,
    busy: bso::Busy,
}

impl Queue {
    pub(super) fn open(
        paths: &SysPath,
        config: &SquishConfig,
        address: &FtnAddress,
        pickup: bool,
    ) -> Result<Self, Error> {
        let (base, zone) = config.outbound_for(address.zone).ok_or(Error::Config(
            "configure a BSO Outbound in the Squish config",
        ))?;
        let destination = Destination::new(paths, &base.path, zone, address)?;
        let mut queue = Self {
            items: VecDeque::new(),
            busy: destination.lock()?,
        };
        for flavour in [
            Flavour::Immediate,
            Flavour::Crash,
            Flavour::Direct,
            Flavour::Normal,
            Flavour::Hold,
        ] {
            if flavour == Flavour::Hold && !pickup {
                continue;
            }
            let packet = destination.packet(flavour)?;
            if let Some(item) = load(packet, AfterSend::Delete, None)? {
                queue.items.push_back(item);
            }
            let flow = destination.flow(flavour)?;
            let Some(bytes) = Self::read_flow(&flow)? else {
                continue;
            };
            for line in bytes.split_inclusive(|&byte| byte == b'\n') {
                let text = std::str::from_utf8(line)
                    .map_err(|_| Error::Spool(flow.clone(), "flow paths must be UTF-8"))?;
                for entry in bso::parse_flow(text)? {
                    let path = paths.resolve(&entry.path)?;
                    match load(path, entry.after_send, Some((flow.clone(), line.to_vec())))? {
                        Some(item) => {
                            if queue.items.len() == MAX_QUEUE_FILES {
                                return Err(Error::Spool(
                                    flow,
                                    "outbound queue exceeds the file limit",
                                ));
                            }
                            queue.items.push_back(item);
                        }
                        None => {
                            tracing::warn!(path = %entry.path, "binkp flow target is missing; retained");
                        }
                    }
                }
            }
        }
        Ok(queue)
    }

    pub(super) fn acknowledge(self, item: Item) -> Result<Self, Error> {
        if item.action != AfterSend::Keep {
            item.check_file(&fs::metadata(&item.path)?)?;
        }
        if let Some((flow, line)) = item.flow {
            let bytes = Self::read_flow(&flow)?
                .ok_or_else(|| Error::Spool(flow.clone(), "acknowledged flow disappeared"))?;
            let mut rows = bytes.split_inclusive(|&byte| byte == b'\n');
            let mut remaining = Vec::with_capacity(bytes.len());
            for row in rows.by_ref() {
                if row == line {
                    break;
                }
                remaining.extend_from_slice(row);
            }
            if remaining.len() == bytes.len() {
                return Err(Error::Spool(flow, "acknowledged entry disappeared"));
            }
            remaining.extend(rows.flatten());
            if remaining.is_empty() {
                fs::remove_file(&flow)?;
            } else {
                bso::Busy::replace_queue(&flow, &remaining)?;
            }
        }
        match item.action {
            AfterSend::Keep => {}
            AfterSend::Delete => fs::remove_file(item.path)?,
            AfterSend::Truncate => fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(item.path)
                .map(|_| ())?,
        }
        Ok(self)
    }

    fn read_flow(path: &Path) -> Result<Option<Vec<u8>>, Error> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if !file.metadata()?.is_file() {
            return Err(Error::Spool(path.to_owned(), "flow must be a regular file"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_FLOW_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_FLOW_BYTES {
            return Err(Error::Spool(path.to_owned(), "flow exceeds the size limit"));
        }
        Ok(Some(bytes))
    }

    pub(super) fn release(self) -> Result<(), Error> {
        Ok(self.busy.release()?)
    }
}

fn load(
    path: PathBuf,
    action: AfterSend,
    flow: Option<(PathBuf, Vec<u8>)>,
) -> Result<Option<Item>, Error> {
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() || metadata.len() > MAX_FILE {
        return Err(Error::Spool(
            path,
            "not a regular file within the binkp size limit",
        ));
    }
    let mtime = metadata.modified()?;
    let stamp = mtime
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Spool(path.clone(), "mtime is before the Unix epoch"))?;
    let name = if flow.is_some() {
        path.file_name()
            .and_then(|name| name.to_str())
            .filter(|name| super::valid_name(name))
            .ok_or_else(|| Error::Spool(path.clone(), "not a portable binkp filename"))?
            .to_owned()
    } else {
        let mut hash = Sha256::new();
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update(stamp.as_nanos().to_be_bytes());
        hash.update(metadata.len().to_be_bytes());
        format!("{}.pkt", hex::encode(&hash.finalize()[..4]))
    };
    Ok(Some(Item {
        path,
        action,
        flow,
        mtime,
        id: FileId {
            name: super::encode_name(&name),
            size: metadata.len(),
            stamp: stamp.as_secs(),
        },
    }))
}

pub(super) async fn staging(dir: PathBuf) -> Result<(tempfile::TempPath, tokio::fs::File), Error> {
    let (file, name) = tokio::task::spawn_blocking(move || {
        fs::create_dir_all(&dir)?;
        tempfile::Builder::new()
            .prefix(".binkp-")
            .suffix(".part")
            .tempfile_in(dir)
            .map(tempfile::NamedTempFile::into_parts)
    })
    .await??;
    Ok((name, tokio::fs::File::from_std(file)))
}

pub(super) async fn publish(
    staged: tempfile::TempPath,
    target: PathBuf,
    size: u64,
) -> Result<bool, Error> {
    tokio::task::spawn_blocking(move || match staged.persist_noclobber(&target) {
        Ok(()) => {
            #[cfg(unix)]
            if let Some(parent) = target.parent() {
                fs::File::open(parent)?.sync_all()?;
            }
            Ok(true)
        }
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            same_content(&error.path, &target, size)
        }
        Err(error) => Err(error.error.into()),
    })
    .await?
}

fn same_content(staged: &Path, target: &Path, size: u64) -> Result<bool, Error> {
    let metadata = fs::symlink_metadata(target)?;
    if !metadata.is_file() || metadata.len() != size {
        return Ok(false);
    }
    let (mut left, mut right) = (fs::File::open(staged)?, fs::File::open(target)?);
    let (mut a, mut b) = ([0; 8192], [0; 8192]);
    let mut remaining = size;
    while remaining > 0 {
        let count =
            usize::try_from(remaining.min(8192)).map_err(|_| Error::Protocol("invalid length"))?;
        left.read_exact(&mut a[..count])?;
        right.read_exact(&mut b[..count])?;
        if a[..count] != b[..count] {
            return Ok(false);
        }
        remaining -= count as u64;
    }
    Ok(true)
}
