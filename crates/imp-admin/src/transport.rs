//! OS-local admin endpoint names, secure listeners, and client connections.

#[cfg(windows)]
use std::hash::{Hash, Hasher};
use std::io;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// A local admin endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// Unix domain socket.
    #[cfg(unix)]
    Unix(PathBuf),
    /// Windows named pipe.
    #[cfg(windows)]
    WindowsPipe(String),
}

impl Endpoint {
    /// Resolves the endpoint for a system directory and optional
    /// `Admin Socket` setting.
    ///
    /// A relative Unix socket path is relative to the system directory. On
    /// Windows, a full `\\\\.\\pipe\\...` name is used as-is; other setting
    /// values are folded into a deterministic per-system pipe name.
    ///
    /// # Errors
    ///
    /// Returns an error if `system_dir` does not exist or cannot be resolved.
    pub fn for_system(system_dir: &Path, configured: Option<&str>) -> io::Result<Self> {
        let system_dir = std::fs::canonicalize(system_dir)?;
        #[cfg(unix)]
        {
            let path = configured.map_or_else(|| PathBuf::from("imp-admin.sock"), PathBuf::from);
            Ok(Self::Unix(if path.is_absolute() {
                path
            } else {
                system_dir.join(path)
            }))
        }
        #[cfg(windows)]
        {
            let prefix = r"\\.\pipe\";
            if let Some(name) = configured.filter(|name| name.starts_with(prefix)) {
                return Ok(Self::WindowsPipe(name.to_owned()));
            }
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            system_dir
                .to_string_lossy()
                .to_lowercase()
                .hash(&mut hasher);
            configured.unwrap_or_default().hash(&mut hasher);
            Ok(Self::WindowsPipe(format!(
                "{prefix}imperator-v4-{:016x}",
                hasher.finish()
            )))
        }
    }

    /// Returns the local endpoint address as a user-facing string.
    #[must_use]
    pub fn address(&self) -> String {
        match self {
            #[cfg(unix)]
            Self::Unix(path) => path.display().to_string(),
            #[cfg(windows)]
            Self::WindowsPipe(name) => name.clone(),
        }
    }
}

/// A connected admin client or server stream.
#[derive(Debug)]
pub enum AdminStream {
    /// Unix domain socket stream.
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
    /// Windows named pipe stream.
    #[cfg(windows)]
    Windows(tokio::net::windows::named_pipe::NamedPipeClient),
    /// Windows named pipe server instance.
    #[cfg(windows)]
    WindowsServer(tokio::net::windows::named_pipe::NamedPipeServer),
}

impl AsyncRead for AdminStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            #[cfg(unix)]
            Self::Unix(stream) => Pin::new(stream).poll_read(cx, buffer),
            #[cfg(windows)]
            Self::Windows(stream) => Pin::new(stream).poll_read(cx, buffer),
            #[cfg(windows)]
            Self::WindowsServer(stream) => Pin::new(stream).poll_read(cx, buffer),
        }
    }
}

