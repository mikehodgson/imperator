//! Local public-key administration until the full user editor is available.

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, ensure};
use clap::Subcommand;
use max_config::{MaxCtlSettings, SystemConfig, system_resolver};
use max_store::{Database, Error, ssh_keys, users};
use russh::keys::{HashAlg, PublicKey};

#[derive(Subcommand)]
pub(crate) enum Command {
    /// List this account's registered fingerprints.
    List {
        /// BBS name or alias.
        user: String,
    },
    /// Register a key from an OpenSSH .pub file.
    Add {
        /// BBS name or alias.
        user: String,
        /// Public key file (not a private key).
        public_key: PathBuf,
    },
    /// Revoke a registered SHA256 fingerprint.
    Remove {
        /// BBS name or alias.
        user: String,
        /// Exact fingerprint printed by list.
        fingerprint: String,
    },
}

pub(crate) fn run(system: &Path, command: Command) -> Result<()> {
    let (config, _) = SystemConfig::load(system)
        .map_err(|error| anyhow!("{}: {}", error.location, error.message))?;
    let settings = MaxCtlSettings::parse(&config)
        .map_err(|error| anyhow!("{}: {}", error.location, error.message))?;
    let paths = system_resolver(&config, Some(&settings))?;
    let path = paths
        .resolve(&settings.v4.database_path)
        .context("invalid Path Database")?;
    ensure!(path.is_file(), "no BBS database at {}", path.display());
    let db = Database::open(path)?;
    let lookup = |tx: &_, name: &str| {
        users::find_by_login(tx, name)?
            .filter(|user| !user.is_deleted())
            .map(|user| user.id)
            .ok_or(Error::NotFound("active BBS account"))
    };
    match command {
        Command::List { user } => {
            for fingerprint in db.read(|tx| ssh_keys::list(tx, lookup(tx, &user)?))? {
                println!("{fingerprint}");
            }
        }
        Command::Add { user, public_key } => {
            let fingerprint = read_key(&public_key)?;
            if db.write(|tx| ssh_keys::add(tx, lookup(tx, &user)?, &fingerprint))? {
                println!("Registered {fingerprint}");
            } else {
                println!("Already registered: {fingerprint}");
            }
        }
        Command::Remove { user, fingerprint } => {
            ensure!(
                db.write(|tx| ssh_keys::remove(tx, lookup(tx, &user)?, &fingerprint))?,
                "key not registered for this account"
            );
            println!("Revoked {fingerprint}");
        }
    }
    Ok(())
}

fn read_key(path: &Path) -> Result<String> {
    const LIMIT: u64 = 8192;
    let mut text = String::new();
    File::open(path)
        .with_context(|| format!("cannot open public key {}", path.display()))?
        .take(LIMIT + 1)
        .read_to_string(&mut text)?;
    ensure!(
        text.len() as u64 <= LIMIT && text.trim().lines().count() == 1,
        "expected one OpenSSH public key"
    );
    let key = PublicKey::from_openssh(text.trim()).context("invalid OpenSSH public key")?;
    Ok(key.fingerprint(HashAlg::Sha256).to_string())
}
