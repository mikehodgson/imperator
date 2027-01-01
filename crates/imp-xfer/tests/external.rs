//! End-to-end tests: run `imp-xfer-testdriver` as a `protocol.ctl` protocol over real
//! sockets, in socket and stdio mode, for Telnet, raw (RLogin), and channel (SSH) callers.

#![cfg(feature = "test-driver")]

use std::collections::VecDeque;
use std::error::Error;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use imp_config::{ExternalProtocol, ProtocolIo, ProtocolType, SourceLocation};
use imp_paths::SysPath;
use imp_xfer::telnet::{TelnetDecoder, escape};
use imp_xfer::{
    CallerLink, CommandValues, Direction, ExternalTransfer, LoggedFile, TransferError,
    TransferReport,
};

type TestResult = Result<(), Box<dyn Error>>;

const DRIVER: &str = env!("CARGO_BIN_EXE_imp-xfer-testdriver");

fn protocol(socket_mode: bool) -> ExternalProtocol {
    let link = if socket_mode { "%P" } else { "-" };
    ExternalProtocol {
        name: "Test driver".to_owned(),
        types: vec![ProtocolType::Batch],
        log_file: Some("%Kdrv.log".to_owned()),
        control_file: Some("%Kdrv.lst".to_owned()),
        download_command: Some(format!("\"{DRIVER}\" {link} send @%Kdrv.lst")),
        upload_command: Some(format!("\"{DRIVER}\" {link} recv %v")),
        download_string: Some("%s".to_owned()),
        upload_string: None,
        download_keyword: Some("z".to_owned()),
        upload_keyword: Some("Z".to_owned()),
        filename_word: Some(10),
        description_word: None,
        location: SourceLocation {
            file: "protocol.ctl".into(),
            line: 1,
            column: 1,
        },
    }
}

struct System {
    _dir: tempfile::TempDir,
    root: PathBuf,
    paths: SysPath,
    files: Vec<(String, Vec<u8>)>,
}

fn system() -> Result<System, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let paths = SysPath::new(dir.path())?;
    let root = paths.resolve(".")?;
    std::fs::create_dir(root.join("up"))?;
    let all_bytes: Vec<u8> = (0..=255).cycle().take(5000).collect();
    let mut files = Vec::new();
    for (name, data) in [
        ("all.bin", all_bytes),
        ("note.txt", b"hello\r\n\xff\xff\n".to_vec()),
    ] {
        let path = root.join(name);
        std::fs::write(&path, &data)?;
        files.push((path.to_string_lossy().into_owned(), data));
    }
    Ok(System {
        _dir: dir,
        root,
        paths,
        files,
    })
}

impl System {
    fn transfer<'a>(
        &'a self,
        protocol: &'a ExternalProtocol,
        direction: Direction,
        time_limit: Duration,
    ) -> ExternalTransfer<'a> {
        let files = match direction {
            Direction::Download => self.files.iter().map(|(path, _)| path.clone()).collect(),
            Direction::Upload => Vec::new(),
        };
        ExternalTransfer {
            protocol,
            direction,
            files,
            values: CommandValues {
                upload_path: self.root.join("up").to_string_lossy().into_owned(),
                ..CommandValues::default()
            },
            paths: &self.paths,
            work_dir: self.root.clone(),
            time_limit,
        }
    }

    fn assert_cleaned_up(&self) {
        assert!(!self.root.join("00drv.log").exists());
        assert!(!self.root.join("00drv.lst").exists());
    }
}

fn tcp_pair() -> Result<(TcpStream, TcpStream), Box<dyn Error>> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let remote = TcpStream::connect(listener.local_addr()?)?;
    let (bbs, _) = listener.accept()?;
    remote.set_read_timeout(Some(Duration::from_secs(30)))?;
    Ok((bbs, remote))
}

/// The caller's terminal program at the far end of the connection.
struct Remote {
    input: Box<dyn Read + Send>,
    output: Box<dyn Write + Send>,
    decoder: Option<TelnetDecoder>,
    pending: VecDeque<u8>,
}

impl Remote {
    fn new(input: Box<dyn Read + Send>, output: Box<dyn Write + Send>, telnet: bool) -> Self {
        Self {
            input,
            output,
            decoder: telnet.then(TelnetDecoder::new),
            pending: VecDeque::new(),
        }
    }

    fn over_tcp(stream: &TcpStream, telnet: bool) -> Result<Self, Box<dyn Error>> {
        Ok(Self::new(
            Box::new(stream.try_clone()?),
            Box::new(stream.try_clone()?),
            telnet,
        ))
    }

