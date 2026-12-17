//! Native console process supervision and caller-stream bridging.

use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::net::TcpStream as BlockingTcp;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use imp_core::charset::{Charset, ControlMode};
use imp_core::telnet::Framing;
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
pub const CONSOLE_CHILD: &str = "--imp-door-console-child";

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
    /// Encoding used by the caller; Windows translates CP437 at its UTF-8 console boundary.
    pub caller_encoding: crate::dropfile::Encoding,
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
const SERIAL_STARTUP: Duration = Duration::from_secs(5);
const CARRIER_GRACE: Duration = Duration::from_secs(1);

enum SerialStartup {
    Connected(TcpStream),
    Finished(io::Result<Outcome>),
}

struct SerialProcess(Option<(platform::Process, crate::dropfile::DropFile)>);

impl Drop for SerialProcess {
    fn drop(&mut self) {
        if let Some((mut child, workspace)) = self.0.take() {
            // The call's outer timeout can cancel this future while the child is
            // still exiting. Windows cannot delete its working directory yet.
            if let Err(error) = child.terminate() {
                tracing::warn!(%error, "could not terminate DOSBox-X");
            }
            tokio::spawn(async move {
                if let Err(error) = reap(&mut child).await {
                    tracing::warn!(%error, "could not reap DOSBox-X after call cancellation");
                }
                drop(child);
                drop(workspace);
            });
        }
    }
}

pub(crate) async fn serial(
    command: Command,
    listener: TcpListener,
    workspace: crate::dropfile::DropFile,
    caller_in: &mut (impl AsyncRead + Unpin),
    caller_out: &mut (impl AsyncWrite + Unpin),
    limits: Limits,
) -> io::Result<(Outcome, crate::dropfile::DropFile)> {
    let started = Instant::now();
    if started >= limits.deadline {
        return Ok((Outcome::Deadline, workspace));
    }
    let mut process = SerialProcess(Some((platform::headless(command)?, workspace)));
    let (child, _) = process
        .0
        .as_mut()
        .ok_or_else(|| io::Error::other("missing active DOSBox-X process"))?;
    let idle = limits.idle.map(|idle| started + idle);
    let startup = tokio::select! {
        biased;
        () = time::sleep_until(limits.deadline) => SerialStartup::Finished(Ok(Outcome::Deadline)),
        status = wait(child) => SerialStartup::Finished(status.map(Outcome::Exit)),
        socket = listener.accept() => match socket.and_then(|(socket, _)| {
            socket.set_nodelay(true)?;
            Ok(socket)
        }) {
            Ok(socket) => SerialStartup::Connected(socket),
            Err(error) => SerialStartup::Finished(Err(error)),
        },
        () = time::sleep_until(started + SERIAL_STARTUP) => SerialStartup::Finished(Err(io::Error::new(
            io::ErrorKind::TimedOut, "DOSBox-X did not connect to its virtual COM endpoint",
        ))),
        () = async {
            match idle {
                Some(until) => time::sleep_until(until).await,
                None => std::future::pending().await,
            }
        } => SerialStartup::Finished(Ok(Outcome::Idle)),
    };
    drop(listener);
    let outcome = match startup {
        SerialStartup::Connected(socket) => {
            let (read, write) = socket.into_split();
            Ok(supervise(
                child,
                caller_in,
                caller_out,
                read,
                write,
                limits,
                Wire::Serial,
            )
            .await?)
        }
        SerialStartup::Finished(outcome) => {
            child.terminate()?;
            reap(child).await?;
            outcome
        }
    };
    let (_, workspace) = process
        .0
        .take()
        .ok_or_else(|| io::Error::other("missing DOSBox-X workspace"))?;
    outcome.map(|outcome| (outcome, workspace))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wire {
    Plain,
    Telnet,
    ConsoleCp437,
    Serial,
}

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
    let wire = if cfg!(windows) && console.caller_encoding == crate::dropfile::Encoding::Cp437 {
        Wire::ConsoleCp437
    } else {
        Wire::Plain
    };
    supervise(
        &mut child, caller_in, caller_out, reader, writer, limits, wire,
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
            if self.telnet {
                Wire::Telnet
            } else {
                Wire::Plain
            },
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
    wire: Wire,
) -> io::Result<Outcome>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let (result, carrier_loss) = {
        let mut out = Box::pin(drain(&mut child_out, caller_out, wire));
        let inbound = feed(caller_in, &mut child_in, limits.idle, wire);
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
        let carrier_loss = wire == Wire::Serial && matches!(result, Ok(Outcome::Hangup) | Err(_));
        if !carrier_loss {
            child.terminate()?;
        }
        let result = if !out_done && matches!(result, Ok(Outcome::Exit(_))) {
            // The child's exit can win before the final terminal bytes have been read.
            match time::timeout(FLUSH_GRACE, &mut out).await {
                Ok(Err(error)) => Err(error),
                _ => result,
            }
        } else {
            result
        };
        (result, carrier_loss)
    };
    drop(child_in);
    drop(child_out);
    let result = if carrier_loss {
        // Closing the TCP stream drops guest DCD. Give the door time to save.
        let until = (Instant::now() + CARRIER_GRACE).min(limits.deadline);
        let grace = time::timeout_at(until, wait(child)).await;
        child.terminate()?;
        match grace {
            Ok(Err(error)) => Err(error),
            _ => result,
        }
    } else {
        result
    };
    reap(child).await?;
    result
}

