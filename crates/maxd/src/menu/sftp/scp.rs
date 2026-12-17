use anyhow::{Context as _, Result, bail, ensure};
use max_net::{Control, SshFileRequest};
use max_session::qwk::MAX_PACKET_BYTES;
use max_xfer::zmodem::safe_name;
use russh_sftp::{
    protocol::{FileAttributes, OpenFlags},
    server::{Handler, StatusReply},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};

use super::{Location, OfflineFiles, components};
use crate::menu::file_desk::{MAX_DIZ_BYTES, MAX_UPLOAD_BYTES};

const CHUNK: u32 = 32 * 1024;
const MAX_HEADER: u64 = 288;

pub(super) async fn run(
    stream: DuplexStream,
    mut files: OfflineFiles,
    request: SshFileRequest,
    control: Control,
) {
    let mut stream = BufReader::new(stream);
    let result = match request {
        SshFileRequest::ScpDownload(path) => send(&mut stream, &mut files, path).await,
        SshFileRequest::ScpUpload { path, directory } => {
            receive(&mut stream, &mut files, path, directory).await
        }
        SshFileRequest::Sftp => Err(anyhow::anyhow!("unexpected file protocol")),
    };
    match result {
        Ok(()) => control.set_exit_status(0),
        Err(error) => {
            tracing::debug!(%error, "legacy SCP transfer ended");
            let _ = stream
                .write_all(format!("\x01Imperator: {error}\n").as_bytes())
                .await;
        }
    }
}

fn rejected(reply: StatusReply) -> anyhow::Error {
    anyhow::anyhow!(
        "{}",
        reply
            .error_message
            .unwrap_or_else(|| format!("{:?}", reply.status_code))
    )
}

async fn acknowledgement(stream: &mut BufReader<DuplexStream>) -> Result<()> {
    ensure!(
        stream.read_u8().await? == 0,
        "SCP transfer not acknowledged"
    );
    Ok(())
}

async fn send(
    stream: &mut BufReader<DuplexStream>,
    files: &mut OfflineFiles,
    path: String,
) -> Result<()> {
    acknowledgement(stream).await?;
    let parts = components(&path).map_err(rejected)?;
    let name = parts
        .last()
        .context("expected a virtual filename")?
        .to_string();
    let handle = files
        .open(0, path, OpenFlags::READ, FileAttributes::default())
        .await
        .map_err(rejected)?
        .handle;
    let size = files
        .fstat(0, handle.clone())
        .await
        .map_err(rejected)?
        .attrs
        .size
        .context("expected file size")?;
    stream
        .write_all(format!("C0400 {size} {name}\n").as_bytes())
        .await?;
    acknowledgement(stream).await?;
    let mut offset = 0;
    while offset < size {
        let data = files
            .read(0, handle.clone(), offset, CHUNK)
            .await
            .map_err(rejected)?
            .data;
        stream.write_all(&data).await?;
        offset += data.len() as u64;
    }
    stream.write_all(&[0]).await?;
    acknowledgement(stream).await?;
    files.close(0, handle).await.map_err(rejected)?;
    Ok(())
}

async fn receive(
    stream: &mut BufReader<DuplexStream>,
    files: &mut OfflineFiles,
    path: String,
    require_directory: bool,
) -> Result<()> {
    files.refresh_caller().await.map_err(rejected)?;
    let (directory, max_size) = match files.location(&path).map_err(rejected)? {
        Location::UploadArea(area) => {
            files.upload_area(area).map_err(rejected)?;
            (true, MAX_UPLOAD_BYTES as u64)
        }
        Location::UploadFile {
            area, description, ..
        } => {
            files.upload_area(area).map_err(rejected)?;
            (
                false,
                if description {
                    MAX_DIZ_BYTES
                } else {
                    MAX_UPLOAD_BYTES as u64
                },
            )
        }
        Location::QwkDirectory => (true, MAX_PACKET_BYTES as u64),
        Location::Reply => (false, MAX_PACKET_BYTES as u64),
        _ => bail!("not a writable virtual path"),
    };
    ensure!(
        !require_directory || directory,
        "expected an upload directory"
    );
    stream.write_all(&[0]).await?;
    let mut header = Vec::new();
    let mut buffer = vec![0; CHUNK as usize];
    let mut received = false;
    loop {
        header.clear();
        if (&mut *stream)
            .take(MAX_HEADER)
            .read_until(b'\n', &mut header)
            .await?
            == 0
        {
            ensure!(received, "no SCP file received");
            return Ok(());
        }
        ensure!(directory || !received, "expected exactly one SCP file");
        let (name, size) = file_header(&header)?;
        ensure!(size <= max_size, "SCP file exceeds the upload size limit");
        let destination = if directory {
            format!("{}/{name}", path.trim_end_matches('/'))
        } else {
            path.clone()
        };
        let flags = OpenFlags::WRITE | OpenFlags::CREATE;
        let handle = files
            .open(0, destination, flags, FileAttributes::default())
            .await
            .map_err(rejected)?
            .handle;
        stream.write_all(&[0]).await?;
        let mut offset = 0;
        while offset < size {
            let count = usize::try_from((size - offset).min(u64::from(CHUNK)))?;
            let bytes = &mut buffer[..count];
            stream.read_exact(bytes).await?;
            files
                .write(0, handle.clone(), offset, bytes.to_vec())
                .await
                .map_err(rejected)?;
            offset += count as u64;
        }
        acknowledgement(stream).await?;
        files.close(0, handle).await.map_err(rejected)?;
        stream.write_all(&[0]).await?;
        received = true;
    }
}

fn file_header(bytes: &[u8]) -> Result<(&str, u64)> {
    let header = std::str::from_utf8(bytes)?
        .strip_suffix('\n')
        .and_then(|record| record.strip_prefix('C'))
        .context("expected an SCP file record")?;
    let (mode, fields) = header.split_once(' ').context("missing SCP file mode")?;
    ensure!(
        mode.len() == 4 && mode.bytes().all(|byte| matches!(byte, b'0'..=b'7')),
        "invalid SCP file mode"
    );
    let (size, name) = fields.split_once(' ').context("missing SCP file length")?;
    ensure!(
        !size.is_empty() && size.bytes().all(|byte| byte.is_ascii_digit()),
        "invalid SCP file length"
    );
    ensure!(safe_name(name), "invalid SCP filename");
    Ok((name, size.parse()?))
}