    fn send(&mut self, data: &[u8]) -> std::io::Result<()> {
        let mut framed = Vec::new();
        if self.decoder.is_some() {
            escape(data, &mut framed);
        } else {
            framed.extend_from_slice(data);
        }
        self.output.write_all(&framed)?;
        self.output.flush()
    }

    fn byte(&mut self) -> std::io::Result<u8> {
        while self.pending.is_empty() {
            let mut buffer = [0; 4096];
            let count = self.input.read(&mut buffer)?;
            if count == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            let mut data = Vec::new();
            match &mut self.decoder {
                Some(decoder) => decoder.decode(&buffer[..count], &mut data),
                None => data.extend_from_slice(&buffer[..count]),
            }
            self.pending.extend(data);
        }
        self.pending
            .pop_front()
            .ok_or_else(|| std::io::ErrorKind::UnexpectedEof.into())
    }

    fn line(&mut self) -> std::io::Result<String> {
        let mut line = Vec::new();
        loop {
            match self.byte()? {
                b'\n' => return Ok(String::from_utf8_lossy(&line).into_owned()),
                byte => line.push(byte),
            }
        }
    }

    fn receive_files(&mut self) -> std::io::Result<Vec<(String, Vec<u8>)>> {
        let mut files = Vec::new();
        loop {
            let name = self.line()?;
            if name.is_empty() {
                break;
            }
            let length: usize = self.line()?.parse().map_err(std::io::Error::other)?;
            let data = (0..length)
                .map(|_| self.byte())
                .collect::<std::io::Result<_>>()?;
            files.push((name, data));
        }
        self.send(b"ok\n")?;
        Ok(files)
    }

    fn send_files(&mut self, files: &[(String, Vec<u8>)]) -> std::io::Result<String> {
        for (name, data) in files {
            self.send(format!("{name}\n{}\n", data.len()).as_bytes())?;
            self.send(data)?;
        }
        self.send(b"\n")?;
        self.line()
    }
}

fn expected_download(system: &System) -> Vec<LoggedFile> {
    system
        .files
        .iter()
        .map(|(path, _)| LoggedFile {
            direction: Direction::Download,
            name: path.clone(),
            description: None,
        })
        .collect()
}

fn base_names(system: &System) -> Vec<(String, Vec<u8>)> {
    system
        .files
        .iter()
        .map(|(path, data)| {
            let name = Path::new(path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            (name.unwrap_or_default(), data.clone())
        })
        .collect()
}

fn assert_success(report: &TransferReport, io: ProtocolIo) {
    assert_eq!(report.io, io, "{report:?}");
    assert_eq!(report.exit_code, Some(0), "{report:?}");
    assert!(!report.timed_out && !report.caller_hung_up, "{report:?}");
}

#[test]
fn telnet_socket_is_handed_to_socket_mode_programs() -> TestResult {
    let system = system()?;
    let protocol = protocol(true);
    let (bbs, remote) = tcp_pair()?;
    let mut caller = Remote::over_tcp(&remote, true)?;
    let receiver = std::thread::spawn(move || caller.receive_files());

    let report = system
        .transfer(&protocol, Direction::Download, Duration::from_secs(30))
        .run(CallerLink::Socket {
            stream: &bbs,
            telnet: true,
        })?;

    assert_success(&report, ProtocolIo::Socket);
    assert_eq!(
        receiver.join().map_err(|_| "remote panicked")??,
        base_names(&system)
    );
    assert_eq!(report.files, expected_download(&system));
    system.assert_cleaned_up();

    // The connection still belongs to the BBS afterwards.
    (&bbs).write_all(b"back\n")?;
    let mut caller = Remote::over_tcp(&remote, true)?;
    assert_eq!(caller.line()?, "back");
    Ok(())
}

#[test]
fn stdio_mode_uploads_are_eight_bit_clean_over_raw_and_telnet_sockets() -> TestResult {
    for telnet in [false, true] {
        let system = system()?;
        let protocol = protocol(false);
        let (bbs, remote) = tcp_pair()?;
        let mut caller = Remote::over_tcp(&remote, telnet)?;
        let files = base_names(&system);
        let to_send = files.clone();
        let sender = std::thread::spawn(move || caller.send_files(&to_send));

        let report = system
            .transfer(&protocol, Direction::Upload, Duration::from_secs(30))
            .run(CallerLink::Socket {
                stream: &bbs,
                telnet,
            })?;

        assert_success(&report, ProtocolIo::Stdio);
        assert_eq!(sender.join().map_err(|_| "remote panicked")??, "ok");
        let names: Vec<_> = report.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["all.bin", "note.txt"], "telnet={telnet}");
        assert!(
            report
                .files
                .iter()
                .all(|file| file.direction == Direction::Upload)
        );
        for (name, data) in &files {
            let received = std::fs::read(system.root.join("up").join(name))?;
            assert_eq!(received, *data, "telnet={telnet}");
        }
        system.assert_cleaned_up();
    }
    Ok(())
}

