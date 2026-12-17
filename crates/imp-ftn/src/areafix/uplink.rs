use std::{
    collections::BTreeSet,
    fmt::Write as _,
    fs::{self, File},
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
};

use imp_config::{AreaDefinitions, AreaEntry, MessageArea, areafix::Settings};
use imp_core::ftn_address::FtnAddress;
use imp_paths::SysPath;
use imp_store::{
    Database, Result,
    ftn_echoes::{self, Echo},
    ftn_links::{self, Link},
    messages::{Attributes, MessageData},
    rusqlite::Transaction,
};

use super::robot::queue;

const HEADER: &str = "; Imperator AreaFix generated areas - do not edit\r\n";

pub(super) struct Uplinks<'a> {
    settings: &'a Settings,
    areas: &'a AreaDefinitions,
    include: Option<PathBuf>,
    offers: Vec<(FtnAddress, Option<BTreeSet<String>>)>,
}

impl<'a> Uplinks<'a> {
    pub(super) fn load(
        settings: &'a Settings,
        paths: &SysPath,
        areas: &'a AreaDefinitions,
    ) -> io::Result<Self> {
        let include = settings
            .include
            .as_ref()
            .map(|name| paths.resolve(name))
            .transpose()
            .map_err(io::Error::other)?;
        if settings.auto_create && include.is_none() {
            return Err(io::Error::other(
                "AreaFix Auto-Create requires AreaFix Include",
            ));
        }
        let offers = settings
            .uplinks
            .iter()
            .map(|(address, path)| {
                let tags = path
                    .as_ref()
                    .map(|name| read_offer_list(paths, name))
                    .transpose()?;
                Ok((address.clone(), tags))
            })
            .collect::<io::Result<_>>()?;
        Ok(Self {
            settings,
            areas,
            include,
            offers,
        })
    }

    pub(super) fn sync_include(
        &self,
        db: &Database,
    ) -> std::result::Result<(), crate::toss::Error> {
        let Some(path) = &self.include else {
            return Ok(());
        };
        // The SQLite writer lock prevents parallel mail jobs from publishing out of order.
        db.write(|tx| {
            let echoes = ftn_echoes::list(tx, None)?;
            Ok(write_include(path, &echoes))
        })??;
        Ok(())
    }

