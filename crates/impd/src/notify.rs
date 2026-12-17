use std::{
    ffi::OsStr,
    io,
    os::{
        linux::net::SocketAddrExt as _,
        unix::{
            ffi::OsStrExt as _,
            net::{SocketAddr, UnixDatagram},
        },
    },
    path::Path,
};

pub(super) fn systemd(state: &[u8]) -> io::Result<()> {
    let Some(address) = std::env::var_os("NOTIFY_SOCKET") else {
        return Ok(());
    };
    send(&address, state)
}

fn send(target: &OsStr, state: &[u8]) -> io::Result<()> {
    let addr = if let Some(name) = target
        .as_bytes()
        .strip_prefix(b"@")
        .filter(|name| !name.is_empty())
    {
        SocketAddr::from_abstract_name(name)?
    } else {
        let path = Path::new(target);
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "NOTIFY_SOCKET must be an absolute path or abstract socket",
            ));
        }
        SocketAddr::from_pathname(path)?
    };
    let written = UnixDatagram::unbound()?.send_to_addr(state, &addr)?;
    if written != state.len() {
        return Err(io::Error::new(
            io::ErrorKind::WriteZero,
            "incomplete systemd notification",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsString, os::unix::ffi::OsStringExt as _, time::Duration};

    #[test]
    fn notifies_filesystem_and_abstract_sockets() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("notify");
        let name = format!("imperator-test-{}", std::process::id());
        let abstract_socket = SocketAddr::from_abstract_name(name.as_bytes())?;
        for (socket, address) in [
            (UnixDatagram::bind(&file)?, file.into_os_string()),
            (
                UnixDatagram::bind_addr(&abstract_socket)?,
                OsString::from_vec(format!("@{name}").into_bytes()),
            ),
        ] {
            socket.set_read_timeout(Some(Duration::from_secs(2)))?;
            send(&address, b"READY=1")?;
            let mut datagram = [0; 32];
            let length = socket.recv(&mut datagram)?;
            assert_eq!(&datagram[..length], b"READY=1");
        }
        assert_eq!(
            send(OsStr::new("relative"), b"READY=1")
                .err()
                .map(|error| error.kind()),
            Some(io::ErrorKind::InvalidInput)
        );
        Ok(())
    }
}
