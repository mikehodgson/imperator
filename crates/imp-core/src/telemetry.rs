//! Tracing subscriber setup for Imperator binaries.

use tracing_subscriber::EnvFilter;

/// Environment variable that overrides the default log filter, using
/// [`EnvFilter`] directive syntax (for example `MAX_LOG=impd=debug,info`).
pub const LOG_ENV: &str = "MAX_LOG";

/// Errors from [`init`].
#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    /// The filter directive in [`LOG_ENV`] (or the default) is invalid.
    #[error("invalid log filter: {0}")]
    Filter(#[from] tracing_subscriber::filter::ParseError),
    /// A global subscriber was already installed.
    #[error("failed to install the tracing subscriber: {0}")]
    Install(String),
}

/// Installs a global `tracing` subscriber that writes human-readable events to stderr.
///
/// The filter comes from [`LOG_ENV`] when set, otherwise from `default_directive`
/// (for example `"info"`).
///
/// # Errors
///
/// Returns an error if the filter is invalid or a subscriber is already installed.
pub fn init(default_directive: &str) -> Result<(), TelemetryError> {
    let filter = match std::env::var(LOG_ENV) {
        Ok(spec) if !spec.trim().is_empty() => EnvFilter::try_new(spec)?,
        _ => EnvFilter::try_new(default_directive)?,
    };
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .try_init()
        .map_err(|e| TelemetryError::Install(e.to_string()))
}
