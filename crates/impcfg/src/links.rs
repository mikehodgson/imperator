//! FTN link settings and echo subscriptions, stored in SQLite.

use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use imp_config::squish::{AreaKind, SquishConfig};
use imp_core::ftn_address::{FtnAddress, FtnFlavour};
use imp_store::{
    Database, ftn, ftn_areafix, ftn_echoes, ftn_links, messages,
    messages::{Attributes, MessageData},
};

use crate::ctl::Control;

pub(crate) struct Links {
    database: Option<PathBuf>,
    pub(crate) list: Result<Vec<ftn_links::Link>>,
    baseline: Option<Vec<ftn_links::Link>>,
    pub(crate) subscriptions: Result<Vec<(String, String)>>,
    baseline_subscriptions: Option<Vec<(String, String)>>,
    pub(crate) echo_lists: Vec<ftn_areafix::EchoList>,
    requests: Vec<ftn_areafix::Request>,
    uplinks: Vec<FtnAddress>,
    pub(crate) pending: Option<PasswordChange>,
}

pub(crate) struct PasswordChange {
    pub(crate) link: usize,
    pub(crate) replacement: Option<String>,
}

pub(crate) enum SubscriptionRow {
    Status(String),
    Echo {
        tag: String,
        address: String,
        checked: bool,
    },
}

