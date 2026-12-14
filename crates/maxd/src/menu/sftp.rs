use std::{collections::HashMap, sync::Arc};

use anyhow::Result;
use max_net::{RemoteUser, Session as NetworkSession, SessionEvent, SshMethod};
use max_session::qwk::MAX_PACKET_BYTES;
use max_store::{
    callers::CallerFlags,
    users::{self, User},
};
use russh_sftp::{
    protocol::{
        Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
        StatusCode,
    },
    server::{self, Handler, StatusReply},
};
use tokio::{
    io,
    time::{self, Instant},
};

use super::{Login, message_actions::same_access, message_browse::QwkPacket};
use crate::call::Boundary;

pub(crate) async fn run(login: Arc<Login>, mut session: NetworkSession) -> Result<()> {
    let connection = &mut session.connection;
    let Some(RemoteUser::Ssh {
        method: SshMethod::PublicKey { account, .. } | SshMethod::Password { account },
        ..
    }) = connection.info.remote_user
    else {
        anyhow::bail!("SFTP requires an authenticated BBS account");
    };
    let Some(mut call) = login.limits.begin(&login.database, account).await? else {
        anyhow::bail!("SFTP account is not available");
    };
    let (deadline, boundary) = call.boundary()?;
    if deadline <= Instant::now() {
        if call.already_expired() {
            call.expire(&login.database).await?;
        }
        anyhow::bail!("SFTP account has no time remaining");
    }
    let node = session.node.node();
    call.admit(&login.database, &connection.info, node, login.aliases)
        .await?;
    session.gate.record_success(connection.info.peer.ip());
    let (sftp_stream, mut bridge) = io::duplex(64 * 1024);
    server::run(
        sftp_stream,
        OfflineFiles {
            login: Arc::clone(&login),
            caller: call.user.clone(),
            node,
            packet: None,
            handles: HashMap::new(),
            next: 0,
        },
    )
    .await;
    let interrupted = async {
        while let Some(event) = session.events.recv().await {
            if event == SessionEvent::Kick {
                break;
            }
        }
    };
    let reached_boundary = tokio::select! {
        result = io::copy_bidirectional(&mut connection.stream, &mut bridge) => {
            if let Err(error) = result {
                tracing::debug!(%error, "SFTP connection closed");
            }
            false
        },
        () = connection.control.idle(session.idle_timeout) => false,
        _ = session.shutdown.wait() => false,
        () = interrupted => false,
        () = time::sleep_until(deadline) => true,
    };
    drop(bridge);
    if reached_boundary
        && boundary == Boundary::Subscription
        && let Err(error) = call.expire(&login.database).await
    {
        tracing::error!(%error, user = account, "could not apply expiry to SFTP caller");
    }
    call.finish(&login.database, CallerFlags::NONE).await
}

#[derive(Clone, Copy)]
enum Location {
    Root,
    Directory,
    Packet,
    Reply,
}

enum Open {
    Directory { root: bool, listed: bool },
    Download { packet: QwkPacket, prefix: usize },
    Upload { bytes: Vec<u8>, failed: bool },
}

struct OfflineFiles {
    login: Arc<Login>,
    caller: User,
    node: u16,
    packet: Option<QwkPacket>,
    handles: HashMap<SftpHandle, Open>,
    next: u64,
}

impl OfflineFiles {
    fn filename(&self, ext: &str) -> String {
        format!("{}.{ext}", self.login.menus.preferences.packet_id())
    }

    fn location(&self, path: &SftpString) -> Result<Location, StatusReply> {
        let mut parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
        let Some(dir) = parts.next() else {
            return Ok(Location::Root);
        };
        if dir != "qwk" {
            return Err(StatusCode::NoSuchFile.into());
        }
        let Some(file) = parts.next() else {
            return Ok(Location::Directory);
        };
        if parts.next().is_some() {
            return Err(StatusCode::NoSuchFile.into());
        }
        if file.eq_ignore_ascii_case(&self.filename("QWK")) {
            Ok(Location::Packet)
        } else if file.eq_ignore_ascii_case(&self.filename("REP")) {
            Ok(Location::Reply)
        } else {
            Err(StatusCode::NoSuchFile.into())
        }
    }

    async fn load_packet(&mut self) -> Result<(), StatusReply> {
        let id = self.caller.id;
        let user = self
            .login
            .database
            .read_async(move |db| users::get_active(db, id))
            .await
            .map_err(failed)?;
        if !same_access(&user, &self.caller) {
            self.packet = None;
            self.caller = user;
        }
        if self.packet.is_none() {
            let Some(menu) = self.login.menus.session(&self.caller) else {
                return Err(StatusCode::PermissionDenied.into());
            };
            self.packet = menu
                .tagged_qwk(&self.login, &self.caller)
                .await
                .map_err(failed)?;
        }
        Ok(())
    }

    fn handle(&mut self, id: u32, open: Open) -> Result<Handle, StatusReply> {
        if self.handles.len() >= 4 {
            return Err(StatusCode::Failure.with_message("Too many open offline files"));
        }
        self.next += 1;
        let handle = SftpHandle::from(self.next.to_be_bytes().to_vec());
        self.handles.insert(handle.clone(), open);
        Ok(Handle { id, handle })
    }
}

fn failed(error: impl std::fmt::Display) -> StatusReply {
    tracing::warn!(%error, "SFTP offline operation failed");
    StatusCode::Failure.into()
}

fn dir_attributes() -> FileAttributes {
    FileAttributes {
        permissions: Some(0o040_700),
        ..FileAttributes::default()
    }
}

fn file_attributes(size: usize, writable: bool) -> FileAttributes {
    FileAttributes {
        size: Some(size as u64),
        permissions: Some(if writable { 0o100_200 } else { 0o100_400 }),
        ..FileAttributes::default()
    }
}

