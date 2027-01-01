//! Running `protocol.ctl` external protocols such as SEXYZ or lrzsz.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use imp_config::{ExternalProtocol, ProtocolIo, ProtocolType};
use imp_paths::{PathError, SysPath};

use crate::protocol_log::{Direction, LoggedFile, base_name, parse_log};
use crate::telnet::Framing;
use crate::template::{CommandValues, control_line, expand};

const POLL: Duration = Duration::from_millis(50);
const BUFFER: usize = 16 * 1024;
const MAX_CAPTURED_OUTPUT: usize = 64 * 1024;

/// The caller's connection, as the transfer sees it.
///
/// The session must stop reading from the connection while a transfer runs.
pub enum CallerLink<'a> {
    /// A TCP connection (Telnet or RLogin) that a socket-mode program can take over.
    Socket {
        /// The connected socket.
        stream: &'a TcpStream,
        /// Whether the connection carries Telnet framing.
        telnet: bool,
    },
    /// Any other byte stream, such as an SSH channel.
    Channel {
        /// Bytes from the caller. A disconnected sender means the caller hung up.
        input: &'a mut Receiver<Vec<u8>>,
        /// Bytes to the caller.
        output: &'a mut (dyn Write + Send),
        /// Whether the stream carries Telnet framing.
        telnet: bool,
    },
    /// A decoded session stream bridged through a bounded Tokio channel.
    Session {
        /// Caller data from the daemon. Closing it signals lost carrier.
        input: &'a mut Receiver<Vec<u8>>,
        /// Notified when a chunk has been dequeued.
        input_space: &'a tokio::sync::Notify,
        /// Bounded sink for data going to the caller.
        output: &'a mut (dyn Write + Send),
    },
}

/// One run of an external protocol.
#[derive(Debug, Clone)]
pub struct ExternalTransfer<'a> {
    /// The protocol to run.
    pub protocol: &'a ExternalProtocol,
    /// Which command to run.
    pub direction: Direction,
    /// Files for the control file: full paths to send, or names requested for upload.
    pub files: Vec<String>,
    /// Values for the `%` codes. [`CommandValues::handle`] is filled in by the runner.
    pub values: CommandValues,
    /// Resolves the expanded `LogFile` and `ControlFile` names.
    pub paths: &'a SysPath,
    /// Working directory for the program (normally the system directory).
    pub work_dir: PathBuf,
    /// The program is stopped when this runs out, normally the caller's time left.
    pub time_limit: Duration,
}

/// What happened during a transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferReport {
    /// How the program was connected to the caller.
    pub io: ProtocolIo,
    /// Files the log reports as transferred. Only these may be credited.
    pub files: Vec<LoggedFile>,
    /// The program's exit code, if it exited normally.
    pub exit_code: Option<i32>,
    /// Whether the program was stopped because the time limit ran out.
    pub timed_out: bool,
    /// Whether the caller disconnected during the transfer.
    pub caller_hung_up: bool,
    /// The program's standard error (and, in socket mode, standard output), for the log.
    pub output: String,
}

/// Why a transfer could not run.
#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    /// The protocol has no command for the requested direction.
    #[error("protocol `{0}` has no {1:?} command")]
    NoCommand(String, Direction),
    /// The command line is empty after expansion.
    #[error("protocol `{0}` has an empty command line")]
    EmptyCommand(String),
    /// A log or control file name could not be resolved.
    #[error("protocol file `{name}`: {source}")]
    Path {
        /// The expanded name.
        name: String,
        /// Why it failed.
        #[source]
        source: PathError,
    },
    /// A filesystem or socket operation failed.
    #[error("{context}: {source}")]
    Io {
        /// What was being done.
        context: String,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
}