struct ChannelWriter(Sender<Vec<u8>>);

impl Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0
            .send(data.to_vec())
            .map_err(|_| std::io::ErrorKind::BrokenPipe)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct ChannelReader {
    chunks: Receiver<Vec<u8>>,
    pending: VecDeque<u8>,
}

impl Read for ChannelReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.pending.is_empty() {
            let chunk = self
                .chunks
                .recv_timeout(Duration::from_secs(30))
                .map_err(|_| std::io::ErrorKind::UnexpectedEof)?;
            self.pending.extend(chunk);
        }
        let count = self.pending.len().min(buffer.len());
        for (slot, byte) in buffer.iter_mut().zip(self.pending.drain(..count)) {
            *slot = byte;
        }
        Ok(count)
    }
}

#[test]
fn channel_callers_are_bridged_to_socket_mode_programs() -> TestResult {
    let system = system()?;
    let protocol = protocol(true);
    let (to_bbs, mut bbs_input) = channel();
    let (bbs_output, from_bbs) = channel();
    let mut caller = Remote::new(
        Box::new(ChannelReader {
            chunks: from_bbs,
            pending: VecDeque::new(),
        }),
        Box::new(ChannelWriter(to_bbs)),
        false,
    );
    // The caller stays connected: returning it keeps its sender alive until joined.
    let remote_end =
        std::thread::spawn(move || caller.receive_files().map(|files| (files, caller)));
    let mut output = ChannelWriter(bbs_output);

    let report = system
        .transfer(&protocol, Direction::Download, Duration::from_secs(30))
        .run(CallerLink::Channel {
            input: &mut bbs_input,
            output: &mut output,
            telnet: false,
        })?;

    assert_success(&report, ProtocolIo::Socket);
    let (received, _caller) = remote_end.join().map_err(|_| "remote panicked")??;
    assert_eq!(received, base_names(&system));
    assert_eq!(report.files, expected_download(&system));
    system.assert_cleaned_up();
    Ok(())
}

#[test]
fn time_limit_and_hang_up_stop_the_program() -> TestResult {
    let system = system()?;
    let mut protocol = protocol(true);
    protocol.download_command = Some(format!("\"{DRIVER}\" %P hang"));
    let (bbs, _remote) = tcp_pair()?;
    let started = Instant::now();
    let report = system
        .transfer(&protocol, Direction::Download, Duration::from_millis(500))
        .run(CallerLink::Socket {
            stream: &bbs,
            telnet: true,
        })?;
    assert!(report.timed_out && report.files.is_empty(), "{report:?}");
    assert!(started.elapsed() < Duration::from_secs(20));
    // Nothing was confirmed, so the control file is kept for inspection, as in Maximus.
    assert!(system.root.join("00drv.lst").exists());

    protocol.download_command = Some(format!("\"{DRIVER}\" - hang"));
    let (to_bbs, mut bbs_input) = channel::<Vec<u8>>();
    drop(to_bbs);
    let mut output = std::io::sink();
    let report = system
        .transfer(&protocol, Direction::Download, Duration::from_secs(30))
        .run(CallerLink::Channel {
            input: &mut bbs_input,
            output: &mut output,
            telnet: false,
        })?;
    assert!(report.caller_hung_up && !report.timed_out, "{report:?}");
    assert!(started.elapsed() < Duration::from_secs(20));
    Ok(())
}

#[test]
fn missing_command_is_an_error() -> TestResult {
    let system = system()?;
    let mut protocol = protocol(true);
    protocol.upload_command = None;
    let (bbs, _remote) = tcp_pair()?;
    let result = system
        .transfer(&protocol, Direction::Upload, Duration::from_secs(5))
        .run(CallerLink::Socket {
            stream: &bbs,
            telnet: true,
        });
    assert!(matches!(
        result,
        Err(TransferError::NoCommand(_, Direction::Upload))
    ));
    Ok(())
}
