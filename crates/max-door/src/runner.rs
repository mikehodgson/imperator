//! Native console process supervision and caller-stream bridging.

use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::net::TcpStream as BlockingTcp;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use max_core::telnet::Framing;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{self, Instant};

#[cfg(unix)]
#[path = "runner/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "runner/windows.rs"]
mod platform;

/// Private argument processed by the Windows console host before its normal CLI.
pub const CONSOLE_CHILD: &str = "--max-door-console-child";

/// Runs a door inside the helper's attached Windows console with detached stderr.
///
/// # Errors
///
/// Returns an error if no executable was given or the process could not be run.
pub fn console_child(mut args: impl Iterator<Item = OsString>) -> io::Result<ExitStatus> {
    let executable = args.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "missing console child executable",
        )
    })?;
    let mut command = Command::new(executable);
    command.args(args).stderr(Stdio::null());
    #[cfg(windows)]
    {
        let (input, output) = platform::child_console()?;
        command.stdin(input).stdout(output);
    }
    command.status()
}

/// Parameters for the door-facing virtual console.
#[derive(Clone, Copy, Debug)]
pub struct Console<'a> {
    /// Dimensions in (columns, rows).
    pub size: (u16, u16),
    /// Executable capable of handling [`CONSOLE_CHILD`] (Windows only).
    pub windows_host: &'a Path,
}

/// The reason a supervised program returned control.
#[derive(Debug)]
pub enum Outcome {
    /// The program exited on its own.
    Exit(ExitStatus),
    /// The absolute session deadline elapsed.
    Deadline,
    /// The caller stopped sending input for the configured idle interval.
    Idle,
    /// The caller disconnected.
    Hangup,
}

/// Session bounds measured by a monotonic clock.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Exact time to stop the door.
    pub deadline: Instant,
    /// Time without caller input, when enforced.
    pub idle: Option<Duration>,
}

const REAP_GRACE: Duration = Duration::from_secs(2);
const FLUSH_GRACE: Duration = Duration::from_millis(250);

/// Runs an executable attached to a Linux PTY or Windows `ConPTY`. Input and
/// output must be terminal bytes, not the original transport framing. A Windows
/// console speaks UTF-8 at its host boundary; a Linux PTY preserves the bytes.
///
/// # Errors
///
/// Returns an error if creation, data forwarding or process teardown fails.
pub async fn terminal<R, W>(
    command: Command,
    console: Console<'_>,
    caller_in: &mut R,
    caller_out: &mut W,
    limits: Limits,
) -> io::Result<Outcome>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    if Instant::now() >= limits.deadline {
        return Ok(Outcome::Deadline);
    }
    #[cfg(unix)]
    let (mut child, reader, writer) = platform::terminal(command, console)?;
    #[cfg(windows)]
    let (mut child, reader, writer) = platform::terminal(command, console).await?;
    supervise(
        &mut child, caller_in, caller_out, reader, writer, limits, false,
    )
    .await
}

/// A preconnected private socket for one invocation. Both ends are
/// non-inheritable until the runner starts the door.
pub struct Socket {
    door: BlockingTcp,
    bridge: TcpStream,
    handle: usize,
    telnet: bool,
}

impl Socket {
    /// Prepares an inherited socket and its private loopback peer.
    ///
    /// # Errors
    ///
    /// Returns an error if the local sockets cannot be connected or configured.
    pub async fn prepare(telnet: bool) -> io::Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let door = TcpStream::connect(listener.local_addr()?)
            .await?
            .into_std()?;
        let expected = door.local_addr()?;
        let bridge = loop {
            let (socket, peer) = listener.accept().await?;
            if peer == expected {
                break socket;
            }
        };
        door.set_nonblocking(false)?;
        door.set_nodelay(true)?;
        bridge.set_nodelay(true)?;
        let handle = platform::socket_handle(&door)?;
        Ok(Self {
            door,
            bridge,
            handle,
            telnet,
        })
    }

    /// Describes the actual I/O and numeric handle for the drop file.
    pub fn mode(&self) -> crate::dropfile::DoorIo {
        crate::dropfile::DoorIo::Socket {
            handle: self.handle,
            telnet: self.telnet,
        }
    }

    /// Starts a door with just the prepared socket, and bridges its bytes until
    /// it exits or the session ends. The session must supply decoded caller bytes.
    ///
    /// # Errors
    ///
    /// Returns an error if the program cannot be started, bridged or reaped.
    pub async fn run<R, W>(
        mut self,
        command: Command,
        caller_in: &mut R,
        caller_out: &mut W,
        limits: Limits,
    ) -> io::Result<Outcome>
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        if Instant::now() >= limits.deadline {
            return Ok(Outcome::Deadline);
        }
        let (mut child, _door_endpoint) = platform::socket(command, self.door)?;
        let (reader, writer) = self.bridge.split();
        supervise(
            &mut child,
            caller_in,
            caller_out,
            reader,
            writer,
            limits,
            self.telnet,
        )
        .await
    }
}