impl Links {
    pub(crate) fn open(control: Option<&Control>) -> Self {
        let database = database_path(control);
        let snapshot = database
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))
            .and_then(|path| {
                Database::read_existing(path, |conn| {
                    Ok((
                        ftn_links::list(conn)?,
                        ftn_links::subscriptions(conn)?,
                        ftn_areafix::lists(conn)?,
                        ftn_areafix::recent_requests(conn)?,
                    ))
                })
                .map_err(read_error)
            });
        let (list, subscriptions, echo_lists, requests) = match snapshot {
            Ok((list, subscriptions, echo_lists, requests)) => {
                (Ok(list), Ok(subscriptions), echo_lists, requests)
            }
            Err(error) => {
                let message = error.to_string();
                (
                    Err(anyhow::anyhow!("{message}")),
                    Err(error),
                    Vec::new(),
                    Vec::new(),
                )
            }
        };
        Self {
            database: database.ok(),
            baseline: list.as_ref().ok().cloned(),
            baseline_subscriptions: subscriptions.as_ref().ok().cloned(),
            list,
            subscriptions,
            echo_lists,
            requests,
            uplinks: Vec::new(),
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

    pub(crate) fn display_rows(&self) -> Vec<SubscriptionRow> {
        let subscriptions = self.subscriptions.as_ref().ok();
        let mut rows = Vec::new();
        let mut displayed = std::collections::BTreeSet::new();
        for list in &self.echo_lists {
            let age = list.refreshed_at.map(|timestamp| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |now| {
                        now.as_secs()
                            .saturating_sub(timestamp.max(0).cast_unsigned())
                    })
            });
            let cached_age = age.map(|seconds| format!("cached {} ago", format_age(seconds)));
            let state = match list.request_state {
                ftn_areafix::RequestState::Unrequested => "not requested".to_owned(),
                ftn_areafix::RequestState::Pending => cached_age.map_or_else(
                    || "request pending".into(),
                    |age| format!("refresh pending; {age}"),
                ),
                ftn_areafix::RequestState::Ready => cached_age.unwrap_or_else(|| "cached".into()),
                ftn_areafix::RequestState::Failed => {
                    let error = list.last_error.as_deref().unwrap_or("unknown error");
                    cached_age.map_or_else(
                        || format!("request failed: {error}"),
                        |age| format!("request failed: {error}; {age}"),
                    )
                }
            };
            rows.push(SubscriptionRow::Status(format!(
                "{}  {state}",
                list.address
            )));
            let address = list.address.to_string();
            for tag in &list.tags {
                displayed.insert((tag.clone(), address.clone()));
            }
            if let Some(subscriptions) = subscriptions {
                displayed.extend(
                    subscriptions
                        .iter()
                        .filter(|(_, subscribed)| subscribed == &address)
                        .cloned(),
                );
            }
            append_echo_rows(&mut rows, &displayed, &address, subscriptions);
        }
        if let Some(subscriptions) = subscriptions {
            let addresses = self
                .echo_lists
                .iter()
                .map(|list| list.address.to_string())
                .collect::<std::collections::BTreeSet<_>>();
            for (tag, address) in subscriptions {
                if !addresses.contains(address) && displayed.insert((tag.clone(), address.clone()))
                {
                    rows.push(SubscriptionRow::Echo {
                        tag: tag.clone(),
                        address: address.clone(),
                        checked: true,
                    });
                }
            }
        }
        rows.extend(self.requests.iter().map(|request| {
            let tag = request
                .tag
                .as_deref()
                .map_or_else(String::new, |tag| format!(" {tag}"));
            let result = request
                .outcome
                .as_deref()
                .unwrap_or("Queued; awaiting reply.");
            SubscriptionRow::Status(format!(
                "{}{} {}: {result}",
                request.address, tag, request.action
            ))
        }));
        rows
    }

    pub(crate) fn toggle_row(&mut self, index: usize) -> Result<()> {
        let Some(SubscriptionRow::Echo {
            tag,
            address,
            checked,
        }) = self.display_rows().into_iter().nth(index)
        else {
            return Ok(());
        };
        self.set_subscription(tag, address, !checked)
    }

    pub(crate) fn subscribed_index(&self, row: usize) -> Option<usize> {
        let SubscriptionRow::Echo {
            tag,
            address,
            checked: true,
        } = self.display_rows().into_iter().nth(row)?
        else {
            return None;
        };
        self.subscriptions
            .as_ref()
            .ok()?
            .iter()
            .position(|item| item.0 == tag && item.1 == address)
    }

    pub(crate) fn last_subscription_row(&self) -> Option<usize> {
        let item = self.subscriptions.as_ref().ok()?.last()?;
        self.display_rows().iter().position(|row| {
            matches!(
                row,
                SubscriptionRow::Echo { tag, address, checked: true }
                    if (tag, address) == (&item.0, &item.1)
            )
        })
    }

    fn set_subscription(&mut self, tag: String, address: String, checked: bool) -> Result<()> {
        let subscriptions = self
            .subscriptions
            .as_mut()
            .map_err(|_| anyhow::anyhow!("FTN subscriptions unavailable"))?;
        let item = (tag, address);
        if checked && !subscriptions.iter().any(|current| current == &item) {
            subscriptions.push(item);
            subscriptions.sort();
        } else if !checked
            && let Some(index) = subscriptions.iter().position(|current| current == &item)
        {
            subscriptions.remove(index);
        }
        Ok(())
    }

    pub(crate) fn refresh_lists(
        &mut self,
        settings: &imp_config::areafix::Settings,
        config: &SquishConfig,
        force: bool,
    ) -> Result<usize> {
        let path = self
            .database
            .as_ref()
            .context("FTN database is unavailable")?;
        self.uplinks = settings
            .uplinks
            .iter()
            .map(|(address, _)| address.clone())
            .collect();
        let queued = Database::edit_existing(path, |tx| {
            ftn_areafix::expire_requests(tx, 600)?;
            let mut queued = 0;
            for address in &self.uplinks {
                let cache = ftn_areafix::lists(tx)?
                    .into_iter()
                    .find(|list| list.address == *address);
                if !force
                    && cache
                        .as_ref()
                        .is_some_and(|list| list.refreshed_at.is_some())
                {
                    continue;
                }
                if cache
                    .as_ref()
                    .is_some_and(|list| list.request_state == ftn_areafix::RequestState::Pending)
                {
                    continue;
                }
                ftn_areafix::begin_list(tx, address)?;
                let links = ftn_links::list(tx)?;
                if ftn_links::find(&links, address)?
                    .is_none_or(|link| link.credentials.robot.is_none())
                {
                    ftn_areafix::fail_list(tx, address, "delivery")?;
                    continue;
                }
                let message_id = queue_request(tx, config, address, "%LIST\r")?;
                ftn_echoes::mark_uplink_export(tx, message_id, address)?;
                ftn_areafix::record_request(tx, address, None, "list", message_id)?;
                queued += 1;
            }
            Ok(queued)
        })?;
        self.reload_cache()?;
        Ok(queued)
    }

    pub(crate) fn reload_cache(&mut self) -> Result<()> {
        let Some(path) = &self.database else {
            return Ok(());
        };
        (self.echo_lists, self.requests) = Database::read_existing(path, |conn| {
            Ok((
                ftn_areafix::lists(conn)?,
                ftn_areafix::recent_requests(conn)?,
            ))
        })?;
        Ok(())
    }

    pub(crate) fn poll_cache(&mut self) -> Result<()> {
        let Some(path) = &self.database else {
            return Ok(());
        };
        (self.echo_lists, self.requests) = Database::edit_existing(path, |tx| {
            ftn_areafix::expire_requests(tx, 600)?;
            Ok((ftn_areafix::lists(tx)?, ftn_areafix::recent_requests(tx)?))
        })?;
        Ok(())
    }

    fn link_mut(&mut self, index: usize) -> Result<&mut ftn_links::Link> {
        self.list
            .as_mut()
            .map_err(|_| anyhow::anyhow!("FTN links unavailable"))?
            .get_mut(index)
            .context("No existing FTN link selected")
    }

    pub(crate) fn save(&mut self, control: &Control, config: Option<&SquishConfig>) -> Result<()> {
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
        let changed = subscription_changes(expected_subscriptions, &desired_subscriptions);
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
            queue_subscription_changes(tx, config, &self.uplinks, &desired_links, &changed)?;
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

fn subscription_changes(
    existing: &[(String, String)],
    desired: &[(String, String)],
) -> Vec<(String, String, bool)> {
    existing
        .iter()
        .filter(|item| !desired.contains(item))
        .map(|(tag, address)| (tag.clone(), address.clone(), false))
        .chain(
            desired
                .iter()
                .filter(|item| !existing.contains(item))
                .map(|(tag, address)| (tag.clone(), address.clone(), true)),
        )
        .collect()
}

fn queue_subscription_changes(
    tx: &imp_store::rusqlite::Transaction<'_>,
    config: Option<&SquishConfig>,
    uplinks: &[FtnAddress],
    links: &[ftn_links::Link],
    changed: &[(String, String, bool)],
) -> imp_store::Result<()> {
    let mut by_uplink = std::collections::BTreeMap::<String, Vec<(String, bool)>>::new();
    for (tag, address, add) in changed {
        if uplinks.iter().any(|uplink| {
            uplink.to_string() == *address && links.iter().any(|link| link.address == *uplink)
        }) {
            by_uplink
                .entry(address.clone())
                .or_default()
                .push((tag.clone(), *add));
        }
    }
    if by_uplink.is_empty() {
        return Ok(());
    }
    let config = config.ok_or(imp_store::Error::Invalid {
        field: "AreaFix request",
        reason: "Squish settings are unavailable".into(),
    })?;
    let existing_links = ftn_links::list(tx)?;
    for (address, changes) in by_uplink {
        let address: FtnAddress = address.parse().map_err(|_| imp_store::Error::Invalid {
            field: "FTN address",
            reason: "invalid stored subscription address".into(),
        })?;
        if ftn_links::find(&existing_links, &address)?
            .is_none_or(|link| link.credentials.robot.is_none())
        {
            return Err(imp_store::Error::Invalid {
                field: "AreaFix request",
                reason: "the selected uplink has no AreaFix password".into(),
            });
        }
        let body = changes
            .iter()
            .map(|(tag, add)| format!("{}{tag}", if *add { "+" } else { "-" }))
            .collect::<Vec<_>>()
            .join("\r");
        let message_id = queue_request(tx, config, &address, &body)?;
        ftn_echoes::mark_uplink_export(tx, message_id, &address)?;
        for (tag, add) in changes {
            ftn_areafix::record_request(
                tx,
                &address,
                Some(&tag),
                if add { "subscribe" } else { "unsubscribe" },
                message_id,
            )?;
        }
    }
    Ok(())
}

fn read_error(_error: imp_store::Error) -> anyhow::Error {
    anyhow::anyhow!(
        "Cannot read FTN settings from the existing database; check permissions, schema, and database locks"
    )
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

fn queue_request(
    tx: &imp_store::rusqlite::Transaction<'_>,
    config: &SquishConfig,
    uplink: &FtnAddress,
    body: &str,
) -> imp_store::Result<i64> {
    let local = config
        .addresses
        .iter()
        .find(|address| address.zone == uplink.zone)
        .or_else(|| config.addresses.first())
        .ok_or(imp_store::Error::NotFound("local FTN address"))?;
    let netmail = config
        .areas
        .iter()
        .filter(|area| area.kind == AreaKind::Net)
        .find(|area| area.primary.zone == local.zone)
        .or_else(|| config.areas.iter().find(|area| area.kind == AreaKind::Net))
        .map_or("NETMAIL", |area| {
            area.message_area.as_deref().unwrap_or(&area.tag)
        });
    let area = messages::ensure_area(tx, netmail)?;
    let message = messages::append(
        tx,
        area,
        &MessageData {
            orig: Some(local.clone()),
            dest: Some(uplink.clone()),
            from_name: "Imperator".into(),
            to_name: "AreaFix".into(),
            subject: "AreaFix uplink request".into(),
            body: body.to_owned(),
            attributes: Attributes::PRIVATE | Attributes::LOCAL,
            ..MessageData::default()
        },
    )?;
    ftn::queue_local_export(tx, message.id, "NETMAIL", ftn::ExportKind::Netmail)?;
    Ok(message.id)
}

fn append_echo_rows(
    rows: &mut Vec<SubscriptionRow>,
    entries: &std::collections::BTreeSet<(String, String)>,
    address: &str,
    subscriptions: Option<&Vec<(String, String)>>,
) {
    for (tag, _) in entries
        .iter()
        .filter(|(_, subscribed_address)| subscribed_address == address)
    {
        rows.push(SubscriptionRow::Echo {
            tag: tag.clone(),
            address: address.to_owned(),
            checked: subscriptions.is_some_and(|subscriptions| {
                subscriptions
                    .iter()
                    .any(|item| item == &(tag.clone(), address.to_owned()))
            }),
        });
    }
}

fn format_age(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h", seconds / 3600)
    } else {
        format!("{}d", seconds / 86_400)
    }
}
