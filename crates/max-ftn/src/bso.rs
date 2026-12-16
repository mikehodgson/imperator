//! BinkleyTerm-style outbound filenames, flow entries, and cooperative locks.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use max_core::ftn_address::FtnAddress;
use max_paths::{PathError, SysPath};

/// BSO delivery priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavour {
    /// Regular delivery.
    Normal,
    /// Prompt delivery.
    Crash,
    /// Wait for pickup.
    Hold,
    /// Deliver directly.
    Direct,
    /// Deliver immediately.
    Immediate,
}

impl Flavour {
    const fn extensions(self) -> (&'static str, &'static str) {
        match self {
            Self::Normal => ("out", "flo"),
            Self::Crash => ("cut", "clo"),
            Self::Hold => ("hut", "hlo"),
            Self::Direct => ("dut", "dlo"),
            Self::Immediate => ("iut", "ilo"),
        }
    }
}

/// A failure to locate or update a BSO queue.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The address is not representable in a three-digit zone directory suffix.
    #[error("non-primary BSO zone {0} exceeds 0xfff")]
    Zone(u16),
    /// A cooperating process already owns the destination.
    #[error("BSO destination is busy: {0}")]
    Busy(PathBuf),
    /// A flow entry is missing its path or cannot be represented on one line.
    #[error("invalid BSO flow path {0:?}")]
    FlowPath(String),
    /// A configured spool or flow path is invalid.
    #[error(transparent)]
    Path(#[from] PathError),
    /// Filesystem operation failed.
    #[error("cannot {operation} {path:?}: {source}")]
    Io {
        /// Filesystem operation.
        operation: &'static str,
        /// Affected path.
        path: PathBuf,
        /// Original error.
        source: io::Error,
    },
}

fn io_error<'a>(operation: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> Error + 'a {
    move |source| Error::Io {
        operation,
        path: path.to_owned(),
        source,
    }
}

/// A destination within a configured outbound base. Select the base for the
/// address's domain before constructing this value.
#[derive(Debug, Clone)]
pub struct Destination<'a> {
    paths: &'a SysPath,
    stem: String,
}

impl<'a> Destination<'a> {
    /// Builds the queue prefix for a node or point.
    ///
    /// # Errors
    ///
    /// Rejects invalid base paths and non-primary zones above `0xfff`.
    pub fn new(
        paths: &'a SysPath,
        base: &str,
        primary_zone: u16,
        address: &FtnAddress,
    ) -> Result<Self, Error> {
        let base = base.trim_end_matches(['/', '\\']);
        paths.resolve(base)?;
        let zone_dir = if address.zone == primary_zone {
            base.to_owned()
        } else {
            if address.zone > 0xfff {
                return Err(Error::Zone(address.zone));
            }
            format!("{base}.{:03x}", address.zone)
        };
        let node = format!("{zone_dir}/{:04x}{:04x}", address.net, address.node);
        let stem = if address.point == 0 {
            node
        } else {
            format!("{node}.pnt/{:08x}", address.point)
        };
        Ok(Self { paths, stem })
    }

    fn file(&self, extension: &str) -> Result<PathBuf, Error> {
        Ok(self.paths.resolve(&format!("{}.{extension}", self.stem))?)
    }

    /// Returns the packet file path, respecting existing filename case.
    ///
    /// # Errors
    ///
    /// Returns path resolution errors.
    pub fn packet(&self, flavour: Flavour) -> Result<PathBuf, Error> {
        self.file(flavour.extensions().0)
    }

    /// Returns the flow file path, respecting existing filename case.
    ///
    /// # Errors
    ///
    /// Returns path resolution errors.
    pub fn flow(&self, flavour: Flavour) -> Result<PathBuf, Error> {
        self.file(flavour.extensions().1)
    }