fn io_error(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> TransferError {
    let context = context.into();
    move |source| TransferError::Io { context, source }
}

impl ExternalTransfer<'_> {
    /// Runs the protocol against the caller and reads its log.
    ///
    /// Steps, following Maximus: expand the `%` codes, delete any old log, write the control file,
    /// run the command with `DSZLOG` set to the log, then credit exactly the files the log
    /// lists. Both files are deleted when the log reports at least one file.
    ///
    /// A command that uses `%P`/`%p` runs in socket mode. It always sees a Telnet-framed
    /// socket: a Telnet caller's own socket is handed over directly, and any other link is
    /// bridged through a private loopback socket. Other commands run in stdio mode, bridged to
    /// pipes as plain 8-bit data.
    ///
    /// # Errors
    ///
    /// Returns an error when the protocol has no command for the direction, a file name
    /// cannot be resolved, or the program cannot be started.
    pub fn run(&self, link: CallerLink<'_>) -> Result<TransferReport, TransferError> {
        self.run_cancellable(link, &AtomicBool::new(false))
    }

    /// Runs on a blocking worker, checking cancellation independently of stream I/O.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::run`], or an interrupted I/O error if
    /// cancellation prevented launch.
    pub fn run_cancellable(
        &self,
        link: CallerLink<'_>,
        cancel: &AtomicBool,
    ) -> Result<TransferReport, TransferError> {
        let session = matches!(&link, CallerLink::Session { .. });
        let upload = self.direction == Direction::Upload;
        let template = if upload {
            self.protocol.upload_command.as_deref()
        } else {
            self.protocol.download_command.as_deref()
        };
        let name = &self.protocol.name;
        let template =
            template.ok_or_else(|| TransferError::NoCommand(name.clone(), self.direction))?;
        let io = self.protocol.io(upload).unwrap_or(ProtocolIo::Stdio);

        let mut values = self.values.clone();
        if values.first_file.is_empty() {
            values.first_file = self.files.first().cloned().unwrap_or_default();
        }
        let log_path = self.resolve(self.protocol.log_file.as_deref(), &values)?;
        let control_path = self.resolve(self.protocol.control_file.as_deref(), &values)?;
        if let Some(log) = &log_path {
            remove_if_present(log)?;
        }
        if let Some(control) = &control_path {
            self.write_control_file(control, &values)?;
        }

        let (mut child, program_side) = {
            let _launch =
                imp_core::process::spawn_guard().map_err(io_error("reserving process launch"))?;
            if cancel.load(Ordering::Acquire) {
                return Err(io_error("starting protocol")(ErrorKind::Interrupted.into()));
            }
            let handoff = Handoff::prepare(io, &link)?;
            values.handle.clone_from(&handoff.handle);
            let mut command = if session {
                self.session_command(template, &values)?
            } else {
                command_line(&expand(template, &values), &self.work_dir)
                    .ok_or_else(|| TransferError::EmptyCommand(name.clone()))?
            };
            command.current_dir(&self.work_dir).stderr(Stdio::piped());
            command.env_remove("DSZLOG");
            if let Some(log) = &log_path {
                command.env("DSZLOG", log);
            }
            command.stdin(if io == ProtocolIo::Stdio {
                Stdio::piped()
            } else {
                Stdio::null()
            });
            let child = command
                .stdout(Stdio::piped())
                .spawn()
                .map_err(io_error(format!("starting protocol {name:?}")))?;
            (child, handoff.finish_spawn())
        };

        let outcome = supervise(&mut child, program_side, link, self.time_limit, cancel)?;

        let files = match &log_path {
            Some(log) => match std::fs::read(log) {
                Ok(bytes) => parse_log(
                    self.protocol,
                    self.direction,
                    &String::from_utf8_lossy(&bytes),
                ),
                Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
                Err(error) => return Err(io_error(format!("reading {}", log.display()))(error)),
            },
            None => Vec::new(),
        };
        if !files.is_empty() {
            for path in log_path.iter().chain(&control_path) {
                remove_if_present(path)?;
            }
        }
        Ok(TransferReport {
            io,
            files,
            exit_code: outcome.status.and_then(|status| status.code()),
            timed_out: outcome.timed_out,
            caller_hung_up: outcome.caller_hung_up,
            output: outcome.output,
        })
    }

    fn session_command(
        &self,
        template: &str,
        values: &CommandValues,
    ) -> Result<Command, TransferError> {
        let mut args = command_words(template).into_iter();
        let name = args
            .next()
            .ok_or_else(|| TransferError::EmptyCommand(self.protocol.name.clone()))?;
        let name = expand(&name, values);
        let mut program = self.paths.resolve_existing(&name);
        if cfg!(windows) && Path::new(&name).extension().is_none() && program.is_err() {
            program = self.paths.resolve_existing(&format!("{name}.exe"));
        }
        let program = program.map_err(|source| TransferError::Path { name, source })?;
        #[cfg(windows)]
        if !program
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(io_error("external protocol must be an .exe")(
                ErrorKind::InvalidInput.into(),
            ));
        }
        let mut command = Command::new(program);
        command.args(args.map(|arg| expand(&arg, values)));
        Ok(command)
    }

    fn resolve(
        &self,
        template: Option<&str>,
        values: &CommandValues,
    ) -> Result<Option<PathBuf>, TransferError> {
        let Some(template) = template else {
            return Ok(None);
        };
        let name = expand(template, values);
        if name.trim().is_empty() {
            return Ok(None);
        }
        self.paths
            .resolve(name.trim())
            .map(Some)
            .map_err(|source| TransferError::Path { name, source })
    }

    fn write_control_file(&self, path: &Path, values: &CommandValues) -> Result<(), TransferError> {
        let mut text = String::new();
        if self.protocol.has_type(ProtocolType::Opus) {
            // Maximus's Opus-style header, minus the modem settings a network connection lacks.
            let _ = write!(
                text,
                "Port 1\nBaud {}\nTime {}\n",
                values.speed, values.time_left
            );
            if !values.upload_path.is_empty() {
                let _ = writeln!(text, "Uploads {}", values.upload_path);
            }
            if !values.download_path.is_empty() {
                let _ = writeln!(text, "Downloads {}", values.download_path);
            }
        }
        let template = match self.direction {
            Direction::Download => self.protocol.download_string.as_deref(),
            Direction::Upload => self.protocol.upload_string.as_deref(),
        }
        .unwrap_or_default();
        for file in &self.files {
            text.push_str(&control_line(template, file));
            text.push('\n');
        }
        std::fs::write(path, text).map_err(io_error(format!("writing {}", path.display())))
    }
}

