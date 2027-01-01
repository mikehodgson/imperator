use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use anyhow::Result;
use imp_net::{RemoteUser, Session as NetworkSession, SessionEvent, SshFileRequest, SshMethod};
use imp_session::qwk::MAX_PACKET_BYTES;
use imp_store::{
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
    io::{self, AsyncWriteExt, DuplexStream},
    sync::oneshot,
    time::{self, Instant},
};

mod catalogue;
mod scp;
mod upload;

use self::catalogue::{Download, Entry, components};
use self::upload::Upload;
use super::{
    Login, Session, file_desk::AvailableFile, message_actions::same_access,
    message_browse::QwkPacket,
};
use crate::call::Boundary;

pub(crate) async fn run(
    login: Arc<Login>,
    mut session: NetworkSession,
    event: Option<Instant>,
) -> Result<()> {
    let mut session_log = crate::journal::SessionLog::new(
        login.journal.clone(),
        session.node.node(),
        session.connection.info.transport,
        session.connection.info.peer.ip(),
    );
    let connection = &mut session.connection;
    let request = connection
        .info
        .ssh_file
        .take()
        .ok_or_else(|| anyhow::anyhow!("missing SSH file request"))?;
    let Some(RemoteUser::Ssh {
        method: SshMethod::PublicKey { account, .. } | SshMethod::Password { account },
        ..
    }) = connection.info.remote_user
    else {
        anyhow::bail!("SSH file access requires an authenticated BBS account");
    };
    let Some(mut call) = login.limits.begin(&login.database, account, event).await? else {
        anyhow::bail!("SSH file account is not available");
    };
    let (deadline, boundary) = call.boundary()?;
    if deadline <= Instant::now() {
        if call.already_expired() {
            call.expire(&login.database).await?;
        }
        anyhow::bail!("SSH file account has no time remaining");
    }
    let node = session.node.node();
    call.admit(&login.database, &connection.info, node, login.aliases)
        .await?;
    session_log.login(call.display_name(login.aliases));
    let _presence = login.chat.join(
        node,
        &call.user,
        login.aliases,
        crate::chat::Activity::Transfer,
        deadline,
    );
    let (stream, mut bridge) = io::duplex(64 * 1024);
    let (done_tx, done) = oneshot::channel();
    let mut files = OfflineFiles {
        login: Arc::clone(&login),
        caller: call.user.clone(),
        node,
        activity: call.activity(),
        done: Some(done_tx),
        protocol: "sftp",
        packet: None,
        handles: HashMap::new(),
        next: 0,
    };
    if request == SshFileRequest::Sftp {
        server::run(stream, files).await;
    } else {
        files.protocol = "scp";
        let control = connection.control.clone();
        tokio::spawn(async move { scp::run(stream, files, request, control).await });
    }
    let (ending, reached_boundary) = transfer_end(&mut session, &mut bridge, deadline).await;
    session_log.ending = ending;
    drop(bridge);
    if let Ok(Some(file)) = done.await {
        // An SFTP client can disconnect without sending CLOSE after reading the whole file.
        if let Err(error) = record_download(&login, &mut call.user, &file, "sftp").await {
            tracing::warn!(%error, user = account, "could not account for completed SFTP download");
        }
    }
    let stats = login
        .database
        .read_async(move |db| Ok(users::get(db, account)?.map(|user| user.stats)))
        .await;
    if let Ok(Some(stats)) = &stats {
        call.user.stats = stats.clone();
    }
    if reached_boundary
        && boundary == Boundary::Subscription
        && let Err(error) = call.expire(&login.database).await
    {
        tracing::error!(%error, user = account, "could not apply expiry to SSH file caller");
    }
    call.finish(&login.database, CallerFlags::NONE).await?;
    stats?;
    Ok(())
}

