//! DOSBox-X invocation with fixed guest drives and a private workspace.

use std::fs;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::num::{NonZeroU8, NonZeroU32};
use std::path::{Path, PathBuf};
use std::process::Command;

use tokio::io::{AsyncRead, AsyncWrite};

use crate::dropfile::DropFile;
use crate::runner::{self, Limits, Outcome};

/// Default virtual UART speed, also used by the supported guest FOSSIL driver.
pub const RATE: NonZeroU32 = NonZeroU32::new(38_400).unwrap();
const CONFIG: &str = "MAXDOOR.CONF";
const DONE: &str = "MAXDONE.OK";
const FOSSIL: &str = "MAXFOSS.EXE";

/// Filename as seen through the guest's invocation-workspace drive.
///
/// # Errors
///
/// Returns an error if the drop file has no UTF-8 filename.
pub fn guest_drop(file: &DropFile) -> io::Result<String> {
    let name = file
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("invalid guest drop filename"))?;
    Ok(format!("D:\\{name}"))
}

/// Prepared DOSBox-X command and its DOS-side completion marker.
pub struct Launch {
    command: Command,
    done: PathBuf,
    listener: TcpListener,
    file: DropFile,
}

/// Resolved host tools and guest command for one invocation.
#[derive(Clone, Copy)]
pub struct Guest<'a> {
    /// Sysop-installed DOSBox-X executable.
    pub emulator: &'a Path,
    /// Persistent directory mounted as C:.
    pub game: &'a Path,
    /// WWIVFOSS executable to load, if this door needs FOSSIL.
    pub fossil: Option<&'a Path>,
    /// Virtual COM port, one-based.
    pub port: NonZeroU8,
    /// Relative guest program on C:.
    pub program: &'a str,
    /// Expanded guest arguments.
    pub args: &'a [String],
}

impl Launch {
    /// Writes a standalone configuration in the drop file's private directory.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid path, drive layout, or DOS command,
    /// or if the private configuration cannot be written.
    pub fn prepare(guest: Guest<'_>, file: DropFile) -> io::Result<Self> {
        let Guest {
            emulator,
            game,
            fossil,
            port,
            program,
            args,
        } = guest;
        let workspace = file
            .path()
            .parent()
            .ok_or_else(|| invalid("missing DOS door workspace"))?
            .canonicalize()?;
        if !game.is_dir() || workspace.starts_with(game) || game.starts_with(&workspace) {
            return Err(invalid(
                "DOS door data and node workspace need separate directories",
            ));
        }
        if !emulator.is_file() || port.get() > 4 {
            return Err(invalid("invalid DOSBox-X executable or COM port"));
        }
        let game_mount = mount_path(game)?;
        let node_mount = mount_path(&workspace)?;
        let invocation = guest_command(program, args)?;
        let drop = guest_drop(&file)?;
        let driver = if let Some(fossil) = fossil {
            if !fossil.is_file() {
                return Err(invalid("WWIVFOSS path must be a DOS executable file"));
            }
            fs::copy(fossil, workspace.join(FOSSIL))?;
            format!("D:\\{FOSSIL} -L -P{port} -E-\nif errorlevel 1 goto finished\n")
        } else {
            String::new()
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let endpoint = listener.local_addr()?.port();
        let config = format!(
            "[sdl]\noutput=surface\n[dosbox]\nquit warning=false\n\
             [mixer]\nnosound=true\n[midi]\nmpu401=none\nmididevice=none\n\
             [serial]\nserial1=disabled\nserial2=disabled\nserial3=disabled\nserial4=disabled\n\
             serial{port}=nullmodem server:127.0.0.1 port:{endpoint} transparent:1 telnet:0\n\
             [autoexec]\n@echo off\n\
             mount c \"{game_mount}\"\nmount d \"{node_mount}\"\n\
             if not exist {drop} goto finished\n\
             c:\n{driver}call {invocation}\nif errorlevel 1 goto finished\n\
             echo OK>D:\\{DONE}\n:finished\nexit\n",
        );
        fs::write(workspace.join(CONFIG), config)?;
        let mut command = Command::new(emulator);
        command
            .args(["-conf", CONFIG, "-nogui", "-nomenu", "-fastlaunch"])
            .current_dir(&workspace)
            .env("SDL_VIDEODRIVER", "dummy")
            .env("SDL_AUDIODRIVER", "dummy");
        Ok(Self {
            command,
            done: workspace.join(DONE),
            listener,
            file,
        })
    }

    /// Runs the prepared emulator until it exits or the call expires.
    ///
    /// # Errors
    ///
    /// Returns an error if the emulator could not run, or if it exits cleanly
    /// without the guest command reaching its completion marker.
    pub async fn run(
        self,
        caller_in: &mut (impl AsyncRead + Unpin),
        caller_out: &mut (impl AsyncWrite + Unpin),
        limits: Limits,
    ) -> io::Result<Outcome> {
        let listener = tokio::net::TcpListener::from_std(self.listener)?;
        let (outcome, _file) = runner::serial(
            self.command,
            listener,
            self.file,
            caller_in,
            caller_out,
            limits,
        )
        .await?;
        if matches!(outcome, Outcome::Exit(status) if status.success()) {
            let done = tokio::task::spawn_blocking(move || fs::read(self.done)).await?;
            if done.as_deref().is_ok_and(|bytes| bytes.starts_with(b"OK")) {
                return Ok(outcome);
            }
            if let Err(error) = done
                && error.kind() != io::ErrorKind::NotFound
            {
                return Err(error);
            }
            return Err(io::Error::other(
                "DOSBox-X did not complete the guest command",
            ));
        }
        Ok(outcome)
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn mount_path(path: &Path) -> io::Result<String> {
    let path = path
        .to_str()
        .ok_or_else(|| invalid("DOSBox-X mount path is not UTF-8"))?;
    let path = if cfg!(windows) {
        if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else {
            path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
        }
    } else {
        path.to_owned()
    };
    if path
        .chars()
        .any(|c| c.is_control() || "\"%&|<>".contains(c))
    {
        return Err(invalid("DOSBox-X mount path contains DOS command syntax"));
    }
    Ok(path)
}

fn guest_command(program: &str, args: &[String]) -> io::Result<String> {
    let program = program.replace('/', "\\");
    let mut parts = program.split('\\');
    let valid_part = |part: &str| {
        let (stem, ext) = part.split_once('.').unwrap_or((part, ""));
        !stem.is_empty()
            && stem.len() <= 8
            && ext.len() <= 3
            && stem
                .bytes()
                .chain(ext.bytes())
                .all(|b| b.is_ascii_alphanumeric() || b"-_~".contains(&b))
    };
    if !parts.all(valid_part)
        || ![".EXE", ".COM", ".BAT"]
            .iter()
            .any(|ext| program.to_ascii_uppercase().ends_with(ext))
    {
        return Err(invalid(
            "expected a relative DOS 8.3 .EXE, .COM, or .BAT path",
        ));
    }
    let mut invocation = format!("C:\\{program}");
    for arg in args {
        if !arg.is_ascii() || arg.chars().any(|c| c.is_control() || "\"%&|<>".contains(c)) {
            return Err(invalid("DOS door argument contains unsupported characters"));
        }
        invocation.push(' ');
        if arg.is_empty() || arg.contains(' ') {
            invocation.push('"');
            invocation.push_str(arg);
            invocation.push('"');
        } else {
            invocation.push_str(arg);
        }
    }
    if invocation.len() > 126 {
        return Err(invalid("DOS door command exceeds 126 bytes"));
    }
    Ok(invocation)
}
