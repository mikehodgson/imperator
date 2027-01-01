//! Preflight the staged mailer configuration without creating spool files.

use anyhow::{Result, ensure};
use imp_config::{MaxCtlSettings, system_resolver};
use imp_core::ftn_address::FtnFlavour;
use imp_ftn::bso::Destination;

use crate::{ctl::Control, model::Draft, squish::Squish};

pub(crate) fn validate(control: &Control, draft: &Draft, staged: Option<&Squish>) -> Result<()> {
    let settings = MaxCtlSettings::parse(&draft.config)
        .map_err(|_| anyhow::anyhow!("Cannot validate the mailer configuration"))?;
    let paths = system_resolver(&draft.config, Some(&settings))
        .map_err(|_| anyhow::anyhow!("Cannot resolve mailer paths"))?;
    let binkp = &settings.v4.binkp;
    let (baseline, _) = control
        .load_candidates(&std::collections::BTreeMap::new())
        .map_err(|_| anyhow::anyhow!("Cannot inspect the original mailer configuration"))?;
    let original = MaxCtlSettings::parse(&baseline)
        .map_err(|_| anyhow::anyhow!("Cannot inspect the original mailer configuration"))?;
    let old_paths = system_resolver(&baseline, Some(&original))
        .map_err(|_| anyhow::anyhow!("Cannot resolve original mailer paths"))?;
    let old_file = old_paths
        .resolve(original.v4.binkp.squish.as_deref().unwrap_or("squish.cfg"))
        .map_err(|_| anyhow::anyhow!("Cannot resolve original Squish path"))?;
    let new_file = paths
        .resolve(binkp.squish.as_deref().unwrap_or("squish.cfg"))
        .map_err(|_| anyhow::anyhow!("Cannot resolve selected Squish path"))?;
    let changed = old_file != new_file;
    if binkp.listen.is_none()
        && binkp.peers.is_empty()
        && !staged.is_some_and(Squish::dirty)
        && !changed
    {
        return Ok(());
    }
    if let Some(staged) = staged.filter(|squish| squish.dirty()) {
        ensure!(
            staged.file == new_file,
            "The selected Squish file changed while edits were staged; restore the selection before saving"
        );
    }
    ensure!(
        !draft.config.files.contains(&new_file),
        "Squish configuration cannot also be a loaded control file"
    );
    let opened;
    let selected = if let Some(staged) = staged.filter(|squish| squish.file == new_file) {
        staged
    } else {
        opened = Squish::open(&draft.config)
            .map_err(|_| anyhow::anyhow!("Cannot open the selected Squish configuration"))?;
        &opened
    };
    ensure!(
        selected.exists(),
        "The selected Squish configuration does not exist"
    );
    let squish = selected.parsed(&paths)?;
    for inbound in &squish.inbound {
        directory(&paths, &inbound.path)?;
    }
    for base in &squish.outbound {
        directory(&paths, &base.path)?;
    }
    if binkp.listen.is_none() && binkp.peers.is_empty() {
        return Ok(());
    }
    ensure!(
        !squish.addresses.is_empty() && !binkp.peers.is_empty(),
        "Configure a Squish address and at least one binkp peer"
    );
    squish
        .inbound
        .iter()
        .find(|dir| !dir.no_arc && !dir.no_pkt && !dir.no_echo)
        .ok_or_else(|| anyhow::anyhow!("Configure an unrestricted Squish NetFile inbound"))?;
    ensure!(!squish.outbound.is_empty(), "Configure a Squish Outbound");
    for peer in &binkp.peers {
        let (base, zone) = squish
            .outbound_for(peer.address.zone)
            .ok_or_else(|| anyhow::anyhow!("No outbound route for a binkp peer"))?;
        let destination = Destination::new(&paths, &base.path, zone, &peer.address)
            .map_err(|_| anyhow::anyhow!("Invalid binkp peer outbound route"))?;
        for flavour in [
            FtnFlavour::Normal,
            FtnFlavour::Crash,
            FtnFlavour::Hold,
            FtnFlavour::Direct,
            FtnFlavour::Immediate,
        ] {
            destination
                .packet(flavour)
                .and_then(|_| destination.flow(flavour))
                .map_err(|_| anyhow::anyhow!("Invalid binkp peer outbound route"))?;
        }
    }
    Ok(())
}

fn directory(paths: &imp_paths::SysPath, value: &str) -> Result<()> {
    let path = paths
        .resolve(value)
        .map_err(|_| anyhow::anyhow!("Invalid Squish spool path"))?;
    match std::fs::metadata(path) {
        Ok(metadata) => ensure!(metadata.is_dir(), "Squish spool path is not a directory"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => anyhow::bail!("Cannot inspect Squish spool path"),
    }
    Ok(())
}