fn success(id: u32, message: String) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: message,
        language_tag: "en-US".into(),
    }
}

#[allow(clippy::unused_async_trait_impl)]
impl Handler for OfflineFiles {
    type Error = StatusReply;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported.into()
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        let name = match self.location(&path)? {
            Location::Root => "/".into(),
            Location::Directory => "/qwk".into(),
            Location::Packet => format!("/qwk/{}", self.filename("QWK")),
            Location::Reply => format!("/qwk/{}", self.filename("REP")),
        };
        Ok(Name {
            id,
            files: vec![File::dummy(name)],
        })
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let attrs = match self.location(&path)? {
            Location::Root | Location::Directory => dir_attributes(),
            Location::Packet => {
                self.load_packet().await?;
                let packet = self.packet.as_ref().ok_or(StatusCode::NoSuchFile)?;
                file_attributes(packet.bytes.len(), false)
            }
            Location::Reply => return Err(StatusCode::NoSuchFile.into()),
        };
        Ok(Attrs { id, attrs })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        self.stat(id, path).await
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, Self::Error> {
        let root = match self.location(&path)? {
            Location::Root => true,
            Location::Directory => false,
            _ => return Err(StatusCode::NoSuchFile.into()),
        };
        self.handle(
            id,
            Open::Directory {
                root,
                listed: false,
            },
        )
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        let Some(Open::Directory { root, listed }) = self.handles.get_mut(&handle) else {
            return Err(StatusCode::Failure.into());
        };
        if *listed {
            return Err(StatusCode::Eof.into());
        }
        *listed = true;
        if *root {
            return Ok(Name {
                id,
                files: vec![File::new("qwk", dir_attributes())],
            });
        }
        self.load_packet().await?;
        let packet = self.packet.as_ref().ok_or(StatusCode::Eof)?;
        Ok(Name {
            id,
            files: vec![File::new(
                self.filename("QWK"),
                file_attributes(packet.bytes.len(), false),
            )],
        })
    }

    async fn open(
        &mut self,
        id: u32,
        path: SftpString,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let state = match self.location(&path)? {
            Location::Packet
                if flags.bits() == OpenFlags::READ.bits()
                    && !self
                        .handles
                        .values()
                        .any(|value| matches!(value, Open::Download { .. })) =>
            {
                self.load_packet().await?;
                let packet = self.packet.take().ok_or(StatusCode::NoSuchFile)?;
                Open::Download { packet, prefix: 0 }
            }
            Location::Reply
                if flags.contains(OpenFlags::WRITE | OpenFlags::CREATE)
                    && !flags.intersects(OpenFlags::READ | OpenFlags::APPEND)
                    && !self
                        .handles
                        .values()
                        .any(|value| matches!(value, Open::Upload { .. })) =>
            {
                Open::Upload {
                    bytes: Vec::new(),
                    failed: false,
                }
            }
            _ => return Err(StatusCode::PermissionDenied.into()),
        };
        self.handle(id, state)
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, Self::Error> {
        let attrs = match self.handles.get(&handle).ok_or(StatusCode::Failure)? {
            Open::Directory { .. } => dir_attributes(),
            Open::Download { packet, .. } => file_attributes(packet.bytes.len(), false),
            Open::Upload { bytes, .. } => file_attributes(bytes.len(), true),
        };
        Ok(Attrs { id, attrs })
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let Some(Open::Download { packet, prefix }) = self.handles.get_mut(&handle) else {
            return Err(StatusCode::PermissionDenied.into());
        };
        let start = usize::try_from(offset).map_err(|_| StatusCode::Eof)?;
        if start >= packet.bytes.len() {
            return Err(StatusCode::Eof.into());
        }
        let end = (start + len.min(64 * 1024) as usize).min(packet.bytes.len());
        if start <= *prefix {
            *prefix = (*prefix).max(end);
        }
        Ok(Data {
            id,
            data: packet.bytes[start..end].to_vec(),
        })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let Some(Open::Upload { bytes, failed }) = self.handles.get_mut(&handle) else {
            return Err(StatusCode::PermissionDenied.into());
        };
        if *failed || offset != bytes.len() as u64 || data.len() > MAX_PACKET_BYTES - bytes.len() {
            *failed = true;
            return Err(
                StatusCode::Failure.with_message("REP writes must be sequential and at most 8 MiB")
            );
        }
        bytes.extend(data);
        Ok(success(id, String::new()))
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        match self.handles.remove(&handle).ok_or(StatusCode::Failure)? {
            Open::Download { packet, prefix } if prefix == packet.bytes.len() => {
                packet
                    .delivered(&self.login.database)
                    .await
                    .map_err(failed)?;
                self.packet = None;
            }
            Open::Upload {
                bytes,
                failed: false,
            } => {
                let Some(mut menu) = self.login.menus.session(&self.caller) else {
                    return Err(StatusCode::PermissionDenied.into());
                };
                menu.node = self.node;
                let reply = menu
                    .import_rep(
                        &self.login.database,
                        &self.caller,
                        self.login.aliases,
                        bytes,
                    )
                    .await
                    .map_err(failed)?;
                let Some(report) = reply else {
                    return Err(StatusCode::Failure.with_message("Invalid REP packet"));
                };
                self.packet = None;
                let message = format!(
                    "Offline replies: {} posted, {} rejected",
                    report.posted, report.rejected
                );
                if report.rejected != 0 {
                    return Err(StatusCode::Failure.with_message(message));
                }
                return Ok(success(id, message));
            }
            Open::Upload { .. } => {
                return Err(StatusCode::Failure.with_message("Incomplete REP upload"));
            }
            _ => {}
        }
        Ok(success(id, String::new()))
    }
}