fn remove_if_present(path: &Path) -> Result<(), TransferError> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(io_error(format!("deleting {}", path.display()))(error))
        }
        _ => Ok(()),
    }
}

/// Splits a command line into a program and its arguments.
///
/// Words are separated by whitespace, and double quotes group a word. On Windows the text
/// after the program is passed to it unchanged, so the program sees the quoting as written.
/// Parses a trusted configuration command line without invoking a shell.
///
/// A bare executable name is looked up in `work_dir` before `PATH`.
pub fn command_line(line: &str, work_dir: &Path) -> Option<Command> {
    let line = line.trim();
    let (program, rest) = if let Some(quoted) = line.strip_prefix('"') {
        let end = quoted.find('"').unwrap_or(quoted.len());
        (&quoted[..end], quoted.get(end + 1..).unwrap_or_default())
    } else {
        let end = line.find(char::is_whitespace).unwrap_or(line.len());
        (&line[..end], &line[end..])
    };
    if program.is_empty() {
        return None;
    }
    let mut command = Command::new(locate_program(program, work_dir));
    add_arguments(&mut command, rest.trim());
    Some(command)
}

/// A bare program name found in the working directory wins over `PATH`, as it did for Maximus,
/// which ran commands from the system directory.
fn locate_program(program: &str, work_dir: &Path) -> PathBuf {
    if base_name(program) == program {
        let local = work_dir.join(program);
        if local.is_file() {
            return local;
        }
        if cfg!(windows) {
            let exe = local.with_extension("exe");
            if exe.is_file() {
                return exe;
            }
        }
    }
    PathBuf::from(program)
}

#[cfg(windows)]
fn add_arguments(command: &mut Command, rest: &str) {
    use std::os::windows::process::CommandExt;
    if !rest.is_empty() {
        command.raw_arg(rest);
    }
}

#[cfg(not(windows))]
fn add_arguments(command: &mut Command, rest: &str) {
    command.args(command_words(rest));
}

