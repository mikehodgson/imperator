use std::fs;
use std::path::Path;

use imp_config::ConfigCheck;
use imp_store::{Database, ftn_links};
use ratatui::{Terminal, backend::TestBackend};

use super::*;

fn press(app: &mut App, codes: &[KeyCode]) {
    for &code in codes {
        assert!(!app.key(code.into()));
    }
}

fn hotkey(app: &mut App, ch: char) {
    press(app, &[KeyCode::Char(ch)]);
}

fn replace(app: &mut App, value: &str) {
    assert!(!app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)));
    for ch in value.chars() {
        press(app, &[KeyCode::Char(ch)]);
    }
    press(app, &[KeyCode::Enter]);
}

fn screen(app: &App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).expect("test terminal");
    terminal.draw(|frame| app.draw(frame)).expect("draw");
    terminal.backend().to_string()
}

fn files(dir: &Path) -> anyhow::Result<usize> {
    Ok(fs::read_dir(dir)?.count())
}

#[test]
fn menus_edit_settings_in_place_and_add_missing_ones() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let source = dir.path().join("system.ctl");
    fs::write(&entry, b"Include system.ctl\n")?;
    fs::write(
        &source,
        b"; caf\x82\r\nSystem\r\n  Nodes 32  ; concurrent calls\r\nEnd System\r\n",
    )?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 'n');
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
    assert!(screen(&app).contains("Nodes"));
    replace(&mut app, "1000");
    assert!(app.status.contains("from 1 to 999"));
    replace(&mut app, "12");
    press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
    replace(&mut app, "soon");
    assert!(app.status.starts_with("Not changed"), "{}", app.status);
    press(&mut app, &[KeyCode::Esc]);
    hotkey(&mut app, 'a');
    press(&mut app, &[KeyCode::Enter]);
    let menu = screen(&app);
    assert!(menu.contains("Ask for alias"));
    assert!(menu.contains("[changed]"));
    assert_eq!(fs::read(&entry)?, b"Include system.ctl\n");

    press(&mut app, &[KeyCode::Esc]);
    assert!(screen(&app).contains("Save changes?"));
    hotkey(&mut app, 'y');
    assert!(app.status.contains("restart impd"), "{}", app.status);
    assert_eq!(
        fs::read(&source)?,
        b"; caf\x82\r\nSystem\r\n  Nodes 12  ; concurrent calls\r\nEnd System\r\n"
    );
    assert_eq!(
        fs::read(&entry)?,
        b"Include system.ctl\nSession Section\n    Ask Alias\nEnd Session Section\n"
    );
    assert!(!ConfigCheck::run(&entry).has_errors());
    assert!(!app.dirty());
    assert!(app.key(KeyCode::Esc.into()));
    Ok(())
}

#[test]
fn access_classes_are_added_copied_edited_and_removed_as_blocks() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let access = dir.path().join("access.ctl");
    fs::write(
        &entry,
        b"System\n    Name Test\nEnd System\nInclude access.ctl\nSession Section\n    Logon Level Normal\nEnd Session Section\n",
    )?;
    fs::write(
        &access,
        b"; classes\nAccess Normal\n    Level 30 ; normal\nEnd Access\n\nAccess Sysop\n    Level 100\nEnd Access\n",
    )?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 'a');
    press(&mut app, &[KeyCode::Enter, KeyCode::Delete]);
    hotkey(&mut app, 'y');
    assert!(app.status.starts_with("Not changed"), "{}", app.status);

    press(&mut app, &[KeyCode::F(5)]);
    replace(&mut app, "Staff");
    press(&mut app, &[KeyCode::Insert]);
    replace(&mut app, "Guest");
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
    replace(&mut app, "5");
    hotkey(&mut app, 'f');
    press(&mut app, &[KeyCode::Enter]);
    press(
        &mut app,
        &[
            KeyCode::Char(' '),
            KeyCode::Down,
            KeyCode::Char(' '),
            KeyCode::Enter,
        ],
    );
    assert!(screen(&app).contains("UploadAny DloadHidden"));
    press(
        &mut app,
        &[KeyCode::Esc, KeyCode::Home, KeyCode::Down, KeyCode::Down],
    );
    assert!(screen(&app).contains("Sysop"));
    press(&mut app, &[KeyCode::Delete]);
    hotkey(&mut app, 'y');
    let classes = screen(&app);
    assert!(classes.contains("Staff") && !classes.contains("Sysop"));

    press(&mut app, &[KeyCode::Esc, KeyCode::Enter]);
    assert!(app.status.contains("Saved access.ctl"), "{}", app.status);
    assert_eq!(
        fs::read_to_string(&access)?,
        "; classes\nAccess Normal\n    Level 30 ; normal\nEnd Access\nAccess Staff\n    Level 30 ; normal\nEnd Access\n\nAccess Guest\n    Level 5\n    Flags UploadAny DloadHidden\nEnd Access\n"
    );
    assert!(!ConfigCheck::run(&entry).has_errors());
    Ok(())
}