/// Relays the transfer until it ends, returning why and whether the call's
/// time boundary was reached.
async fn transfer_end(
    session: &mut NetworkSession,
    bridge: &mut DuplexStream,
    deadline: Instant,
) -> (&'static str, bool) {
    let connection = &mut session.connection;
    let interrupted = async {
        while let Some(event) = session.events.recv().await {
            if event == SessionEvent::Kick {
                break;
            }
        }
    };
    tokio::select! {
        result = relay(&mut connection.stream, bridge) => {
            if let Err(error) = result {
                tracing::debug!(%error, "SSH file connection closed");
                return ("connection lost", false);
            }
            ("file session closed", false)
        },
        () = connection.control.idle(session.idle_timeout) => ("idle timeout", false),
        _ = session.shutdown.wait() => ("system shutdown", false),
        () = interrupted => ("disconnected by the SysOp", false),
        () = time::sleep_until(deadline) => ("time limit reached", true),
    }
}

async fn relay(connection: &mut DuplexStream, bridge: &mut DuplexStream) -> io::Result<()> {
    let (mut peer_in, mut peer_out) = io::split(connection);
    let (mut handler_in, mut handler_out) = io::split(bridge);
    let incoming = async {
        io::copy(&mut peer_in, &mut handler_out).await?;
        handler_out.shutdown().await
    };
    let outgoing = io::copy(&mut handler_in, &mut peer_out);
    tokio::pin!(outgoing);
    // Keep the SSH channel open until caller accounting is saved, even after the protocol ends.
    tokio::select! {
        result = &mut outgoing => result.map(|_| ()),
        result = incoming => {
            result?;
            outgoing.await.map(|_| ())
        }
    }
}

enum Location<'a> {
    Catalogue(&'a str),
    UploadRoot,
    UploadArea(&'a str),
    UploadFile {
        area: &'a str,
        name: &'a str,
        description: bool,
    },
    QwkDirectory,
    Packet,
    Reply,
}

enum Open {
    Directory(VecDeque<File>),
    Download { packet: QwkPacket, prefix: usize },
    Catalogue(Download),
    FileUpload(Upload),
    Upload { bytes: Vec<u8>, failed: bool },
}

struct OfflineFiles {
    login: Arc<Login>,
    caller: User,
    node: u16,
    activity: Arc<crate::call::CallActivity>,
    done: Option<oneshot::Sender<Option<AvailableFile>>>,
    protocol: &'static str,
    packet: Option<QwkPacket>,
    handles: HashMap<SftpHandle, Open>,
    next: u64,
}

impl Drop for OfflineFiles {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            let file = if self.protocol == "sftp" {
                self.handles.drain().find_map(|(_, open)| match open {
                    Open::Catalogue(download) if download.size() != 0 => download.finish(),
                    _ => None,
                })
            } else {
                None
            };
            let _ = done.send(file);
        }
    }
}

impl OfflineFiles {
    fn filename(&self, ext: &str) -> String {
        format!("{}.{ext}", self.login.menus.preferences.packet_id())
    }

    fn location<'a>(&self, path: &'a SftpString) -> Result<Location<'a>, StatusReply> {
        let path = path.as_str();
        let parts = components(path)?;
        if let [root, rest @ ..] = parts.as_slice()
            && root.eq_ignore_ascii_case("upload")
        {
            return match rest {
                [] => Ok(Location::UploadRoot),
                [area] => Ok(Location::UploadArea(area)),
                [area, name] => Ok(Location::UploadFile {
                    area,
                    name,
                    description: false,
                }),
                [area, "descriptions", name] => Ok(Location::UploadFile {
                    area,
                    name,
                    description: true,
                }),
                _ => Err(StatusCode::NoSuchFile.into()),
            };
        }
        let mut parts = parts.into_iter();
        if !parts
            .next()
            .is_some_and(|dir| dir.eq_ignore_ascii_case("qwk"))
        {
            return Ok(Location::Catalogue(path));
        }
        let Some(file) = parts.next() else {
            return Ok(Location::QwkDirectory);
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

    fn menu(&self) -> Result<Session<'_>, StatusReply> {
        let mut menu = self
            .login
            .menus
            .session(&self.caller)
            .ok_or(StatusCode::PermissionDenied)?;
        menu.set_node(self.node);
        menu.set_call_activity(Arc::clone(&self.activity));
        Ok(menu)
    }

    async fn refresh_caller(&mut self) -> Result<(), StatusReply> {
        let id = self.caller.id;
        let user = self
            .login
            .database
            .read_async(move |db| users::get_active(db, id))
            .await
            .map_err(failed)?;
        if !same_access(&user, &self.caller) {
            self.packet = None;
        }
        self.caller = user;
        Ok(())
    }

    async fn load_packet(&mut self) -> Result<(), StatusReply> {
        if self.packet.is_none() {
            let packet = self
                .menu()?
                .tagged_qwk(&self.login, &self.caller)
                .await
                .map_err(failed)?;
            self.packet = packet;
        }
        Ok(())
    }

    fn check_handles(&self) -> Result<(), StatusReply> {
        if self.handles.len() >= 4 {
            return Err(StatusCode::Failure.with_message("Too many open handles"));
        }
        Ok(())
    }

    fn handle(&mut self, id: u32, open: Open) -> Handle {
        self.next += 1;
        let handle = SftpHandle::from(self.next.to_be_bytes().to_vec());
        self.handles.insert(handle.clone(), open);
        Handle { id, handle }
    }
}