async fn supervise<R, W>(
    child: &mut platform::Process,
    caller_in: &mut R,
    caller_out: &mut W,
    mut child_out: impl AsyncRead + Unpin,
    mut child_in: impl AsyncWrite + Unpin,
    limits: Limits,
    telnet: bool,
) -> io::Result<Outcome>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut out = Box::pin(drain(&mut child_out, caller_out, telnet));
    let inbound = feed(caller_in, &mut child_in, limits.idle, telnet);
    tokio::pin!(inbound);
    let mut out_done = false;
    let result = loop {
        tokio::select! {
            biased;
            () = time::sleep_until(limits.deadline) => break Ok(Outcome::Deadline),
            status = wait(child) => break status.map(Outcome::Exit),
            outcome = &mut inbound => break outcome,
            forwarded = &mut out, if !out_done => {
                if let Err(error) = forwarded {
                    break Err(error);
                }
                out_done = true;
            }
        }
    };
    child.terminate()?;
    if !out_done && matches!(result, Ok(Outcome::Exit(_))) {
        // The child's exit can win before the final terminal bytes have been read.
        // Only wait briefly: a disconnected or stalled caller cannot delay cleanup.
        if let Ok(result) = time::timeout(FLUSH_GRACE, &mut out).await {
            result?;
        }
    }
    time::timeout(REAP_GRACE, wait(child)).await.map_err(|_| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "door process did not exit after termination",
        )
    })??;
    result
}

async fn drain(
    from: &mut (impl AsyncRead + Unpin),
    to: &mut (impl AsyncWrite + Unpin),
    telnet: bool,
) -> io::Result<()> {
    if telnet {
        let mut decoder = Framing::new(true);
        let mut buffer = [0; 4096];
        let mut plain = Vec::with_capacity(buffer.len());
        loop {
            let count = from.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            decoder.read(&buffer[..count], &mut plain);
            to.write_all(&plain).await?;
            to.flush().await?;
            plain.clear();
        }
    } else {
        tokio::io::copy(from, to).await?;
    }
    to.flush().await
}

async fn feed(
    from: &mut (impl AsyncRead + Unpin),
    to: &mut (impl AsyncWrite + Unpin),
    idle: Option<Duration>,
    telnet: bool,
) -> io::Result<Outcome> {
    let mut buffer = [0; 4096];
    let mut encoded = Vec::new();
    loop {
        let Some(count) = with_idle(idle, from.read(&mut buffer)).await? else {
            return Ok(Outcome::Idle);
        };
        if count == 0 {
            return Ok(Outcome::Hangup);
        }
        let data: &[u8] = if telnet {
            encoded.clear();
            max_core::telnet::escape(&buffer[..count], &mut encoded);
            &encoded
        } else {
            &buffer[..count]
        };
        match with_idle(idle, to.write_all(data)).await {
            Ok(Some(())) => {}
            Ok(None) => return Ok(Outcome::Idle),
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
                return std::future::pending().await;
            }
            Err(error) => return Err(error),
        }
    }
}

async fn with_idle<T>(
    idle: Option<Duration>,
    future: impl Future<Output = io::Result<T>>,
) -> io::Result<Option<T>> {
    match idle {
        Some(limit) => match time::timeout(limit, future).await {
            Ok(value) => value.map(Some),
            Err(_) => Ok(None),
        },
        None => future.await.map(Some),
    }
}

async fn wait(child: &mut platform::Process) -> io::Result<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        time::sleep(Duration::from_millis(10)).await;
    }
}