    /// Acquires the destination flag exclusively, creating the spool directories as needed.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Busy`] if the flag exists or an error if it cannot be created.
    pub fn lock(&self) -> Result<Busy<'a>, Error> {
        let flag = self.file("bsy")?;
        if let Some(parent) = flag.parent() {
            fs::create_dir_all(parent).map_err(io_error("create BSO directory", parent))?;
        }
        match File::create_new(&flag) {
            Ok(_) => Ok(Busy {
                destination: self.clone(),
                flag: Some(flag),
            }),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(Error::Busy(flag)),
            Err(error) => Err(io_error("create busy flag", &flag)(error)),
        }
    }
}

/// Action for the mailer after successful delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterSend {
    /// Leave the file unchanged.
    Keep,
    /// Remove the file.
    Delete,
    /// Set the file length to zero.
    Truncate,
}

/// A BSO flow entry. The raw path is retained for legacy remapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowEntry {
    /// Configured local filename.
    pub path: String,
    /// What the mailer should do after transferring it.
    pub after_send: AfterSend,
}

/// Parses decoded flow text without changing the referenced files.
///
/// # Errors
///
/// Returns [`Error::FlowPath`] for an empty or malformed entry.
pub fn parse_flow(text: &str) -> Result<Vec<FlowEntry>, Error> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('~') {
                return None;
            }
            let (path, after_send) = if let Some(path) = line.strip_prefix('^') {
                (path, AfterSend::Delete)
            } else if let Some(path) = line.strip_prefix('#') {
                (path, AfterSend::Truncate)
            } else {
                (line, AfterSend::Keep)
            };
            Some(if valid_flow_path(path) {
                Ok(FlowEntry {
                    path: path.to_owned(),
                    after_send,
                })
            } else {
                Err(Error::FlowPath(line.to_owned()))
            })
        })
        .collect()
}

fn valid_flow_path(path: &str) -> bool {
    !path.is_empty() && path == path.trim() && !path.contains(['\0', '\r', '\n'])
}

/// An owned `.bsy` flag. Release explicitly to receive cleanup errors.
#[derive(Debug)]
pub struct Busy<'a> {
    destination: Destination<'a>,
    flag: Option<PathBuf>,
}

impl Busy<'_> {
    /// Appends a UTF-8 flow entry while holding the destination's busy flag.
    ///
    /// # Errors
    ///
    /// Rejects invalid paths or unrepresentable entries and reports filesystem errors.
    pub fn append_flow(&self, flavour: Flavour, entry: &FlowEntry) -> Result<(), Error> {
        if !valid_flow_path(&entry.path)
            || (entry.after_send == AfterSend::Keep && entry.path.starts_with(['#', '^', '~']))
        {
            return Err(Error::FlowPath(entry.path.clone()));
        }
        self.destination.paths.resolve(&entry.path)?;
        let flow = self.destination.flow(flavour)?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&flow)
            .map_err(io_error("open flow", &flow))?;
        let prefix = match entry.after_send {
            AfterSend::Keep => "",
            AfterSend::Delete => "^",
            AfterSend::Truncate => "#",
        };
        // A separator protects an existing final entry that has no newline.
        let separator = if file.metadata().map_err(io_error("stat flow", &flow))?.len() == 0 {
            ""
        } else {
            "\r\n"
        };
        file.write_all(format!("{separator}{prefix}{}\r\n", entry.path).as_bytes())
            .map_err(io_error("append flow", &flow))
    }

    /// Removes the flag.
    ///
    /// # Errors
    ///
    /// Returns an error if the owned flag cannot be removed.
    pub fn release(mut self) -> Result<(), Error> {
        self.remove_flag()
    }

    fn remove_flag(&mut self) -> Result<(), Error> {
        if let Some(flag) = self.flag.take() {
            fs::remove_file(&flag).map_err(io_error("remove busy flag", &flag))?;
        }
        Ok(())
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.remove_flag() {
            tracing::warn!(%error, "could not release BSO destination");
        }
    }
}
