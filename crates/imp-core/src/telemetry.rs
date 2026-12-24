//! Tracing subscriber setup for Imperator binaries.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use tracing::Subscriber;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer, fmt, reload};

/// Environment variable that overrides the default log filter, using
/// [`EnvFilter`] directive syntax (for example `MAX_LOG=impd=debug,info`).
pub const LOG_ENV: &str = "MAX_LOG";

/// Errors from [`init`] and [`log_to_file`].
#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    /// The filter directive in [`LOG_ENV`] (or the default) is invalid.
    #[error("invalid log filter: {0}")]
    Filter(#[from] tracing_subscriber::filter::ParseError),
    /// A global subscriber was already installed.
    #[error("failed to install the tracing subscriber: {0}")]
    Install(String),
    /// The log file could not be opened.
    #[error("cannot open log file: {0}")]
    Open(#[from] io::Error),
}

/// Installs a global `tracing` subscriber that writes human-readable events to stderr,
/// plus an initially disabled file sink that [`log_to_file`] can enable.
///
/// The filter comes from [`LOG_ENV`] when set, otherwise from `default_directive`
/// (for example `"info"`).
///
/// # Errors
///
/// Returns an error if the filter is invalid or a subscriber is already installed.
pub fn init(default_directive: &str) -> Result<(), TelemetryError> {
    let console = fmt::layer()
        .with_writer(io::stderr)
        .with_ansi(io::IsTerminal::is_terminal(&io::stderr()))
        .with_filter(env_filter(default_directive)?);
    tracing_subscriber::registry()
        .with(console)
        .with(file_layer())
        .try_init()
        .map_err(|e| TelemetryError::Install(e.to_string()))
}

/// The [`LOG_ENV`] filter, or `default_directive` when it is unset.
///
/// # Errors
///
/// Returns an error if the filter is invalid.
pub fn env_filter(default_directive: &str) -> Result<EnvFilter, TelemetryError> {
    Ok(match std::env::var(LOG_ENV) {
        Ok(spec) if !spec.trim().is_empty() => EnvFilter::try_new(spec)?,
        _ => EnvFilter::try_new(default_directive)?,
    })
}

type Reload = Box<dyn Fn(EnvFilter) -> Result<(), reload::Error> + Send + Sync>;

struct FileSink {
    file: Arc<Mutex<Option<File>>>,
    reload: Reload,
}

static FILE_SINK: OnceLock<FileSink> = OnceLock::new();

/// A layer that stays silent until [`log_to_file`] gives it a file and filter.
/// Compose one into each process's subscriber; only the first is controllable.
pub fn file_layer<S>() -> impl Layer<S> + Send + Sync
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    let file = Arc::new(Mutex::new(None));
    let (filter, handle) = reload::Layer::new(EnvFilter::new("off"));
    let _ = FILE_SINK.set(FileSink {
        file: Arc::clone(&file),
        reload: Box::new(move |filter| handle.reload(filter)),
    });
    fmt::layer()
        .with_ansi(false)
        .with_writer(FileWriter(file))
        .with_filter(filter)
}

/// Appends events matching `filter` to `path`, alongside the console log.
/// Returns `false` when this process installed no [`file_layer`].
///
/// # Errors
///
/// Returns an error if the filter is invalid or the file cannot be opened.
pub fn log_to_file(path: &Path, filter: &str) -> Result<bool, TelemetryError> {
    let filter = EnvFilter::try_new(filter)?;
    let Some(sink) = FILE_SINK.get() else {
        return Ok(false);
    };
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    *sink.file.lock().unwrap_or_else(PoisonError::into_inner) = Some(file);
    (sink.reload)(filter).map_err(|error| TelemetryError::Install(error.to_string()))?;
    Ok(true)
}

struct FileWriter(Arc<Mutex<Option<File>>>);

impl<'a> MakeWriter<'a> for FileWriter {
    type Writer = FileGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        FileGuard(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

struct FileGuard<'a>(MutexGuard<'a, Option<File>>);

impl Write for FileGuard<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.0.as_mut() {
            Some(file) => file.write(bytes),
            None => Ok(bytes.len()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.as_mut().map_or(Ok(()), Write::flush)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_sink_starts_silent_and_records_after_enabling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs").join("debug.log");
        let subscriber = tracing_subscriber::registry().with(file_layer());
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!(target: "imp_test", "before");
            assert!(log_to_file(&path, "info,imp=debug").unwrap());
            tracing::debug!(target: "imp_test", "after");
            tracing::debug!(target: "other", "filtered");
        });
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("before"), "{text}");
        assert!(text.contains("after"), "{text}");
        assert!(!text.contains("filtered"), "{text}");
        assert!(log_to_file(&path, "not a [filter").is_err());
    }
}