fn failed(error: impl std::fmt::Display) -> StatusReply {
    tracing::warn!(%error, "SSH file operation failed");
    StatusCode::Failure.into()
}

fn dir_attributes() -> FileAttributes {
    FileAttributes {
        permissions: Some(0o040_700),
        ..FileAttributes::default()
    }
}

fn file_attributes(size: u64, writable: bool) -> FileAttributes {
    FileAttributes {
        size: Some(size),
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
        self.refresh_caller().await?;
        let name = match self.location(&path)? {
            Location::Catalogue(path) => self.catalogue(path)?.0,
            Location::UploadRoot => "/upload".into(),
            Location::UploadArea(area) => format!("/upload/{}", self.upload_area(area)?.name),
            Location::UploadFile {
                area,
                name,
                description,
            } => {
                let prefix = if description { "descriptions/" } else { "" };
                format!("/upload/{}/{prefix}{name}", self.upload_area(area)?.name)
            }
            Location::QwkDirectory => "/qwk".into(),
            Location::Packet => format!("/qwk/{}", self.filename("QWK")),
            Location::Reply => format!("/qwk/{}", self.filename("REP")),
        };
        Ok(Name {
            id,
            files: vec![File::dummy(name)],
        })
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        self.refresh_caller().await?;
        let attrs = match self.location(&path)? {
            Location::Catalogue(path) => match self.catalogue(path)?.1 {
                Entry::Directory(_) | Entry::Area(_) => dir_attributes(),
                Entry::File(area, name) => {
                    file_attributes(self.lookup_file(area, name).await?.size, false)
                }
            },
            Location::UploadRoot | Location::QwkDirectory => dir_attributes(),
            Location::UploadArea(area) => {
                self.upload_area(area)?;
                dir_attributes()
            }
            Location::Packet => {
                self.load_packet().await?;
                let packet = self.packet.as_ref().ok_or(StatusCode::NoSuchFile)?;
                file_attributes(packet.bytes.len() as u64, false)
            }
            Location::Reply | Location::UploadFile { .. } => {
                return Err(StatusCode::NoSuchFile.into());
            }
        };
        Ok(Attrs { id, attrs })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        self.stat(id, path).await
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, Self::Error> {
        self.check_handles()?;
        self.refresh_caller().await?;
        let entries = match self.location(&path)? {
            Location::Catalogue(path) => self.list_catalogue(&self.catalogue(path)?.0).await?,
            Location::UploadRoot => self.list_uploads()?,
            Location::UploadArea(area) => {
                self.upload_area(area)?;
                Vec::new()
            }
            Location::QwkDirectory => {
                self.load_packet().await?;
                self.packet
                    .as_ref()
                    .map(|packet| {
                        File::new(
                            self.filename("QWK"),
                            file_attributes(packet.bytes.len() as u64, false),
                        )
                    })
                    .into_iter()
                    .collect()
            }
            _ => return Err(StatusCode::NoSuchFile.into()),
        };
        Ok(self.handle(id, Open::Directory(entries.into())))
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        let Some(Open::Directory(entries)) = self.handles.get_mut(&handle) else {
            return Err(StatusCode::Failure.into());
        };
        if entries.is_empty() {
            return Err(StatusCode::Eof.into());
        }
        Ok(Name {
            id,
            files: entries.drain(..entries.len().min(128)).collect(),
        })
    }

    async fn open(
        &mut self,
        id: u32,
        path: SftpString,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        self.check_handles()?;
        self.refresh_caller().await?;
        let state = match self.location(&path)? {
            Location::Catalogue(path) if flags.bits() == OpenFlags::READ.bits() => {
                if self
                    .handles
                    .values()
                    .any(|value| matches!(value, Open::Catalogue(_)))
                {
                    return Err(StatusCode::Failure
                        .with_message("Close the active catalogue download first"));
                }
                Open::Catalogue(self.open_catalogue(path).await?)
            }
            Location::UploadFile {
                area,
                name,
                description,
            } if flags.contains(OpenFlags::WRITE | OpenFlags::CREATE)
                && !flags.intersects(OpenFlags::READ | OpenFlags::APPEND)
                && !self
                    .handles
                    .values()
                    .any(|value| matches!(value, Open::FileUpload(_))) =>
            {
                Open::FileUpload(self.open_upload(area, name, description)?)
            }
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
        Ok(self.handle(id, state))
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, Self::Error> {
        let attrs = match self.handles.get(&handle).ok_or(StatusCode::Failure)? {
            Open::Directory(_) => dir_attributes(),
            Open::Catalogue(file) => file_attributes(file.size(), false),
            Open::FileUpload(upload) => file_attributes(upload.len(), true),
            Open::Download { packet, .. } => file_attributes(packet.bytes.len() as u64, false),
            Open::Upload { bytes, .. } => file_attributes(bytes.len() as u64, true),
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
        let data = match self.handles.get_mut(&handle) {
            Some(Open::Catalogue(download)) => download.read(offset, len).await?,
            Some(Open::Download { packet, prefix }) => {
                let start = usize::try_from(offset).map_err(|_| StatusCode::Eof)?;
                if start >= packet.bytes.len() {
                    return Err(StatusCode::Eof.into());
                }
                let end = (start + len.min(64 * 1024) as usize).min(packet.bytes.len());
                if start <= *prefix {
                    *prefix = (*prefix).max(end);
                }
                packet.bytes[start..end].to_vec()
            }
            _ => return Err(StatusCode::PermissionDenied.into()),
        };
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        match self.handles.get_mut(&handle) {
            Some(Open::FileUpload(upload)) => upload.write(offset, &data)?,
            Some(Open::Upload { bytes, failed }) => {
                if *failed
                    || offset != bytes.len() as u64
                    || data.len() > MAX_PACKET_BYTES - bytes.len()
                {
                    *failed = true;
                    return Err(StatusCode::Failure
                        .with_message("REP writes must be sequential and at most 8 MiB"));
                }
                bytes.extend(data);
            }
            _ => return Err(StatusCode::PermissionDenied.into()),
        }
        Ok(success(id, String::new()))
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        match self.handles.remove(&handle).ok_or(StatusCode::Failure)? {
            Open::FileUpload(upload) => self.finish_upload(upload).await?,
            Open::Catalogue(download) => {
                if let Some(file) = download.finish() {
                    record_download(&self.login, &mut self.caller, &file, self.protocol)
                        .await
                        .map_err(failed)?;
                }
            }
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

async fn record_download(
    login: &Login,
    user: &mut User,
    file: &AvailableFile,
    protocol: &str,
) -> Result<()> {
    let mut menu = login
        .menus
        .session(user)
        .ok_or_else(|| anyhow::anyhow!("missing file menu"))?;
    menu.record_downloads(login, user, std::slice::from_ref(file), protocol)
        .await
}
