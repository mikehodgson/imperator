use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use imp_config::ConfigCheck;
use imp_store::{Database, ftn_links};

use crate::ctl::{Control, Published};

pub(crate) struct Edits {
    pub(crate) control: Option<Control>,
    base_check: ConfigCheck,
    pub(crate) preview: Option<ConfigCheck>,
    database: Option<PathBuf>,
    pub(crate) links: Result<Vec<ftn_links::Link>>,
    pub(crate) name: Option<String>,
    pub(crate) password: Option<PasswordChange>,
}

pub(crate) struct PasswordChange {
    pub(crate) link: usize,
    pub(crate) replacement: Option<String>,
}

impl Edits {
    pub(crate) fn open(path: &Path) -> Self {
        let (control, base_check) = Control::open(path);
        let database = database_path(control.as_ref());
        let links = database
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
            control,
            base_check,
            preview: None,
            database: database.ok(),
            links,
            name: None,
            password: None,
        }
    }

    pub(crate) fn check(&self) -> &ConfigCheck {
        self.preview.as_ref().unwrap_or(&self.base_check)
    }

    pub(crate) fn dirty(&self) -> bool {
        self.name.is_some() || self.password.is_some()
    }

    pub(crate) fn discard(&mut self) {
        self.name = None;
        self.preview = None;
        self.password = None;
    }

    pub(crate) fn stage_name(&mut self, value: String) -> Result<()> {
        let control = self
            .control
            .as_ref()
            .context("Configuration could not be opened")?;
        if control
            .name()
            .is_some_and(|(previous, _, _)| previous == value)
        {
            self.name = None;
            self.preview = None;
        } else {
            self.preview = Some(control.preview(&value)?);
            self.name = Some(value);
        }
        Ok(())
    }

    pub(crate) fn stage_password(
        &mut self,
        link: usize,
        replacement: Option<String>,
    ) -> Result<()> {
        ensure!(
            self.password
                .as_ref()
                .is_none_or(|pending| pending.link == link),
            "Save or discard the previously staged password first"
        );
        if let Some(value) = &replacement {
            ensure!(
                ftn_links::valid_robot_password(value),
                "AreaFix password must use 1 to 64 printable non-space ASCII bytes"
            );
        }
        let original = self
            .links
            .as_ref()
            .ok()
            .and_then(|links| links.get(link))
            .context("No existing FTN link selected")?;
        self.password = (original.credentials.robot != replacement)
            .then_some(PasswordChange { link, replacement });
        Ok(())
    }

    pub(crate) fn save_name(&mut self) -> Result<Published> {
        let value = self.name.as_deref().context("No board name is staged")?;
        let control = self
            .control
            .as_ref()
            .context("Configuration could not be opened")?;
        let saved = control.save_name(value)?;
        let (control, check) = Control::open(control.entry());
        self.base_check = check;
        self.control = control;
        self.name = None;
        self.preview = None;
        Ok(saved)
    }

    pub(crate) fn save_password(&mut self) -> Result<()> {
        let change = self
            .password
            .as_ref()
            .context("No password change is staged")?;
        let control = self
            .control
            .as_ref()
            .context("Configuration could not be opened")?;
        ensure!(
            !self.check().has_errors(),
            "Configuration errors must be fixed before saving; see Diagnostics"
        );
        let link = self
            .links
            .as_mut()
            .ok()
            .and_then(|links| links.get_mut(change.link))
            .context("No existing FTN link selected")?;
        let _lock = control.lock()?;
        ensure!(
            !control.current_check()?.has_errors(),
            "Configuration changed and no longer passes validation; reopen the system"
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
        link.credentials.robot = self.password.take().and_then(|pending| pending.replacement);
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