fn command_words(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                in_word = true;
            }
            c if c.is_whitespace() && !quoted => {
                if in_word {
                    args.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        args.push(word);
    }
    args
}

/// How the program reaches the caller, set up before the program starts.
struct Handoff {
    handle: String,
    /// A duplicate of the caller's socket, made inheritable for the spawn.
    direct: Option<TcpStream>,
    /// A loopback pair: (program end, bridge end).
    loopback: Option<(TcpStream, TcpStream)>,
}

/// The BBS end of the program's connection, after the program has started.
enum ProgramSide {
    /// The program owns the caller's socket until it exits.
    Direct,
    /// A Telnet-framed loopback socket to bridge.
    Loopback(TcpStream),
    /// The program's standard input and output.
    Stdio,
}

impl Handoff {
    fn prepare(io: ProtocolIo, link: &CallerLink<'_>) -> Result<Self, TransferError> {
        if io == ProtocolIo::Stdio {
            return Ok(Self {
                handle: String::new(),
                direct: None,
                loopback: None,
            });
        }
        if let CallerLink::Socket {
            stream,
            telnet: true,
        } = link
        {
            let stream = stream
                .try_clone()
                .map_err(io_error("duplicating caller socket"))?;
            set_inheritable(&stream, true).map_err(io_error("handing over the caller's socket"))?;
            return Ok(Self {
                handle: socket_handle(&stream),
                direct: Some(stream),
                loopback: None,
            });
        }
        let (program, bridge) =
            loopback_pair().map_err(io_error("creating the protocol socket"))?;
        set_inheritable(&program, true).map_err(io_error("creating the protocol socket"))?;
        Ok(Self {
            handle: socket_handle(&program),
            direct: None,
            loopback: Some((program, bridge)),
        })
    }

    /// Takes back inheritance once the program has its copy.
    fn finish_spawn(self) -> ProgramSide {
        if self.direct.is_some() {
            return ProgramSide::Direct;
        }
        match self.loopback {
            // Dropping the program end leaves the child's copy as the only one, so the
            // bridge sees end-of-file when the program exits.
            Some((_program, bridge)) => ProgramSide::Loopback(bridge),
            None => ProgramSide::Stdio,
        }
    }
}

/// Connects a private loopback socket pair, refusing any connection but our own.
fn loopback_pair() -> std::io::Result<(TcpStream, TcpStream)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let program = TcpStream::connect(listener.local_addr()?)?;
    let expected = program.local_addr()?;
    loop {
        let (bridge, peer) = listener.accept()?;
        if peer == expected {
            program.set_nodelay(true)?;
            bridge.set_nodelay(true)?;
            return Ok((program, bridge));
        }
    }
}

#[cfg(windows)]
fn socket_handle(stream: &TcpStream) -> String {
    use std::os::windows::io::AsRawSocket;
    stream.as_raw_socket().to_string()
}

#[cfg(not(windows))]
fn socket_handle(stream: &TcpStream) -> String {
    use std::os::fd::AsRawFd;
    stream.as_raw_fd().to_string()
}

#[cfg(windows)]
fn set_inheritable(stream: &TcpStream, inherit: bool) -> std::io::Result<()> {
    socket2::SockRef::from(stream).set_no_inherit(!inherit)
}

#[cfg(not(windows))]
fn set_inheritable(stream: &TcpStream, inherit: bool) -> std::io::Result<()> {
    socket2::SockRef::from(stream).set_cloexec(!inherit)
}

struct Outcome {
    status: Option<ExitStatus>,
    timed_out: bool,
    caller_hung_up: bool,
    output: String,
}

