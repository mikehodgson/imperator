use std::fs;

use super::*;
use imp_config::{AreaDefinitions, MaxCtlSettings, MenuDefinitions};

fn select(guided: &mut Guided, edits: &Edits, group: Group, label: &str) -> Result<()> {
    guided.group = Group::ALL
        .iter()
        .position(|item| *item == group)
        .context("unknown group")?;
    guided.rebuild(edits.control.as_ref().context("missing control")?);
    guided.selected = guided
        .rows
        .iter()
        .position(|row| row.label == label)
        .with_context(|| format!("missing row {label}"))?;
    Ok(())
}

fn stage(guided: &mut Guided, edits: &Edits, text: &str, insert: bool) -> Result<()> {
    guided.open_input(insert)?;
    let input = guided.input.take().context("missing input")?;
    guided.stage(
        edits.control.as_ref().context("missing control")?,
        &input.target,
        Some(text),
        &input.label,
    )
}

fn draft(guided: &Guided) -> Result<&Draft> {
    guided.draft.as_ref().context("missing draft")
}

#[test]
fn blocks_new_broken_references_without_blocking_legacy_warnings() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let original = b"System\nNodes 32\nListen Telnet 127.0.0.1:2323\nEnd System\n\
        Access Staff\nLevel 100\nEnd Access\n\
        Menu Main\nLink_Menu Missing \"0|Staff\" Legacy\nEnd Menu\n";
    fs::write(&entry, original)?;
    let mut edits = Edits::open(&entry);
    let mut guided = Guided::open(edits.control.as_ref().context("missing control")?)?;

    select(&mut guided, &edits, Group::System, "+ System setting")?;
    stage(&mut guided, &edits, "Path Database ../escape.db", false)?;
    assert!(guided.save(&mut edits).is_err());
    assert!(
        draft(&guided)?
            .check
            .diagnostics
            .iter()
            .any(|d| d.message.contains("Path cannot be resolved"))
    );
    assert!(!guided.key(KeyCode::Char('d').into(), &mut edits));

    select(&mut guided, &edits, Group::Access, "[Access Staff]")?;
    stage(&mut guided, &edits, "Access Operators", false)?;
    assert!(guided.save(&mut edits).is_err());
    assert!(
        draft(&guided)?
            .check
            .diagnostics
            .iter()
            .any(|d| d.message.contains("undefined access class"))
    );
    assert_eq!(fs::read(&entry)?, original);
    assert!(!guided.key(KeyCode::Char('d').into(), &mut edits));

    select(
        &mut guided,
        &edits,
        Group::Network,
        "System / Listen Telnet",
    )?;
    stage(&mut guided, &edits, "Listen Telnet off", false)?;
    select(&mut guided, &edits, Group::Access, "Access Staff / Level")?;
    stage(&mut guided, &edits, "Level 110", false)?;
    guided.save(&mut edits)?;
    let (config, _) = SystemConfig::load(&entry)?;
    assert_eq!(
        MaxCtlSettings::parse(&config)?
            .v4
            .listener(imp_config::Transport::Telnet),
        None
    );
    assert_eq!(
        imp_config::AccessDefinitions::parse(&config)?.classes[0].level,
        110
    );
    Ok(())
}

#[test]
fn creates_edits_and_removes_areas_and_menus() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    fs::write(
        &entry,
        b"\xef\xbb\xbfSystem\nName Caf\xc3\xa9\nEnd System\nSession\nFirst Menu Files\nEnd Session\n",
    )?;
    fs::create_dir(dir.path().join("Downloads"))?;
    let mut edits = Edits::open(&entry);
    let mut guided = Guided::open(edits.control.as_ref().context("missing control")?)?;
    select(&mut guided, &edits, Group::Menus, "+ Menu")?;
    stage(
        &mut guided,
        &edits,
        "Menu Files\n    Title Café files\nEnd Menu",
        false,
    )?;
    select(&mut guided, &edits, Group::Areas, "+ Message area")?;
    stage(
        &mut guided,
        &edits,
        "MsgArea Local\n    Style Squish Local Pub\nEnd MsgArea",
        false,
    )?;
    select(&mut guided, &edits, Group::Areas, "+ File area")?;
    stage(
        &mut guided,
        &edits,
        "FileArea Local\n    Download Downloads\n    MenuName Main Files\nEnd FileArea",
        false,
    )?;
    guided.save(&mut edits)?;

    select(
        &mut guided,
        &edits,
        Group::Areas,
        "FileArea Local / Download",
    )?;
    stage(&mut guided, &edits, "Download DoesNotExist", false)?;
    assert!(guided.save(&mut edits).is_err());
    select(
        &mut guided,
        &edits,
        Group::Areas,
        "FileArea Local / Download",
    )?;
    stage(&mut guided, &edits, "Download Downloads", false)?;
    assert!(guided.draft.is_none());
    select(&mut guided, &edits, Group::Menus, "Menu Files / Title")?;
    stage(&mut guided, &edits, "Title Café downloads", false)?;
    guided.save(&mut edits)?;
    let (config, _) = SystemConfig::load(&entry)?;
    assert_eq!(
        MenuDefinitions::parse(&config)?.menus[0].title.as_deref(),
        Some("Café downloads")
    );
    select(&mut guided, &edits, Group::Menus, "Session / First")?;
    stage(&mut guided, &edits, "First Menu Missing", false)?;
    assert!(guided.save(&mut edits).is_err());
    assert!(!guided.key(KeyCode::Char('d').into(), &mut edits));

    select(&mut guided, &edits, Group::Menus, "[Menu Files]")?;
    guided.remove(edits.control.as_ref())?;
    assert!(guided.save(&mut edits).is_err());
    select(&mut guided, &edits, Group::Areas, "[FileArea Local]")?;
    guided.remove(edits.control.as_ref())?;
    select(&mut guided, &edits, Group::Areas, "[MsgArea Local]")?;
    guided.remove(edits.control.as_ref())?;
    guided.save(&mut edits)?;
    let (config, _) = SystemConfig::load(&entry)?;
    let areas = AreaDefinitions::parse(&config)?;
    assert!(areas.message.is_empty() && areas.file.is_empty());
    assert_eq!(MenuDefinitions::parse(&config)?.menus, []);
    assert!(!ConfigCheck::run(&entry).has_errors());
    Ok(())
}

