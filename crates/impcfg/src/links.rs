//! FTN link settings and echo subscriptions, stored in SQLite.

use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use imp_core::ftn_address::{FtnAddress, FtnFlavour};
use imp_store::{Database, ftn_links};

use crate::ctl::Control;

pub(crate) struct Links {
    database: Option<PathBuf>,
    pub(crate) list: Result<Vec<ftn_links::Link>>,
    baseline: Option<Vec<ftn_links::Link>>,
    pub(crate) subscriptions: Result<Vec<(String, String)>>,
    baseline_subscriptions: Option<Vec<(String, String)>>,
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
            .and_then(|path| Database::inspect_existing(path, ftn_links::list).map_err(read_error));
        let subscriptions = database
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))
            .and_then(|path| {
                Database::inspect_existing(path, ftn_links::subscriptions).map_err(read_error)
            });
        Self {
            database: database.ok(),
            baseline: list.as_ref().ok().cloned(),
            baseline_subscriptions: subscriptions.as_ref().ok().cloned(),
            list,
            subscriptions,
            pending: None,
        }
    }

    pub(crate) fn dirty(&self) -> bool {
        self.list.as_ref().ok() != self.baseline.as_ref()
            || self.subscriptions.as_ref().ok() != self.baseline_subscriptions.as_ref()
    }

    pub(crate) fn stage(&mut self, link: usize, replacement: Option<String>) -> Result<()> {
        if let Some(value) = &replacement {
            ensure!(
                ftn_links::valid_robot_password(value),
                "AreaFix passwords use 1 to 64 printable ASCII characters without spaces"
            );
        }
        let links = self
            .list
            .as_mut()
            .map_err(|_| anyhow::anyhow!("FTN links unavailable"))?;
        let address = links
            .get(link)
            .context("No existing FTN link selected")?
            .address
            .clone();
        let original = self
            .baseline
            .as_ref()
            .and_then(|links| links.iter().find(|original| original.address == address));
        self.pending = original
            .filter(|original| original.credentials.robot != replacement)
            .map(|_| PasswordChange {
                link,
                replacement: replacement.clone(),
            });
        links[link].credentials.robot = replacement;
        Ok(())
    }

    pub(crate) fn set_packet_password(&mut self, index: usize, value: Option<&str>) -> Result<()> {
        let link = self.link_mut(index)?;
        if let Some(value) = value {
            ensure!(
                ftn_links::valid_packet_password(value),
                "Packet passwords must fit in eight non-NUL CP437 bytes"
            );
            link.credentials.packet = Some(value.to_owned());
        } else {
            link.credentials.packet = None;
        }
        Ok(())
    }

    pub(crate) fn set_groups(&mut self, index: usize, value: &str) -> Result<()> {
        let groups = value.split_ascii_whitespace().collect::<Vec<_>>();
        ensure!(
            groups.iter().all(|group| valid_token(group)),
            "Groups use ASCII letters, numbers, dots, underscores, and hyphens"
        );
        self.link_mut(index)?.groups = groups.join(" ");
        Ok(())
    }

    pub(crate) fn set_flavour(&mut self, index: usize, value: &str) -> Result<()> {
        let flavour = match value.to_ascii_lowercase().as_str() {
            "normal" => FtnFlavour::Normal,
            "crash" => FtnFlavour::Crash,
            "hold" => FtnFlavour::Hold,
            "direct" => FtnFlavour::Direct,
            "immediate" => FtnFlavour::Immediate,
            _ => anyhow::bail!("Choose normal, crash, hold, direct, or immediate"),
        };
        self.link_mut(index)?.flavour = flavour;
        Ok(())
    }

    pub(crate) fn toggle_auto_create(&mut self, index: usize) -> Result<()> {
        let link = self.link_mut(index)?;
        link.auto_create = !link.auto_create;
        Ok(())
    }

    pub(crate) fn add_link(&mut self, value: &str) -> Result<()> {
        let address: FtnAddress = value
            .trim()
            .parse()
            .context("Enter a complete FTN address")?;
        ensure!(
            address.zone != 0 && address.net != 0,
            "FTN links require a nonzero zone and net"
        );
        let links = self
            .list
            .as_mut()
            .map_err(|_| anyhow::anyhow!("FTN links unavailable"))?;
        ensure!(
            !links.iter().any(|link| link.address.matches_aka(&address)),
            "That FTN link already exists"
        );
        links.push(ftn_links::Link::new(address));
        links.sort_by_key(|link| link.address.to_string());
        Ok(())
    }

    pub(crate) fn remove_link(&mut self, index: usize) -> Result<()> {
        let links = self
            .list
            .as_mut()
            .map_err(|_| anyhow::anyhow!("FTN links unavailable"))?;
        let removed = links.get(index).context("No existing FTN link selected")?;
        let address = removed.address.to_string();
        links.remove(index);
        if let Ok(subscriptions) = &mut self.subscriptions {
            subscriptions.retain(|(_, subscribed)| subscribed != &address);
        }
        Ok(())
    }

    pub(crate) fn add_subscription(&mut self, value: &str) -> Result<()> {
        let mut parts = value.split_ascii_whitespace();
        let tag = parts.next().context("Enter an echo tag and FTN address")?;
        let address: FtnAddress = parts
            .next()
            .context("Enter an echo tag and FTN address")?
            .parse()
            .context("Enter a complete FTN address")?;
        ensure!(
            parts.next().is_none() && valid_tag(tag),
            "Enter one ASCII echo tag and one FTN address"
        );
        let links = self
            .list
            .as_ref()
            .map_err(|_| anyhow::anyhow!("FTN links unavailable"))?;
        let canonical = links
            .iter()
            .find(|link| link.address.matches_aka(&address))
            .context("Add the FTN link before subscribing it")?
            .address
            .to_string();
        let subscriptions = self
            .subscriptions
            .as_mut()
            .map_err(|_| anyhow::anyhow!("FTN subscriptions unavailable"))?;
        let item = (tag.to_ascii_uppercase(), canonical);
        ensure!(
            !subscriptions.iter().any(|current| current == &item),
            "That FTN subscription already exists"
        );
        subscriptions.push(item);
        subscriptions.sort();
        Ok(())
    }

    pub(crate) fn remove_subscription(&mut self, index: usize) -> Result<()> {
        self.subscriptions
            .as_mut()
            .map_err(|_| anyhow::anyhow!("FTN subscriptions unavailable"))?
            .get(index)
            .context("No FTN subscription selected")?;
        self.subscriptions
            .as_mut()
            .map_err(|_| anyhow::anyhow!("FTN subscriptions unavailable"))?
            .remove(index);
        Ok(())
    }

    fn link_mut(&mut self, index: usize) -> Result<&mut ftn_links::Link> {
        self.list
            .as_mut()
            .map_err(|_| anyhow::anyhow!("FTN links unavailable"))?
            .get_mut(index)
            .context("No existing FTN link selected")
    }

    pub(crate) fn save(&mut self, control: &Control) -> Result<()> {
        ensure!(self.dirty(), "No FTN changes are staged");
        let desired_links = self
            .list
            .as_ref()
            .map_err(|_| anyhow::anyhow!("FTN links unavailable"))?
            .clone();
        let desired_subscriptions = self
            .subscriptions
            .as_ref()
            .map_err(|_| anyhow::anyhow!("FTN subscriptions unavailable"))?
            .clone();
        let expected_links = self
            .baseline
            .as_ref()
            .context("Cannot verify the original FTN links")?;
        let expected_subscriptions = self
            .baseline_subscriptions
            .as_ref()
            .context("Cannot verify the original FTN subscriptions")?;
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
        Database::edit_existing(&path, |tx| {
            if ftn_links::list(tx)? != *expected_links
                || ftn_links::subscriptions(tx)? != *expected_subscriptions
            {
                return Err(imp_store::Error::Invalid {
                    field: "FTN settings",
                    reason: "links or subscriptions changed; reopen the system before saving"
                        .into(),
                });
            }
            for link in expected_links {
                if !desired_links
                    .iter()
                    .any(|desired| desired.address == link.address)
                {
                    ftn_links::remove(tx, &link.address)?;
                }
            }
            for link in &desired_links {
                ftn_links::put(tx, link)?;
            }
            for (tag, address) in expected_subscriptions {
                if !desired_subscriptions.contains(&(tag.clone(), address.clone())) {
                    let address: FtnAddress =
                        address.parse().map_err(|_| imp_store::Error::Invalid {
                            field: "FTN address",
                            reason: "invalid stored subscription address".into(),
                        })?;
                    ftn_links::subscribe(tx, tag, &address, false)?;
                }
            }
            for (tag, address) in &desired_subscriptions {
                if !expected_subscriptions.contains(&(tag.clone(), address.clone())) {
                    let address: FtnAddress =
                        address.parse().map_err(|_| imp_store::Error::Invalid {
                            field: "FTN address",
                            reason: "invalid stored subscription address".into(),
                        })?;
                    ftn_links::subscribe(tx, tag, &address, true)?;
                }
            }
            Ok(())
        })
        .map_err(|error| {
            if matches!(
                &error,
                imp_store::Error::Invalid {
                    field: "FTN settings",
                    ..
                }
            ) {
                anyhow::anyhow!(
                    "FTN links or subscriptions changed; reopen the system before saving"
                )
            } else {
                anyhow::anyhow!(
                    "Database save failed; check access, the schema, and for another writer"
                )
            }
        })?;
        self.baseline = Some(desired_links);
        self.baseline_subscriptions = Some(desired_subscriptions);
        self.pending = None;
        Ok(())
    }
}

fn read_error(error: imp_store::Error) -> anyhow::Error {
    if let imp_store::Error::OfflineSnapshot(reason) = error {
        anyhow::anyhow!(
            "Cannot inspect FTN settings: {reason}. Close other database users and reopen impcfg."
        )
    } else {
        anyhow::anyhow!(
            "Cannot read FTN settings from the existing database; check permissions and schema"
        )
    }
}

fn valid_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn valid_tag(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_graphic())
}

fn database_path(control: Option<&Control>) -> Result<PathBuf> {
    let path = control
        .and_then(|control| control.database.as_ref())
        .context("Database path unavailable; check the configuration")?;
    ensure!(path.is_file(), "No existing Imperator database found");
    path.canonicalize()
        .context("Cannot resolve the existing Imperator database")
}