/// Pumps data between the caller and the program until the program exits.
fn supervise(
    child: &mut Child,
    program_side: ProgramSide,
    link: CallerLink<'_>,
    time_limit: Duration,
    cancel: &AtomicBool,
) -> Result<Outcome, TransferError> {
    let state = BridgeState {
        stop: false.into(),
        hung_up: false.into(),
        cancel,
    };
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let deadline = Instant::now() + time_limit;

    std::thread::scope(|scope| {
        let errors = scope.spawn(|| capture(stderr));
        let output = match program_side {
            ProgramSide::Direct => {
                let output = scope.spawn(|| capture(stdout));
                let status = wait(child, deadline, &state);
                (status, output.join().unwrap_or_default())
            }
            ProgramSide::Loopback(socket) => {
                let output = scope.spawn(|| capture(stdout));
                let status = bridge(
                    scope,
                    link,
                    ProgramStream::Socket(socket),
                    child,
                    deadline,
                    &state,
                );
                (status, output.join().unwrap_or_default())
            }
            ProgramSide::Stdio => {
                let program = ProgramStream::Pipes(stdin, stdout);
                let status = bridge(scope, link, program, child, deadline, &state);
                (status, String::new())
            }
        };
        let (status, stdout_text) = output;
        let status = status?;
        let mut text = errors.join().unwrap_or_default();
        text.push_str(&stdout_text);
        Ok(Outcome {
            status: status.0,
            timed_out: status.1,
            caller_hung_up: state.hung_up.load(Ordering::Relaxed),
            output: text,
        })
    })
}

fn capture(stream: Option<impl Read>) -> String {
    let mut bytes = Vec::new();
    if let Some(stream) = stream {
        let _ = stream
            .take(MAX_CAPTURED_OUTPUT as u64)
            .read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

struct BridgeState<'a> {
    stop: AtomicBool,
    hung_up: AtomicBool,
    cancel: &'a AtomicBool,
}

/// Waits for the program, stopping it when time runs out or the caller hangs up.
fn wait(
    child: &mut Child,
    deadline: Instant,
    state: &BridgeState<'_>,
) -> Result<(Option<ExitStatus>, bool), TransferError> {
    let result = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok((Some(status), false)),
            Ok(None) => {}
            Err(error) => break Err(io_error("waiting for the protocol")(error)),
        }
        let timed_out = Instant::now() >= deadline;
        if timed_out
            || state.hung_up.load(Ordering::Relaxed)
            || state.cancel.load(Ordering::Acquire)
        {
            let result = child.kill().and_then(|()| child.wait());
            break result
                .map(|status| ((!timed_out).then_some(status), timed_out))
                .map_err(io_error("stopping protocol"));
        }
        std::thread::sleep(POLL);
    };
    state.stop.store(true, Ordering::Relaxed);
    result
}

/// The caller's framing, input, output, and the socket timeout to restore afterwards.
type CallerSide<'a> = (
    bool,
    CallerInput<'a>,
    Box<dyn Write + Send + 'a>,
    Option<(&'a TcpStream, Option<Duration>)>,
);

enum ProgramStream {
    Socket(TcpStream),
    Pipes(Option<ChildStdin>, Option<ChildStdout>),
}

/// The program's end of the bridge: where to write and where to read.
type ProgramHalves = (Box<dyn Write + Send>, Box<dyn Read + Send>);

/// Splits the program's end of the bridge into a writer and a reader.
fn program_halves(program: ProgramStream) -> Result<ProgramHalves, TransferError> {
    Ok(match program {
        ProgramStream::Socket(socket) => {
            socket
                .set_read_timeout(Some(POLL))
                .map_err(io_error("configuring the protocol socket"))?;
            let writer = socket
                .try_clone()
                .map_err(io_error("configuring the protocol socket"))?;
            (Box::new(writer), Box::new(socket))
        }
        ProgramStream::Pipes(stdin, stdout) => {
            let writer: Box<dyn Write + Send> = match stdin {
                Some(stdin) => Box::new(stdin),
                None => Box::new(std::io::sink()),
            };
            let reader: Box<dyn Read + Send> = match stdout {
                Some(stdout) => Box::new(stdout),
                None => Box::new(std::io::empty()),
            };
            (writer, reader)
        }
    })
}

