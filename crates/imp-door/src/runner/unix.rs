#![allow(unsafe_code)]

use std::fs::File;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::pin::Pin;
use std::process::{Command, ExitStatus};
use std::task::{Context, Poll, ready};

use tokio::io::{self as async_io, AsyncRead, AsyncWrite, ReadBuf, unix::AsyncFd};
use tokio::process::Child;

use super::Console;

pub(super) fn terminal(
    mut command: Command,
    console: Console<'_>,
) -> io::Result<(Process, impl AsyncRead, impl AsyncWrite)> {
    let (master, slave) = open_terminal(console.size)?;
    // SAFETY: File owns the nonblocking master and its fd is stable while registered.
    let display = Terminal(unsafe { AsyncFd::register(File::from(master))? });
    command
        .stdin(slave.try_clone()?)
        .stdout(slave)
        .stderr(std::process::Stdio::null())
        .env("TERM", "xterm");
    // SAFETY: the child performs only async-signal-safe syscalls before exec.
    unsafe {
        command.pre_exec(|| {
            check(libc::setsid())?;
            check(libc::ioctl(0, libc::TIOCSCTTY, 0))?;
            Ok(())
        });
    }
    let child = spawn(command)?;
    let (read, write) = async_io::split(display);
    Ok((child, read, write))
}

pub(super) fn socket_handle(socket: &TcpStream) -> io::Result<usize> {
    usize::try_from(socket.as_raw_fd()).map_err(io::Error::other)
}

pub(super) fn headless(mut command: Command) -> io::Result<Process> {
    use std::process::Stdio;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and creates the supervised process group.
    unsafe {
        command.pre_exec(|| check(libc::setsid()).map(|_| ()));
    }
    spawn(command)
}

pub(super) fn socket(mut command: Command, socket: TcpStream) -> io::Result<(Process, TcpStream)> {
    let fd = socket.as_raw_fd();
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: these are async-signal-safe syscalls; inheritance changes only in the child.
    unsafe {
        command.pre_exec(move || {
            check(libc::setsid())?;
            let flags = check(libc::fcntl(fd, libc::F_GETFD))?;
            check(libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC))?;
            Ok(())
        });
    }
    Ok((spawn(command)?, socket))
}

fn spawn(command: Command) -> io::Result<Process> {
    let child = {
        let _launch = imp_core::process::spawn_guard()?;
        tokio::process::Command::from(command)
            .kill_on_drop(true)
            .spawn()?
    };
    let pid = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .ok_or_else(|| io::Error::other("door PID is unavailable"))?;
    Ok(Process {
        child,
        group: Some(pid),
    })
}

fn open_terminal((cols, rows): (u16, u16)) -> io::Result<(OwnedFd, OwnedFd)> {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    let mut name = [0; 256];
    // SAFETY: every returned fd is owned exactly once. The slave name buffer
    // and both ioctl structures are fully initialized before use.
    unsafe {
        let master = OwnedFd::from_raw_fd(check(libc::posix_openpt(flags | libc::O_NONBLOCK))?);
        let fd = master.as_raw_fd();
        check(libc::grantpt(fd))?;
        check(libc::unlockpt(fd))?;
        let result = libc::ptsname_r(fd, name.as_mut_ptr(), name.len());
        if result != 0 {
            return Err(io::Error::from_raw_os_error(result));
        }
        let slave = OwnedFd::from_raw_fd(check(libc::open(name.as_ptr(), flags))?);
        let mut attrs = std::mem::MaybeUninit::uninit();
        check(libc::tcgetattr(slave.as_raw_fd(), attrs.as_mut_ptr()))?;
        let mut attrs = attrs.assume_init();
        libc::cfmakeraw(&raw mut attrs);
        check(libc::tcsetattr(
            slave.as_raw_fd(),
            libc::TCSANOW,
            &raw const attrs,
        ))?;
        let size = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        check(libc::ioctl(fd, libc::TIOCSWINSZ, &raw const size))?;
        Ok((master, slave))
    }
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

pub(super) struct Process {
    child: Child,
    group: Option<i32>,
}

impl Process {
    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if let Some(group) = self.group {
            // SAFETY: siginfo is writable and waitid does not reap the leader.
            unsafe {
                let mut info = std::mem::zeroed::<libc::siginfo_t>();
                check(libc::waitid(
                    libc::P_PID,
                    group.unsigned_abs(),
                    &raw mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                ))?;
                if info.si_pid() == 0 {
                    return Ok(None);
                }
            }
            self.terminate()?;
        }
        self.child.try_wait()
    }

    pub(super) fn terminate(&mut self) -> io::Result<()> {
        if let Some(group) = self.group {
            // SAFETY: the unreaped child still owns this process-group ID.
            if let Err(error) = check(unsafe { libc::kill(-group, libc::SIGKILL) })
                && error.raw_os_error() != Some(libc::ESRCH)
            {
                return Err(error);
            }
            self.group = None;
        }
        Ok(())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if let Err(error) = self.terminate() {
            tracing::warn!(%error, "could not terminate door group");
        }
    }
}

struct Terminal(AsyncFd<File>);

impl AsyncRead for Terminal {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            let mut ready = ready!(self.0.poll_read_ready(cx))?;
            match ready.try_io(|fd| fd.get_ref().read(buf.initialize_unfilled())) {
                Ok(Ok(count)) => {
                    buf.advance(count);
                    return Poll::Ready(Ok(()));
                }
                // Linux PTYs signal that the last slave closed with EIO.
                Ok(Err(error)) if error.raw_os_error() == Some(libc::EIO) => {
                    return Poll::Ready(Ok(()));
                }
                Ok(Err(error)) => return Poll::Ready(Err(error)),
                Err(_) => {}
            }
        }
    }
}

impl AsyncWrite for Terminal {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        loop {
            let mut ready = ready!(self.0.poll_write_ready(cx))?;
            if let Ok(result) = ready.try_io(|fd| fd.get_ref().write(buf)) {
                return Poll::Ready(result.map_err(|error| {
                    if error.raw_os_error() == Some(libc::EIO) {
                        io::ErrorKind::BrokenPipe.into()
                    } else {
                        error
                    }
                }));
            }
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