    pub(super) fn forward(
        &self,
        tx: &Transaction<'_>,
        netmail: &str,
        local: &FtnAddress,
        downlink: &Link,
        tag: &str,
    ) -> Result<bool> {
        if !self.settings.auto_create
            || !valid_tag(tag)
            || conflicts(&self.areas.message, tag, &area_name(tag))
        {
            return Ok(false);
        }
        if let Some(uplink) = ftn_echoes::requested_from(tx, tag)? {
            if uplink.matches_aka(&downlink.address) {
                return Ok(false);
            }
            ftn_echoes::request(tx, tag, &downlink.address, &uplink)?;
            return Ok(true);
        }
        let links = ftn_links::list(tx)?;
        for (address, tags) in &self.offers {
            if address.matches_aka(&downlink.address)
                || tags.as_ref().is_some_and(|tags| !tags.contains(tag))
            {
                continue;
            }
            let Some(uplink) = ftn_links::find(&links, address)?
                .filter(|link| trusted(link) && link.credentials.robot.is_some())
            else {
                tracing::warn!(uplink = %address, "AreaFix uplink needs robot and packet passwords and auto-create permission");
                continue;
            };
            if !allowed(self.settings, tag, uplink) {
                continue;
            }
            let id = queue(
                tx,
                netmail,
                &MessageData {
                    orig: Some(local.clone()),
                    dest: Some(uplink.address.clone()),
                    from_name: "Imperator Uplink".into(),
                    to_name: "AreaFix".into(),
                    subject: "AreaFix uplink request".into(),
                    body: format!("+{tag}\r"),
                    attributes: Attributes::PRIVATE | Attributes::LOCAL,
                    ..MessageData::default()
                },
            )?;
            ftn_echoes::mark_uplink_export(tx, id, &uplink.address)?;
            ftn_echoes::request(tx, tag, &downlink.address, &uplink.address)?;
            tracing::info!(%tag, uplink = %uplink.address, "queued AreaFix uplink request");
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn auto_create(
        &self,
        tx: &Transaction<'_>,
        tag: &str,
        peer: &FtnAddress,
        local: &FtnAddress,
    ) -> Result<Option<Echo>> {
        if !self.settings.auto_create || !valid_tag(tag) {
            return Ok(None);
        }
        let links = ftn_links::list(tx)?;
        let Some(link) = ftn_links::find(&links, peer)?
            .filter(|link| trusted(link) && allowed(self.settings, tag, link))
        else {
            return Ok(None);
        };
        if ftn_echoes::requested_from(tx, tag)?.is_some_and(|uplink| uplink != link.address) {
            return Ok(None);
        }
        let area = area_name(tag);
        if conflicts(&self.areas.message, tag, &area) {
            tracing::warn!(%tag, "AreaFix cannot auto-create an echo that conflicts with a configured message area");
            return Ok(None);
        }
        let echo = Echo {
            tag: tag.to_owned(),
            area,
            primary: local.clone(),
        };
        ftn_echoes::create(tx, &echo)?;
        ftn_links::subscribe(tx, tag, &link.address, true)?;
        for address in ftn_echoes::take_requests(tx, tag)? {
            let downlink = links
                .iter()
                .find(|candidate| candidate.address.to_string() == address)
                .ok_or(imp_store::Error::NotFound("pending AreaFix downlink"))?;
            if allowed(self.settings, tag, downlink) {
                ftn_links::subscribe(tx, tag, &downlink.address, true)?;
            }
        }
        tracing::info!(%tag, %peer, "created AreaFix echo");
        Ok(Some(echo))
    }
}

fn conflicts(entries: &[AreaEntry<MessageArea>], tag: &str, name: &str) -> bool {
    entries.iter().any(|entry| match entry {
        AreaEntry::Area(existing) => {
            existing.name.eq_ignore_ascii_case(name)
                || existing
                    .tag
                    .as_deref()
                    .is_some_and(|existing| existing.eq_ignore_ascii_case(tag))
        }
        AreaEntry::Division(division) => conflicts(&division.children, tag, name),
    })
}

pub(super) fn allowed(settings: &Settings, tag: &str, link: &Link) -> bool {
    settings.groups.get(tag).is_none_or(|required| {
        link.groups
            .split_ascii_whitespace()
            .any(|group| group.eq_ignore_ascii_case(required))
    })
}

fn trusted(link: &Link) -> bool {
    link.auto_create
        && link
            .credentials
            .packet
            .as_ref()
            .is_some_and(|password| !password.is_empty())
}

fn valid_tag(tag: &str) -> bool {
    (1..=64).contains(&tag.len())
        && tag.as_bytes()[0].is_ascii_alphanumeric()
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn area_name(tag: &str) -> String {
    format!("af_{}", hex::encode(tag))
}

fn read_offer_list(paths: &SysPath, name: &str) -> io::Result<BTreeSet<String>> {
    const LIMIT: u64 = 1024 * 1024;
    let path = paths.resolve_existing(name).map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    File::open(&path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other(format!(
            "AreaFix uplink list exceeds 1 MiB: {}",
            path.display()
        )));
    }
    let mut tags = BTreeSet::new();
    for (index, line) in bytes
        .split(|byte| matches!(byte, b'\r' | b'\n' | 0x1a))
        .enumerate()
    {
        let Some(tag) = line
            .split(u8::is_ascii_whitespace)
            .find(|word| !word.is_empty())
        else {
            continue;
        };
        if tag.starts_with(b";") || tag.starts_with(b"#") {
            continue;
        }
        let tag = std::str::from_utf8(tag)
            .ok()
            .filter(|tag| valid_tag(tag))
            .ok_or_else(|| {
                io::Error::other(format!(
                    "Invalid AreaFix uplink tag in {} (record {})",
                    path.display(),
                    index + 1
                ))
            })?;
        tags.insert(tag.to_ascii_uppercase());
    }
    Ok(tags)
}

fn write_include(path: &Path, echoes: &[Echo]) -> io::Result<()> {
    let mut content = HEADER.to_owned();
    for echo in echoes {
        if !valid_tag(&echo.tag) || echo.area != area_name(&echo.tag) {
            return Err(io::Error::other(
                "invalid stored AreaFix tag or message area name",
            ));
        }
        write!(
            content,
            "MsgArea {}\r\n Desc {}\r\n Style EchoMail\r\n Tag {}\r\nEnd MsgArea\r\n",
            echo.area, echo.tag, echo.tag
        )
        .map_err(io::Error::other)?;
    }
    match fs::read(path) {
        Ok(old) if old == content.as_bytes() => return Ok(()),
        Ok(old) if !old.starts_with(HEADER.as_bytes()) => {
            return Err(io::Error::other(format!(
                "refusing to overwrite an unmanaged AreaFix include: {}",
                path.display()
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("invalid AreaFix include path"))?;
    fs::create_dir_all(parent)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(content.as_bytes())?;
    staged.as_file().sync_all()?;
    staged.persist(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}
