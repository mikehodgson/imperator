//! A tiny external transfer protocol for the `max-xfer` end-to-end tests.
//!
//! ```text
//! max-xfer-testdriver <socket-handle | -> send @<list-file>
//! max-xfer-testdriver <socket-handle | -> recv <directory>
//! max-xfer-testdriver <socket-handle | -> hang
//! ```
//!
//! With a socket handle it adopts the inherited Telnet socket, as SEXYZ does; with `-` it
//! uses raw standard input and output. Files travel as `name\n`, `length\n`, then the bytes,
//! ending with an empty name, and the receiver answers `ok\n`. Each file is logged to
//! `DSZLOG` in DSZ style (`z` sent, `Z` received; the path is word 10).

#![allow(
    unsafe_code,
    reason = "adopts the socket handle inherited from the BBS, exactly as socket-mode drivers do"
)]

use std::collections::VecDeque;
use std::error::Error;
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

use max_xfer::telnet::{TelnetDecoder, escape};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("testdriver: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (handle, action, target, receive) = match args.as_slice() {
        [handle, action] => (handle, action.as_str(), "", ""),
        [handle, action, target] => (handle, action.as_str(), target.as_str(), ""),
        [handle, action, target, receive] if action == "exchange" => {
            (handle, action.as_str(), target.as_str(), receive.as_str())
        }
        _ => return Err("usage: max-xfer-testdriver <handle|-> send|recv|hang [target]".into()),
    };
    let log = std::env::var_os("DSZLOG").ok_or("DSZLOG is not set")?;
    let mut link = if handle == "-" {
        Link::new(
            Box::new(std::io::stdin()),
            Box::new(std::io::stdout()),
            false,
        )
    } else {
        let socket = adopt(handle.parse()?)?;
        Link::new(Box::new(socket.try_clone()?), Box::new(socket), true)
    };
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?;
    match action {
        "send" | "exchange" => {
            let list = std::fs::read_to_string(target.trim_start_matches('@'))?;
            let exchange = action == "exchange";
            if exchange && !list.starts_with("Port ") {
                return Err("missing Opus control header".into());
            }
            for path in list.lines().filter(|line| !line.trim().is_empty()) {
                if exchange
                    && ["Port ", "Baud ", "Time ", "Uploads ", "Downloads "]
                        .iter()
                        .any(|header| path.starts_with(header))
                {
                    continue;
                }
                let data = std::fs::read(path)?;
                let name = Path::new(path)
                    .file_name()
                    .ok_or("bad path")?
                    .to_string_lossy();
                link.send(format!("{name}\n{}\n", data.len()).as_bytes())?;
                link.send(&data)?;
                if !exchange || !name.starts_with("NOLOG") {
                    writeln!(
                        log,
                        "{}",
                        dsz_line('z', data.len(), if exchange { &name } else { path })
                    )?;
                }
            }
            link.send(b"\n")?;
            if link.line()? != "ok" {
                return Err("receiver did not acknowledge".into());
            }
            if exchange {
                receive_files(&mut link, &mut log, receive, true)?;
            }
        }
        "recv" | "recv-menu" => receive_files(&mut link, &mut log, target, action == "recv-menu")?,
        "hang" => std::thread::sleep(std::time::Duration::from_secs(60)),
        _ => return Err(format!("unknown action `{action}`").into()),
    }
    Ok(())
}

fn receive_files(link: &mut Link, log: &mut impl Write, target: &str, menu: bool) -> Result<()> {
    let mut fail = false;
    loop {
        let name = link.line()?;
        if name.is_empty() {
            break;
        }
        if !max_xfer::zmodem::safe_name(&name) {
            return Err("unsafe fixture filename".into());
        }
        let length: usize = link.line()?.parse()?;
        let data = link.bytes(length)?;
        let path = Path::new(target).join(&name);
        std::fs::write(&path, data)?;
        if menu {
            if !name.starts_with("NOLOG") {
                writeln!(
                    log,
                    "{} Confirmed in protocol log",
                    dsz_line('Z', length, &name)
                )?;
            }
            fail |= name == "ERROR.DAT";
        } else {
            writeln!(log, "{}", dsz_line('Z', length, &path.to_string_lossy()))?;
        }
    }
    link.send(b"ok\n")?;
    if fail {
        return Err("fixture exit failure".into());
    }
    Ok(())
}
fn dsz_line(letter: char, length: usize, path: &str) -> String {
    format!("{letter} {length:6} 38400 bps 3840 cps   0 errors     0 1024 {path} -1")
}

struct Link {
    input: Box<dyn Read>,
    output: Box<dyn Write>,
    decoder: Option<TelnetDecoder>,
    pending: VecDeque<u8>,
}

impl Link {
    fn new(input: Box<dyn Read>, output: Box<dyn Write>, telnet: bool) -> Self {
        Self {
            input,
            output,
            decoder: telnet.then(TelnetDecoder::new),
            pending: VecDeque::new(),
        }
    }

    fn send(&mut self, data: &[u8]) -> Result<()> {
        if self.decoder.is_some() {
            let mut framed = Vec::new();
            escape(data, &mut framed);
            self.output.write_all(&framed)?;
        } else {
            self.output.write_all(data)?;
        }
        self.output.flush()?;
        Ok(())
    }

    fn byte(&mut self) -> Result<u8> {
        while self.pending.is_empty() {
            let mut buffer = [0; 4096];
            let count = self.input.read(&mut buffer)?;
            if count == 0 {
                return Err("connection closed".into());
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
            .ok_or_else(|| "connection closed".into())
    }

    fn bytes(&mut self, count: usize) -> Result<Vec<u8>> {
        (0..count).map(|_| self.byte()).collect()
    }

    fn line(&mut self) -> Result<String> {
        let mut line = Vec::new();
        loop {
            match self.byte()? {
                b'\n' => return Ok(String::from_utf8(line)?),
                byte => line.push(byte),
            }
        }
    }
}

#[cfg(unix)]
#[allow(
    clippy::unnecessary_wraps,
    reason = "matches the Windows version, which can fail"
)]
fn adopt(handle: i32) -> Result<std::net::TcpStream> {
    use std::os::fd::FromRawFd;
    // SAFETY: the BBS passes the number of a connected socket it made inheritable for this
    // process; nothing else in this process uses that descriptor.
    Ok(unsafe { std::net::TcpStream::from_raw_fd(handle) })
}

#[cfg(windows)]
fn adopt(handle: u64) -> Result<std::net::TcpStream> {
    use std::os::windows::io::FromRawSocket;
    // Creating any socket initialises Winsock for this process.
    drop(std::net::UdpSocket::bind(("127.0.0.1", 0))?);
    // SAFETY: the BBS passes the handle of a connected socket it made inheritable for this
    // process; nothing else in this process uses that handle.
    Ok(unsafe { std::net::TcpStream::from_raw_socket(handle) })
}