async fn reap(child: &mut platform::Process) -> io::Result<()> {
    time::timeout(REAP_GRACE, wait(child)).await.map_err(|_| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "door process did not exit after termination",
        )
    })??;
    Ok(())
}

async fn drain(
    from: &mut (impl AsyncRead + Unpin),
    to: &mut (impl AsyncWrite + Unpin),
    wire: Wire,
) -> io::Result<()> {
    if matches!(wire, Wire::Plain | Wire::Serial) {
        tokio::io::copy(from, to).await?;
    } else if wire == Wire::Telnet {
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
        let mut buffer = [0; 4096];
        let mut pending = Vec::with_capacity(buffer.len() + 3);
        loop {
            let count = from.read(&mut buffer).await?;
            if count == 0 {
                if !pending.is_empty() {
                    to.write_all(b"?").await?;
                }
                break;
            }
            pending.extend_from_slice(&buffer[..count]);
            let output = console_output(&mut pending);
            to.write_all(&output).await?;
            to.flush().await?;
        }
    }
    to.flush().await
}

async fn feed(
    from: &mut (impl AsyncRead + Unpin),
    to: &mut (impl AsyncWrite + Unpin),
    idle: Option<Duration>,
    wire: Wire,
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
        let text;
        let data: &[u8] = match wire {
            Wire::Telnet => {
                encoded.clear();
                imp_core::telnet::escape(&buffer[..count], &mut encoded);
                &encoded
            }
            Wire::ConsoleCp437 => {
                text = Charset::Cp437
                    .decode(&buffer[..count], ControlMode::Text)
                    .map_err(io::Error::other)?;
                text.as_bytes()
            }
            Wire::Plain | Wire::Serial => &buffer[..count],
        };
        match with_idle(idle, to.write_all(data)).await {
            Ok(Some(())) => {}
            Ok(None) => return Ok(Outcome::Idle),
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe && wire != Wire::Serial => {
                return std::future::pending().await;
            }
            Err(error) => return Err(error),
        }
    }
}

fn console_output(pending: &mut Vec<u8>) -> Vec<u8> {
    let mut output = Vec::with_capacity(pending.len());
    let mut prefix = [0; 3];
    let mut keep = 0;
    let mut chunks = pending.utf8_chunks().peekable();
    while let Some(chunk) = chunks.next() {
        for ch in chunk.valid().chars() {
            let mut utf8 = [0; 4];
            match Charset::Cp437.encode(ch.encode_utf8(&mut utf8), ControlMode::Text) {
                Ok(bytes) => output.extend(bytes),
                Err(_) => output.push(b'?'),
            }
        }
        let invalid = chunk.invalid();
        if !invalid.is_empty() {
            if chunks.peek().is_none()
                && std::str::from_utf8(invalid).is_err_and(|error| error.error_len().is_none())
            {
                keep = invalid.len();
                prefix[..keep].copy_from_slice(invalid);
            } else {
                output.push(b'?');
            }
        }
    }
    pending.clear();
    pending.extend_from_slice(&prefix[..keep]);
    output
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

#[cfg(test)]
mod tests {
    #[test]
    fn console_conversion_preserves_controls_and_carries_only_incomplete_utf8() {
        let mut pending = b"\x1b[31m\xc3".to_vec();
        assert_eq!(super::console_output(&mut pending), b"\x1b[31m");
        pending.extend(b"\xa9\xe2\x82Q");
        assert_eq!(super::console_output(&mut pending), b"\x82?Q");
        assert_eq!(pending, [] as [u8; 0]);
    }
}
