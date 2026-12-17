use std::path::Path;

use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand, ValueEnum};
use imp_config::{
    MaxCtlSettings, Severity, SystemConfig,
    squish::{AreaKind, SquishConfig},
    system_resolver,
};
use imp_core::ftn_address::{FtnAddress, FtnFlavour};
use imp_store::{
    Database, Error, ftn_echoes,
    ftn_links::{self, Link},
};

#[derive(Args)]
pub(crate) struct Options {
    /// Squish file relative to the system or resolved via Path Remap.
    #[arg(long, global = true, default_value = "squish.cfg")]
    squish: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List links and subscriptions without exposing passwords.
    List,
    /// Create a link or change only the supplied settings.
    Set(Box<Edit>),
    /// Delete a link and all its subscriptions.
    Remove { address: FtnAddress },
    /// Add or remove an echo subscription.
    Subscribe {
        address: FtnAddress,
        tag: String,
        #[arg(long)]
        remove: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Flavour {
    Normal,
    Crash,
    Hold,
    Direct,
    Immediate,
}

impl From<Flavour> for FtnFlavour {
    fn from(value: Flavour) -> Self {
        match value {
            Flavour::Normal => Self::Normal,
            Flavour::Crash => Self::Crash,
            Flavour::Hold => Self::Hold,
            Flavour::Direct => Self::Direct,
            Flavour::Immediate => Self::Immediate,
        }
    }
}

#[derive(Args)]
#[allow(clippy::struct_excessive_bools)] // Separate CLI flags with conflicts enforced by clap.
struct Edit {
    address: FtnAddress,
    /// Space-separated access groups; use an empty value to clear.
    #[arg(long)]
    groups: Option<String>,
    #[arg(long, value_enum)]
    flavour: Option<Flavour>,
    #[arg(long)]
    auto_create: Option<bool>,
    /// Prompt for an AreaFix password without echo.
    #[arg(long, conflicts_with = "clear_robot_password")]
    robot_password: bool,
    #[arg(long)]
    clear_robot_password: bool,
    /// Prompt for a packet password without echo.
    #[arg(long, conflicts_with = "clear_packet_password")]
    packet_password: bool,
    #[arg(long)]
    clear_packet_password: bool,
}

pub(crate) fn run(system: &Path, options: Options) -> Result<()> {
    let (control, diagnostics) = SystemConfig::load(system).map_err(anyhow::Error::msg)?;
    let settings = MaxCtlSettings::parse(&control).map_err(anyhow::Error::msg)?;
    let paths = system_resolver(&control, Some(&settings))?;
    let squish = SquishConfig::load(&paths, &options.squish)?;
    for diagnostic in diagnostics
        .iter()
        .chain(&settings.diagnostics)
        .chain(&squish.diagnostics)
    {
        ensure!(diagnostic.severity != Severity::Error, "{diagnostic}");
        tracing::warn!(%diagnostic, "FTN configuration diagnostic");
    }
    ensure!(
        !squish.addresses.is_empty(),
        "configure Address in squish.cfg"
    );
    let path = paths
        .resolve(&settings.v4.database_path)
        .context("resolve Path Database")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let db = Database::open(path)?;
    imp_ftn::areafix::seed(&db, &squish)?;
    match options.command {
        Command::List => db.read(|conn| {
            for link in ftn_links::list(conn)? {
                println!(
                    "{} {:?} groups={} robot-password={} packet-password={} auto-create={}",
                    link.address,
                    link.flavour,
                    link.groups,
                    link.credentials.robot.is_some(),
                    link.credentials.packet.is_some(),
                    link.auto_create
                );
            }
            for (tag, address) in ftn_links::subscriptions(conn)? {
                println!("{tag} {address}");
            }
            Ok(())
        })?,
        Command::Set(edit) => set_link(&db, &squish, &edit)?,
        Command::Remove { address } => {
            db.write(|tx| {
                let links = ftn_links::list(tx)?;
                let link = ftn_links::find(&links, &address)?.ok_or(Error::NotFound("FTN link"))?;
                ftn_links::remove(tx, &link.address)
            })?;
            println!("Removed {address}");
        }
        Command::Subscribe {
            address,
            tag,
            remove,
        } => {
            if !remove {
                ensure!(
                    squish
                        .areas
                        .iter()
                        .any(|area| area.kind == AreaKind::Echo
                            && area.tag.eq_ignore_ascii_case(&tag))
                        || !db
                            .read(|conn| ftn_echoes::list(conn, Some(&tag)))?
                            .is_empty(),
                    "unknown echo tag {tag}"
                );
            }
            let changed = db.write(|tx| {
                let links = ftn_links::list(tx)?;
                let link = ftn_links::find(&links, &address)?.ok_or(Error::NotFound("FTN link"))?;
                ftn_links::subscribe(tx, &tag, &link.address, !remove)
            })?;
            println!(
                "{tag} {address}: {}",
                if changed { "updated" } else { "unchanged" }
            );
        }
    }
    Ok(())
}

fn set_link(db: &Database, squish: &SquishConfig, edit: &Edit) -> Result<()> {
    ensure!(
        !squish
            .addresses
            .iter()
            .any(|aka| aka.matches_aka(&edit.address)),
        "cannot manage a local AKA as a peer"
    );
    let robot = edit
        .robot_password
        .then(|| rpassword::prompt_password("AreaFix password: "))
        .transpose()?;
    let packet = edit
        .packet_password
        .then(|| rpassword::prompt_password("Packet password: "))
        .transpose()?;
    db.write(|tx| {
        let links = ftn_links::list(tx)?;
        let mut link = ftn_links::find(&links, &edit.address)?
            .cloned()
            .unwrap_or_else(|| Link::new(edit.address.clone()));
        if let Some(groups) = &edit.groups {
            link.groups = groups
                .split_ascii_whitespace()
                .map(str::to_ascii_uppercase)
                .collect::<Vec<_>>()
                .join(" ");
        }
        if let Some(flavour) = edit.flavour {
            link.flavour = flavour.into();
        }
        if let Some(auto_create) = edit.auto_create {
            link.auto_create = auto_create;
        }
        if robot.is_some() || edit.clear_robot_password {
            link.credentials.robot = robot;
        }
        if packet.is_some() || edit.clear_packet_password {
            link.credentials.packet = packet;
        }
        ftn_links::put(tx, &link)
    })?;
    println!("Saved {}", edit.address);
    Ok(())
}