/// Prepares the caller's end of the bridge, remembering any socket timeout to restore.
fn caller_side(link: CallerLink<'_>) -> Result<CallerSide<'_>, TransferError> {
    Ok(match link {
        CallerLink::Socket { stream, telnet } => {
            let previous = stream
                .read_timeout()
                .map_err(io_error("configuring the caller socket"))?;
            stream
                .set_read_timeout(Some(POLL))
                .map_err(io_error("configuring the caller socket"))?;
            (
                telnet,
                CallerInput::Socket(stream),
                Box::new(stream),
                Some((stream, previous)),
            )
        }
        CallerLink::Channel {
            input,
            output,
            telnet,
        } => (
            telnet,
            CallerInput::Channel(input, None),
            Box::new(output),
            None,
        ),
        CallerLink::Session {
            input,
            input_space,
            output,
        } => (
            false,
            CallerInput::Channel(input, Some(input_space)),
            Box::new(output),
            None,
        ),
    })
}

/// Runs both pump directions and waits for the program.
fn bridge<'scope, 'link: 'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    link: CallerLink<'link>,
    program: ProgramStream,
    child: &mut Child,
    deadline: Instant,
    state: &'scope BridgeState<'_>,
) -> Result<(Option<ExitStatus>, bool), TransferError> {
    let program_telnet = matches!(program, ProgramStream::Socket(_));
    let (mut program_in, mut program_out) = program_halves(program)?;
    let (caller_telnet, mut caller_in, mut caller_out, restore) = caller_side(link)?;

    // Caller to program.
    let inbound = scope.spawn(move || {
        let mut from_caller = Framing::new(caller_telnet);
        let to_program = Framing::new(program_telnet);
        let mut data = Vec::new();
        let mut framed = Vec::new();
        while !state.stop.load(Ordering::Relaxed) {
            let chunk = match caller_in.next() {
                Input::Data(chunk) => chunk,
                Input::Idle => continue,
                Input::Closed => {
                    state.hung_up.store(true, Ordering::Relaxed);
                    break;
                }
            };
            data.clear();
            framed.clear();
            from_caller.read(&chunk, &mut data);
            to_program.write(&data, &mut framed);
            if program_in
                .write_all(&framed)
                .and_then(|()| program_in.flush())
                .is_err()
            {
                break;
            }
        }
    });

    // Program to caller.
    let outbound = scope.spawn(move || {
        let mut from_program = Framing::new(program_telnet);
        let to_caller = Framing::new(caller_telnet);
        let mut buffer = vec![0; BUFFER];
        let mut data = Vec::new();
        let mut framed = Vec::new();
        loop {
            let count = match program_out.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if is_timeout(&error) => {
                    if state.stop.load(Ordering::Relaxed) {
                        break;
                    }
                    continue;
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            data.clear();
            framed.clear();
            from_program.read(&buffer[..count], &mut data);
            to_caller.write(&data, &mut framed);
            if caller_out
                .write_all(&framed)
                .and_then(|()| caller_out.flush())
                .is_err()
            {
                state.hung_up.store(true, Ordering::Relaxed);
                break;
            }
        }
    });

    let status = wait(child, deadline, state);
    let _ = outbound.join();
    let _ = inbound.join();
    if let Some((stream, previous)) = restore {
        stream
            .set_read_timeout(previous)
            .map_err(io_error("restoring the caller socket"))?;
    }
    status
}

enum CallerInput<'a> {
    Socket(&'a TcpStream),
    Channel(&'a mut Receiver<Vec<u8>>, Option<&'a tokio::sync::Notify>),
}

enum Input {
    Data(Vec<u8>),
    Idle,
    Closed,
}

impl CallerInput<'_> {
    fn next(&mut self) -> Input {
        match self {
            Self::Socket(stream) => {
                let mut buffer = vec![0; BUFFER];
                match stream.read(&mut buffer) {
                    Ok(0) => Input::Closed,
                    Ok(count) => {
                        buffer.truncate(count);
                        Input::Data(buffer)
                    }
                    Err(error) if is_timeout(&error) || error.kind() == ErrorKind::Interrupted => {
                        Input::Idle
                    }
                    Err(_) => Input::Closed,
                }
            }
            Self::Channel(input, space) => match input.recv_timeout(POLL) {
                Ok(data) => {
                    if let Some(space) = space {
                        space.notify_one();
                    }
                    Input::Data(data)
                }
                Err(RecvTimeoutError::Timeout) => Input::Idle,
                Err(RecvTimeoutError::Disconnected) => Input::Closed,
            },
        }
    }
}

fn is_timeout(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}
