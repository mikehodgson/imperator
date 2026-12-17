//! Bridge between legacy Squish settings and the native subscription store.

mod robot;
mod uplink;
pub use robot::Robot;

use max_config::squish::{AreaKind, SquishConfig};
use max_core::ftn_address::FtnAddress;
use max_store::{
    Database, Error, Result,
    ftn_links::{self, Link},
};

/// Imports the merged Squish configuration exactly once.
///
/// # Errors
/// Returns validation or database errors without recording a partial import.
pub fn seed(db: &Database, config: &SquishConfig) -> Result<()> {
    db.write(|tx| {
        if ftn_links::initialized(tx)? {
            return Ok(());
        }
        let mut links = Vec::<Link>::new();
        for (address, password) in &config.passwords {
            let index = index_link(&mut links, address)?;
            links[index].credentials.packet = Some(password.as_str().to_owned());
        }
        let mut subscriptions = Vec::new();
        for area in config
            .areas
            .iter()
            .filter(|area| area.kind == AreaKind::Echo)
        {
            for address in &area.links {
                if config.addresses.iter().any(|aka| aka.matches_aka(address)) {
                    continue;
                }
                let index = index_link(&mut links, address)?;
                subscriptions.push((&area.tag, index));
            }
        }
        for link in &links {
            ftn_links::put(tx, link)?;
        }
        for (tag, index) in subscriptions {
            ftn_links::subscribe(tx, tag, &links[index].address, true)?;
        }
        ftn_links::mark_initialized(tx)
    })
}

fn index_link(links: &mut Vec<Link>, address: &FtnAddress) -> Result<usize> {
    if let Some(link) = ftn_links::find(links, address)? {
        let canonical = link.address.clone();
        let index = links
            .iter()
            .position(|link| link.address == canonical)
            .ok_or(Error::NotFound("FTN link"))?;
        if links[index].address.domain.is_none() && address.domain.is_some() {
            links[index].address.domain.clone_from(&address.domain);
        }
        Ok(index)
    } else {
        links.push(Link::new(address.clone()));
        Ok(links.len() - 1)
    }
}
