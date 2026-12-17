//! Native socket acceptance checks for the test door only.
#![allow(unsafe_code)]

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::net::TcpStream;

pub(super) fn run(args: &mut impl Iterator<Item = OsString>) -> io::Result<()> {
    let path = args
        .next()
        .ok_or_else(|| io::Error::other("missing drop path"))?;
    let content = std::fs::read_to_string(path)?;
    let mut lines = content.lines();
    let first = lines.next().unwrap_or_default();
    let (telnet, handle) = match first {
        "2" => (true, lines.next()),
        "1.0" if lines.next() == Some("socket") => (false, lines.next()),
        "[file]" => (
            content.contains("\r\nCOMM_TYPE=telnet\r\n"),
            lines.find_map(|line| line.strip_prefix("COMM_HANDLE=")),
        ),
        _ => return Err(io::Error::other("unexpected drop format or I/O")),
    };
    let handle: usize = handle
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| io::Error::other("missing socket"))?;
    let check = args.next();
    let foreign = check.as_ref().and_then(|v| v.to_str()?.parse().ok());
    // Rust initializes WinSock when first creating a socket in this process.
    #[cfg(windows)]
    drop(std::net::TcpListener::bind((
        std::net::Ipv4Addr::LOCALHOST,
        0,
    ))?);
    if foreign.is_some_and(is_socket) {
        return Err(io::Error::other(
            "another invocation's socket was inherited",
        ));
    }
    if !is_socket(handle) {
        return Err(io::Error::other("drop file handle is not an open socket"));
    }
    let mut socket = inherited_socket(handle)?;
    if check.as_deref().is_some_and(|arg| arg == "--ready") {
        socket.write_all(b"door ready\r\n")?;
    }
    let mut input = [0; 4];
    let expected = if telnet {
        b"P\0\xff\xff".as_slice()
    } else {
        b"P\0\xff"
    };
    socket.read_exact(&mut input[..expected.len()])?;
    if &input[..expected.len()] != expected {
        return Err(io::Error::other("unexpected bytes on door socket"));
    }
    if telnet {
        socket.write_all(b"\xff\xfb\x03R\0\xff\xff")
    } else {
        socket.write_all(b"R\0\xff")
    }
}

#[cfg(unix)]
fn is_socket(handle: usize) -> bool {
    let Ok(handle) = i32::try_from(handle) else {
        return false;
    };
    let mut value: libc::c_int = 0;
    let Ok(mut size) = libc::socklen_t::try_from(size_of_val(&value)) else {
        return false;
    };
    // SAFETY: getsockopt handles invalid fds; payload and length pointers are valid.
    unsafe {
        libc::getsockopt(
            handle,
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&raw mut value).cast(),
            &raw mut size,
        ) == 0
    }
}

#[cfg(windows)]
fn is_socket(handle: usize) -> bool {
    use windows_sys::Win32::Networking::WinSock::{SO_TYPE, SOL_SOCKET, getsockopt};
    let mut value = 0i32;
    let Ok(mut size) = i32::try_from(size_of_val(&value)) else {
        return false;
    };
    // SAFETY: getsockopt handles invalid sockets; payload and length pointers are valid.
    unsafe {
        getsockopt(
            handle,
            SOL_SOCKET,
            SO_TYPE,
            (&raw mut value).cast(),
            &raw mut size,
        ) == 0
    }
}

#[cfg(unix)]
fn inherited_socket(handle: usize) -> io::Result<TcpStream> {
    use std::os::fd::FromRawFd;
    let handle = i32::try_from(handle).map_err(io::Error::other)?;
    // SAFETY: run verified this is the open socket inherited exclusively by this fixture.
    Ok(unsafe { TcpStream::from_raw_fd(handle) })
}

#[cfg(windows)]
fn inherited_socket(handle: usize) -> io::Result<TcpStream> {
    use std::os::windows::io::{FromRawSocket, RawSocket};
    let handle = RawSocket::try_from(handle).map_err(io::Error::other)?;
    // SAFETY: run verified this is the open socket inherited exclusively by this fixture.
    Ok(unsafe { TcpStream::from_raw_socket(handle) })
}