#[test]
fn list_entries_are_validated_and_discarding_writes_nothing() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let original = b"System\n    Name Test\nEnd System\n";
    fs::write(&entry, original)?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 's');
    press(&mut app, &[KeyCode::Enter]);
    hotkey(&mut app, 'd');
    press(&mut app, &[KeyCode::Enter, KeyCode::Insert]);
    replace(&mut app, "nonsense");
    assert!(app.status.starts_with("Not changed"), "{}", app.status);
    replace(&mut app, "10.0.0.0/8");
    assert!(screen(&app).contains("10.0.0.0/8"));
    press(&mut app, &[KeyCode::Esc]);
    assert!(screen(&app).contains("1 entry"));
    press(&mut app, &[KeyCode::Esc]);
    hotkey(&mut app, 'n');
    assert!(!app.dirty());
    assert_eq!(fs::read(&entry)?, original);
    assert_eq!(files(dir.path())?, 1);

    press(&mut app, &[KeyCode::Home, KeyCode::Enter, KeyCode::Enter]);
    replace(&mut app, "Proposed");
    assert!(!app.key(KeyCode::Esc.into()));
    assert!(screen(&app).contains("Save changes?"));
    hotkey(&mut app, 'c');
    assert!(app.dirty());
    press(&mut app, &[KeyCode::F(1)]);
    assert!(screen(&app).contains("Del restores the default"));
    Ok(())
}

#[test]
fn external_changes_and_failed_replacements_do_not_publish() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let extra = dir.path().join("extra.ctl");
    let original = b"System\nName Original\nEnd System\nInclude extra.ctl\n";
    fs::write(&entry, original)?;
    fs::write(&extra, b"; valid\n")?;
    let mut app = App::open(&entry);
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
    replace(&mut app, "Proposed");
    fs::write(&extra, b"; externally updated\n")?;
    press(&mut app, &[KeyCode::Esc]);
    hotkey(&mut app, 'y');
    assert!(app.status.contains("reopen"), "{}", app.status);
    assert!(app.dirty());
    assert_eq!(fs::read(&entry)?, original);

    let mut app = App::open(&entry);
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
    replace(&mut app, "Proposed");
    let permissions = fs::metadata(&entry)?.permissions();
    let mut read_only = permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&entry, read_only)?;
    press(&mut app, &[KeyCode::Esc]);
    hotkey(&mut app, 'y');
    fs::set_permissions(&entry, permissions)?;
    assert!(app.status.contains("recovery directory"), "{}", app.status);
    assert_eq!(fs::read(&entry)?, original);
    let backup = fs::read_dir(dir.path())?
        .filter_map(Result::ok)
        .find(|file| {
            file.file_name()
                .to_string_lossy()
                .starts_with(".impcfg-backup-")
        })
        .ok_or_else(|| anyhow::anyhow!("missing recovery directory"))?;
    assert_eq!(fs::read(backup.path().join("max.ctl"))?, original);
    Ok(())
}

#[test]
fn diagnostics_hide_parser_text() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    fs::write(
        &entry,
        b"System\nName Original\nEnd System\nAccess Sysop\nLevel value-not-for-output\nEnd Access\n",
    )?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 'c');
    press(&mut app, &[KeyCode::Enter]);
    let check = screen(&app);
    assert!(check.contains("max.ctl:5"));
    assert!(!check.contains("value-not-for-output"));
    Ok(())
}

#[test]
fn passwords_remain_masked_and_conflicts_are_reported() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let database = Database::open(dir.path().join("Imperator.db"))?;
    let mut link = ftn_links::Link::new("1:2/3".parse()?);
    link.credentials.robot = Some("old-test-password".into());
    link.credentials.packet = Some("packet".into());
    database.write(|tx| ftn_links::put(tx, &link))?;
    drop(database);
    fs::write(&entry, b"System\nName Original\nEnd System\n")?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 'm');
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Enter]);
    for ch in "new-test-password".chars() {
        press(&mut app, &[KeyCode::Char(ch)]);
    }
    let input = screen(&app);
    assert!(input.contains("*****************"));
    assert!(!input.contains("new-test-password"));
    press(&mut app, &[KeyCode::Enter]);
    let rows = screen(&app);
    assert!(rows.contains("AreaFix password: changed"));
    assert!(!rows.contains("old-test-password"));

    let database = Database::open(dir.path().join("Imperator.db"))?;
    link.credentials.robot = Some("external-change".into());
    database.write(|tx| ftn_links::put(tx, &link))?;
    drop(database);
    press(&mut app, &[KeyCode::Esc, KeyCode::Esc]);
    hotkey(&mut app, 'y');
    assert!(app.status.contains("changed; reopen"), "{}", app.status);
    assert!(!screen(&app).contains("external-change"));

    let mut app = App::open(&entry);
    hotkey(&mut app, 'm');
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Enter]);
    replace(&mut app, "new-test-password");
    press(&mut app, &[KeyCode::Esc, KeyCode::Esc]);
    hotkey(&mut app, 'y');
    assert!(app.status.contains("no restart needed"), "{}", app.status);
    let stored = Database::inspect_existing(&dir.path().join("Imperator.db"), ftn_links::list)?;
    assert_eq!(
        stored[0].credentials.robot.as_deref(),
        Some("new-test-password")
    );
    assert_eq!(stored[0].credentials.packet, link.credentials.packet);
    Ok(())
}
