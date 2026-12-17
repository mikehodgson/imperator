use std::path::Path;

use anyhow::{Result, anyhow};
use imp_config::{MaxCtlSettings, SystemConfig};

use crate::Endpoint;

/// Resolves the local endpoint from a system directory or entry control file.
///
/// # Errors
///
/// Returns an error when the configuration cannot be loaded or its endpoint
/// is invalid.
pub fn configured_endpoint(system: &Path) -> Result<Endpoint> {
    let (config, _) = SystemConfig::load(system)
        .map_err(|error| anyhow!("{}: {}", error.location, error.message))?;
    let settings = MaxCtlSettings::parse(&config)
        .map_err(|error| anyhow!("{}: {}", error.location, error.message))?;
    let root = config.entry.parent().unwrap_or(&config.entry);
    let configured = settings.v4.admin_socket.as_deref();
    #[cfg(unix)]
    if let Some(path) = configured {
        return Ok(Endpoint::Unix(
            imp_config::system_resolver(&config, Some(&settings))?.resolve(path)?,
        ));
    }
    Ok(Endpoint::for_system(root, configured)?)
}