impl AsyncWrite for AdminStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            #[cfg(unix)]
            Self::Unix(stream) => Pin::new(stream).poll_write(cx, buffer),
            #[cfg(windows)]
            Self::Windows(stream) => Pin::new(stream).poll_write(cx, buffer),
            #[cfg(windows)]
            Self::WindowsServer(stream) => Pin::new(stream).poll_write(cx, buffer),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            #[cfg(unix)]
            Self::Unix(stream) => Pin::new(stream).poll_flush(cx),
            #[cfg(windows)]
            Self::Windows(stream) => Pin::new(stream).poll_flush(cx),
            #[cfg(windows)]
            Self::WindowsServer(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            #[cfg(unix)]
            Self::Unix(stream) => Pin::new(stream).poll_shutdown(cx),
            #[cfg(windows)]
            Self::Windows(stream) => Pin::new(stream).poll_shutdown(cx),
            #[cfg(windows)]
            Self::WindowsServer(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

/// An admin server listener.
#[derive(Debug)]
pub struct AdminListener {
    inner: Listener,
}

#[derive(Debug)]
enum Listener {
    #[cfg(unix)]
    Unix {
        listener: tokio::net::UnixListener,
        path: PathBuf,
    },
    #[cfg(windows)]
    Windows {
        name: String,
        current: tokio::net::windows::named_pipe::NamedPipeServer,
        allow_administrators: bool,
    },
}

impl AdminListener {
    /// Binds an endpoint with the default account-private permissions.
    ///
    /// Unix sockets are set to mode 0600. Windows pipes use a protected DACL
    /// granting full access to the pipe owner and `LocalSystem`, and reject
    /// remote clients.
    ///
    /// # Errors
    ///
    /// Returns an error if binding the endpoint or applying its permissions
    /// fails.
    pub fn bind(endpoint: &Endpoint) -> io::Result<Self> {
        match endpoint {
            #[cfg(unix)]
            Endpoint::Unix(path) => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let listener = tokio::net::UnixListener::bind(path)?;
                let result = std::fs::set_permissions(
                    path,
                    std::os::unix::fs::PermissionsExt::from_mode(0o600),
                );
                if let Err(error) = result {
                    drop(listener);
                    let _ = std::fs::remove_file(path);
                    return Err(error);
                }
                Ok(Self {
                    inner: Listener::Unix {
                        listener,
                        path: path.clone(),
                    },
                })
            }
            #[cfg(windows)]
            Endpoint::WindowsPipe(name) => Self::bind_windows(name, false),
        }
    }

    /// Binds a local Windows service pipe, also allowing elevated administrators.
    ///
    /// # Errors
    ///
    /// Returns an error if the protected pipe cannot be created.
    #[cfg(windows)]
    pub fn bind_windows_service(endpoint: &Endpoint) -> io::Result<Self> {
        let Endpoint::WindowsPipe(name) = endpoint;
        Self::bind_windows(name, true)
    }

    #[cfg(windows)]
    fn bind_windows(name: &str, allow_administrators: bool) -> io::Result<Self> {
        Ok(Self {
            inner: Listener::Windows {
                name: name.to_owned(),
                current: windows::create_pipe(name, true, allow_administrators)?,
                allow_administrators,
            },
        })
    }

    /// Accepts the next local admin client.
    ///
    /// # Errors
    ///
    /// Returns an error if the local endpoint fails.
    pub async fn accept(&mut self) -> io::Result<AdminStream> {
        match &mut self.inner {
            #[cfg(unix)]
            Listener::Unix { listener, .. } => {
                let (stream, _) = listener.accept().await?;
                Ok(AdminStream::Unix(stream))
            }
            #[cfg(windows)]
            Listener::Windows {
                name,
                current,
                allow_administrators,
            } => {
                let next = windows::create_pipe(name, false, *allow_administrators)?;
                let connected = std::mem::replace(current, next);
                connected.connect().await?;
                Ok(AdminStream::WindowsServer(connected))
            }
        }
    }
}

impl Drop for AdminListener {
    fn drop(&mut self) {
        #[cfg(unix)]
        let Listener::Unix { path, .. } = &self.inner;
        #[cfg(unix)]
        let _ = std::fs::remove_file(path);
    }
}

/// Opens a client connection to a local admin endpoint.
///
/// # Errors
///
/// Returns an error if the endpoint is missing or access is denied.
pub async fn connect(endpoint: &Endpoint) -> io::Result<AdminStream> {
    match endpoint {
        #[cfg(unix)]
        Endpoint::Unix(path) => tokio::net::UnixStream::connect(path)
            .await
            .map(AdminStream::Unix),
        #[cfg(windows)]
        Endpoint::WindowsPipe(name) => tokio::net::windows::named_pipe::ClientOptions::new()
            .open(name)
            .map(AdminStream::Windows),
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use std::ffi::c_void;
    use std::io;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

    pub fn create_pipe(
        name: &str,
        first: bool,
        allow_administrators: bool,
    ) -> io::Result<NamedPipeServer> {
        let permissions = if allow_administrators {
            "D:P(A;;GA;;;SY)(A;;GA;;;OW)(A;;GRGW;;;BA)"
        } else {
            "D:P(A;;GA;;;SY)(A;;GA;;;OW)"
        };
        let sddl: Vec<u16> = std::ffi::OsStr::new(permissions)
            .encode_wide()
            .chain(Some(0))
            .collect();
        let mut descriptor = ptr::null_mut();
        // SAFETY: `sddl` is nul-terminated and remains alive for this call;
        // `descriptor` points to writable storage for the returned descriptor.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &raw mut descriptor,
                ptr::null_mut(),
            )
        };
        if converted == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>())
                .map_err(|_| io::Error::other("SECURITY_ATTRIBUTES size overflow"))?,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let mut options = ServerOptions::new();
        options
            .first_pipe_instance(first)
            .reject_remote_clients(true);
        // SAFETY: `attributes` and its security descriptor remain valid
        // through synchronous pipe creation.
        let created = unsafe {
            options
                .create_with_security_attributes_raw(name, (&raw mut attributes).cast::<c_void>())
        };
        // SAFETY: the descriptor came from
        // ConvertStringSecurityDescriptorToSecurityDescriptorW.
        let _ = unsafe { LocalFree(descriptor.cast()) };
        created
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[tokio::test]
    async fn unix_endpoint_is_private_and_accepts_local_clients() {
        let directory = tempfile::tempdir().unwrap();
        let endpoint = Endpoint::for_system(directory.path(), None).unwrap();
        let mut listener = AdminListener::bind(&endpoint).unwrap();
        let Endpoint::Unix(path) = &endpoint;
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let client = connect(&endpoint);
        let accepted = listener.accept();
        let (client, accepted) = tokio::join!(client, accepted);
        assert!(client.is_ok());
        assert!(accepted.is_ok());
    }
}
