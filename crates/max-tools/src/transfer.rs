use std::{
    fs::FileTimes,
    io::{IsTerminal as _, Write as _},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, ensure};
use clap::{Args, Subcommand, ValueEnum};
use max_xfer::{progress::Meter, xmodem, ymodem, zmodem};
use tokio::io::{AsyncBufRead, AsyncWrite, BufReader};

const DEADLINE: Duration = Duration::from_mins(2);
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_FILES: usize = 100;

#[derive(Debug, Args)]
pub(super) struct Options {
    /// Transfer protocol; for Ymodem sends the peer requests batch or streaming.
    #[arg(long, value_enum)]
    protocol: Protocol,
    #[command(subcommand)]
    direction: Direction,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Protocol {
    Xmodem,
    #[value(name = "xmodem-crc")]
    Crc,
    #[value(name = "xmodem-1k")]
    OneK,
    Ymodem,
    YmodemG,
    Zmodem,
}

impl Protocol {
    const fn xmodem(self) -> Option<xmodem::Mode> {
        match self {
            Self::Xmodem => Some(xmodem::Mode::Checksum),
            Self::Crc => Some(xmodem::Mode::Crc),
            Self::OneK => Some(xmodem::Mode::OneK),
            _ => None,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Xmodem => "xmodem",
            Self::Crc => "xmodem-crc",
            Self::OneK => "xmodem-1k",
            Self::Ymodem => "ymodem",
            Self::YmodemG => "ymodem-g",
            Self::Zmodem => "zmodem",
        }
    }
}

#[derive(Debug, Subcommand)]
enum Direction {
    /// Send local files. Xmodem accepts exactly one.
    Send {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Receive into an existing local directory, without overwriting files.
    Receive {
        directory: PathBuf,
        /// Name for Xmodem, which cannot advertise one on the wire.
        #[arg(long)]
        name: Option<String>,
    },
}

struct Received {
    name: String,
    bytes: Vec<u8>,
    modified: Option<u64>,
}

pub(super) fn run(options: &Options) -> Result<()> {
    ensure!(
        !std::io::stdin().is_terminal() && !std::io::stdout().is_terminal(),
        "connect stdin and stdout to a binary peer; terminal text streams are not supported"
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(exchange(options));
    // Redirected stdin uses Tokio's blocking adapter; an open peer pipe must not
    // make an expired or cancelled transfer wait indefinitely at runtime shutdown.
    runtime.shutdown_timeout(Duration::from_millis(250));
    let files = result?;
    if let Direction::Receive { directory, .. } = &options.direction {
        store(directory, files)?;
    }
    Ok(())
}

async fn exchange(options: &Options) -> Result<Vec<Received>> {
    let protocol = options.protocol;
    let label = protocol.label();
    let mut input = Meter::new(BufReader::new(tokio::io::stdin()), label, "input");
    let mut output = Meter::new(tokio::io::stdout(), label, "output");
    tracing::info!(protocol = label, "local transfer started");
    let result = match &options.direction {
        Direction::Send { files } => send(&mut input, &mut output, protocol, files)
            .await
            .map(|()| Vec::new()),
        Direction::Receive { directory, name } => {
            ensure!(
                directory.is_dir(),
                "receive requires an existing output directory"
            );
            receive(&mut input, &mut output, protocol, name.as_deref()).await
        }
    };
    tracing::info!(
        protocol = label,
        wire_read = input.bytes(),
        wire_written = output.bytes(),
        success = result.is_ok(),
        "local wire transfer ended"
    );
    result
}

async fn send(
    input: &mut (impl AsyncBufRead + Unpin),
    output: &mut (impl AsyncWrite + Unpin),
    protocol: Protocol,
    files: &[PathBuf],
) -> Result<()> {
    if let Some(mode) = protocol.xmodem() {
        let [path] = files else {
            anyhow::bail!("Xmodem sends exactly one file");
        };
        let mut source = tokio::fs::File::open(path).await?;
        ensure!(
            source.metadata().await?.is_file(),
            "not a regular file: {}",
            path.display()
        );
        xmodem::send(input, output, &mut source, mode, DEADLINE).await?;
    } else {
        let sources = files
            .iter()
            .map(|path| {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .context("file has no portable name")?;
                ensure!(
                    zmodem::safe_name(name),
                    "file has no portable name: {name:?}"
                );
                Ok(zmodem::SendFile { path, name })
            })
            .collect::<Result<Vec<_>>>()?;
        if matches!(protocol, Protocol::Zmodem) {
            zmodem::send(input, output, &sources, DEADLINE).await?;
        } else {
            ymodem::send(input, output, &sources, DEADLINE).await?;
        }
    }
    Ok(())
}

async fn receive(
    input: &mut (impl AsyncBufRead + Unpin),
    output: &mut (impl AsyncWrite + Unpin),
    protocol: Protocol,
    name: Option<&str>,
) -> Result<Vec<Received>> {
    if let Some(mode) = protocol.xmodem() {
        let name = name
            .filter(|name| zmodem::safe_name(name))
            .context("Xmodem receive requires --name with a portable basename")?;
        let mut bytes = Vec::new();
        xmodem::receive(input, output, &mut bytes, mode, MAX_BYTES as u64, DEADLINE).await?;
        return Ok(vec![Received {
            name: name.to_owned(),
            bytes,
            modified: None,
        }]);
    }
    ensure!(name.is_none(), "--name is only used for Xmodem");
    if matches!(protocol, Protocol::Zmodem) {
        let file = zmodem::receive(input, output, MAX_BYTES, DEADLINE, None).await?;
        return Ok(vec![Received {
            name: file.name,
            bytes: file.bytes,
            modified: file.modified.map(u64::from),
        }]);
    }
    let mode = if matches!(protocol, Protocol::YmodemG) {
        ymodem::Mode::Streaming
    } else {
        ymodem::Mode::Batch
    };
    Ok(
        ymodem::receive(input, output, mode, MAX_FILES, MAX_BYTES as u64, DEADLINE)
            .await?
            .into_iter()
            .map(|file| Received {
                name: file.name,
                bytes: file.bytes,
                modified: file.modified,
            })
            .collect(),
    )
}

fn store(directory: &Path, files: Vec<Received>) -> Result<()> {
    for file in files {
        let mut staging = tempfile::NamedTempFile::new_in(directory)?;
        staging.write_all(&file.bytes)?;
        if let Some(seconds) = file.modified {
            let modified = UNIX_EPOCH
                .checked_add(Duration::from_secs(seconds))
                .context("modification time is out of range")?;
            staging
                .as_file()
                .set_times(FileTimes::new().set_modified(modified))?;
        }
        staging.as_file().sync_all()?;
        staging
            .persist_noclobber(directory.join(&file.name))
            .with_context(|| format!("could not save {}", file.name))?;
        tracing::info!(
            file = file.name,
            bytes = file.bytes.len(),
            "local transfer saved file"
        );
    }
    Ok(())
}