#[test]
fn schedules_events_without_clobbering_a_concurrently_created_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let file = dir.path().join("events0a.bbs");
    fs::write(
        &entry,
        b"System\nTask 10\nEvent Action 30 pack exclusive maintenance\nEnd System\n",
    )?;
    let mut edits = Edits::open(&entry);
    let mut guided = Guided::open(edits.control.as_ref().context("missing control")?)?;
    select(&mut guided, &edits, Group::Events, "+ Scheduled event")?;
    assert!(stage(&mut guided, &edits, "Event All 12:99", false).is_err());
    stage(&mut guided, &edits, "Event All 23:30 24:00 exit=99", false)?;
    assert!(guided.save(&mut edits).is_err());
    assert!(!file.exists());
    assert!(!guided.key(KeyCode::Char('d').into(), &mut edits));
    select(&mut guided, &edits, Group::Events, "+ Scheduled event")?;
    stage(&mut guided, &edits, "Event All 23:30 24:00 exit=30", false)?;
    fs::write(&file, b"; outside editor\r\n")?;
    assert!(guided.save(&mut edits).is_err());
    assert_eq!(fs::read(&file)?, b"; outside editor\r\n");

    let mut edits = Edits::open(&entry);
    let mut guided = Guided::open(edits.control.as_ref().context("missing control")?)?;
    select(&mut guided, &edits, Group::Events, "+ Scheduled event")?;
    stage(&mut guided, &edits, "Event All 23:30 24:00 exit=30", false)?;
    guided.save(&mut edits)?;
    select(&mut guided, &edits, Group::Events, "Event 1")?;
    stage(&mut guided, &edits, "Event Mon 23:00 24:00 exit=30", false)?;
    guided.save(&mut edits)?;
    assert_eq!(
        fs::read(&file)?,
        b"; outside editor\r\nEvent Mon 23:00 24:00 exit=30\r\n"
    );
    let check = ConfigCheck::run(&entry);
    assert!(!check.has_errors());
    assert_eq!(check.count(Severity::Warning), 0);
    assert_eq!(check.summary.events, 1);
    select(&mut guided, &edits, Group::Events, "Event 1")?;
    guided.remove(edits.control.as_ref())?;
    guided.save(&mut edits)?;
    assert_eq!(ConfigCheck::run(&entry).summary.events, 0);
    assert!(fs::read(&file)?.starts_with(b"; outside editor\r\n"));
    Ok(())
}

#[test]
fn creates_the_first_event_and_edits_archiver_definitions_in_place() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let archives = dir.path().join("compress.cfg");
    fs::write(&entry, b"Reader\nArchivers compress.cfg\nEnd Reader\n")?;
    fs::write(&archives, b"; caf\x82\r\nArchiver ZIP\r\n DOS Add old-argument ; keep\r\n NT Add other-command\r\n End Archiver\r\n")?;
    let mut edits = Edits::open(&entry);
    let mut guided = Guided::open(edits.control.as_ref().context("missing control")?)?;
    select(&mut guided, &edits, Group::Events, "+ Scheduled event")?;
    stage(&mut guided, &edits, "Event All 20:00 23:00 bells=2", false)?;
    guided.save(&mut edits)?;
    let file = dir.path().join("events00.bbs");
    assert_eq!(fs::read(&file)?, b"Event All 20:00 23:00 bells=2\n");
    assert!(guided.status.contains("no prior version"));

    select(&mut guided, &edits, Group::Transfers, "Archiver / Add")?;
    stage(&mut guided, &edits, "DOS Add zip-new-argument", false)?;
    assert!(
        draft(&guided)?
            .changes
            .iter()
            .all(|change| !change.contains("zip-new-argument"))
    );
    guided.save(&mut edits)?;
    assert_eq!(fs::read(&archives)?, b"; caf\x82\r\nArchiver ZIP\r\n DOS Add zip-new-argument ; keep\r\n NT Add other-command\r\n End Archiver\r\n");
    assert_eq!(ConfigCheck::run(&entry).summary.archivers, 1);
    Ok(())
}
