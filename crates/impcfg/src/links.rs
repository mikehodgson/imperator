//! AreaFix passwords for existing FTN links, stored in SQLite.

use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use imp_store::{Database, ftn_links};

use crate::ctl::Control;

pub(crate) struct Links {
    database: Option<PathBuf>,
    pub(crate) list: Result<Vec<ftn_links::Link>>,
    pub(crate) pending: Option<PasswordChange>,
}

pub(crate) struct PasswordChange {
    pub(crate) link: usize,
    pub(crate) replacement: Option<String>,
}

impl Links {
    pub(crate) fn open(control: Option<&Control>) -> Self {
        let database = database_path(control);
        let list = database
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))
            .and_then(|path| Database::inspect_existing(path, ftn_links::list).map_err(|error| {
                if let imp_store::Error::OfflineSnapshot(reason) = error {
                    anyhow::anyhow!("Cannot inspect FTN links: {reason}. Close other database users and reopen impcfg.")
                } else {
                    anyhow::anyhow!("Cannot read FTN links from the existing database; check permissions and schema")
                }
            }));
        Self {
            database: database.ok(),
            list,
            pending: None,
        }
    }

    pub(crate) fn stage(&mut self, link: usize, replacement: Option<String>) -> Result<()> {
        if let Some(value) = &replacement {
            ensure!(
                ftn_links::valid_robot_password(value),
                "AreaFix passwords use 1 to 64 printable ASCII characters without spaces"
            );
        }
        let original = self
            .list
            .as_ref()
            .ok()
            .and_then(|links| links.get(link))
            .context("No existing FTN link selected")?;
        self.pending = (original.credentials.robot != replacement)
            .then_some(PasswordChange { link, replacement });
        Ok(())
    }

    pub(crate) fn save(&mut self, control: &Control) -> Result<()> {
        let change = self
            .pending
            .as_ref()
            .context("No password change is staged")?;
        let link = self
            .list
            .as_mut()
            .ok()
            .and_then(|links| links.get_mut(change.link))
            .context("No existing FTN link selected")?;
        let _lock = control.lock()?;
        ensure!(
            !control.current_check()?.has_errors(),
            "Configuration errors must be fixed before saving; see the configuration check"
        );
        let path = database_path(Some(control))?;
        ensure!(
            self.database.as_ref() == Some(&path),
            "The database location changed; reopen the system before saving"
        );
        let changed = Database::edit_existing(&path, |tx| {
            ftn_links::change_robot_password(
                tx,
                &link.address,
                link.credentials.robot.as_deref(),
                change.replacement.as_deref(),
            )
        })
        .map_err(|_| {
            anyhow::anyhow!(
                "Database save failed; check access, the schema, and for another writer"
            )
        })?;
        ensure!(
            changed,
            "The FTN link or its password changed; reopen the system before saving"
        );
        link.credentials.robot = self.pending.take().and_then(|pending| pending.replacement);
        Ok(())
    }
}

fn database_path(control: Option<&Control>) -> Result<PathBuf> {
    let path = control
        .and_then(|control| control.database.as_ref())
        .context("Database path unavailable; check the configuration")?;
    ensure!(path.is_file(), "No existing Imperator database found");
    path.canonicalize()
        .context("Cannot resolve the existing Imperator database")
}
