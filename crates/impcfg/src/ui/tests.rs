use std::fs;

use imp_config::{ConfigCheck, MaxCtlSettings, SystemConfig};
use imp_store::{Database, ftn_links};
use ratatui::{Terminal, backend::TestBackend};

use super::*;

fn key(app: &mut App, code: KeyCode) {
    assert!(!app.key(code.into()));
}

fn screen(app: &App) -> String {
    let Ok(mut terminal) = Terminal::new(TestBackend::new(105, 18));
    let Ok(_) = terminal.draw(|frame| app.draw(frame));
    terminal.backend().to_string()
}

fn replace_input(app: &mut App, value: &str) {
    assert!(!app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)));
    for ch in value.chars() {
        key(app, KeyCode::Char(ch));
    }
    key(app, KeyCode::Enter);
}

#[test]
fn guided_editor_reviews_and_saves_nodes_in_their_original_source() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let source = dir.path().join("system.ctl");
    let original = b"; caf\x82\r\nSystem\r\n  Nodes 32  ; concurrent calls\r\nEnd System\r\n";
    fs::write(&entry, b"Include system.ctl\n")?;
    fs::write(&source, original)?;
    let mut app = App::new(Edits::open(&entry));
    for code in [
        KeyCode::F(2),
        KeyCode::Right,
        KeyCode::Right,
        KeyCode::Down,
        KeyCode::Down,
        KeyCode::Enter,
    ] {
        key(&mut app, code);
    }
    assert!(screen(&app).contains("Nodes 32"));
    replace_input(&mut app, "Include elsewhere.ctl");
    assert!(screen(&app).contains("Keep the original keyword"));
    replace_input(&mut app, "Nodes 0");
    key(&mut app, KeyCode::F(3));
    assert!(screen(&app).contains("system.ctl:3:"));
    key(&mut app, KeyCode::Char('r'));
    key(&mut app, KeyCode::Enter);
    assert!(screen(&app).contains("Fix the configuration errors"));
    assert_eq!(fs::read(&source)?, original);
    assert_eq!(fs::read_dir(dir.path())?.count(), 2);

    for code in [KeyCode::Esc, KeyCode::Down, KeyCode::Down, KeyCode::Enter] {
        key(&mut app, code);
    }
    replace_input(&mut app, "Nodes 12");
    key(&mut app, KeyCode::Char('r'));
    assert!(screen(&app).contains("Nodes 12"));
    assert_eq!(fs::read(&source)?, original);
    key(&mut app, KeyCode::Enter);
    assert!(screen(&app).contains("restart impd"));
    assert_eq!(fs::read(&entry)?, b"Include system.ctl\n");
    assert_eq!(
        fs::read(&source)?,
        b"; caf\x82\r\nSystem\r\n  Nodes 12  ; concurrent calls\r\nEnd System\r\n"
    );
    assert!(!ConfigCheck::run(&entry).has_errors());
    Ok(())
}

#[test]
fn keyboard_navigation_and_contextual_help() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("missing.ctl");
    let mut app = App::new(Edits::open(&path));
    for code in [KeyCode::Left, KeyCode::F(1)] {
        key(&mut app, code);
    }
    let help = screen(&app);
    assert!(help.contains("Help: Diagnostics"));
    assert!(help.contains("F1/Esc: Close help"));
    key(&mut app, KeyCode::Esc);
    assert!(screen(&app).contains("missing.ctl:1:1"));
    assert!(app.key(KeyCode::Char('q').into()));
    Ok(())
}

#[test]
fn previews_and_replaces_only_the_name_bytes_in_an_include() -> anyhow::Result<()> {
    for (bom, original, expected) in [
        (
            true,
            &b"\xef\xbb\xbfSystem\n\tName Old Board ; keep\n\tNewKeyword unknown\nEnd System"[..],
            &b"\xef\xbb\xbfSystem\n\tName \"Caf\xc3\xa9 % ;\" ; keep\n\tNewKeyword unknown\nEnd System"[..],
        ),
        (
            false,
            &b"; caf\x82\r\nSystem\r\n  NaMe \"Old Board\"  ; keep\r\n  Unknown yes\r\nEnd System\r\n"[..],
            &b"; caf\x82\r\nSystem\r\n  NaMe \"Caf\x82 % ;\"  ; keep\r\n  Unknown yes\r\nEnd System\r\n"[..],
        ),
    ] {
        let dir = tempfile::tempdir()?;
        let entry = dir.path().join("max.ctl");
        let source = dir.path().join("identity.ctl");
        let other = dir.path().join("extension.ctl");
        let entry_text = b"Include identity.ctl\nInclude extension.ctl\n";
        fs::write(&entry, entry_text)?;
        fs::write(&source, original)?;
        fs::write(&other, b"; keep unchanged\n")?;
        let mut edits = Edits::open(if bom { &entry } else { dir.path() });
        edits.stage_name("Café % ;".into())?;
        assert_eq!(fs::read(&source)?, original);
        assert_eq!(fs::read_dir(dir.path())?.count(), 3);
        let saved = edits.save_name()?;
        assert!(saved.sync_error.is_none());
        assert_eq!(fs::read(&saved.backup)?, original);
        assert_eq!(fs::read(&source)?, expected);
        assert_eq!(fs::read(&entry)?, entry_text);
        assert_eq!(fs::read(&other)?, b"; keep unchanged\n");
        let (config, _) = SystemConfig::load(&entry)?;
        assert_eq!(MaxCtlSettings::parse(&config)?.system.name.as_deref(), Some("Café % ;"));
        assert!(!ConfigCheck::run(&entry).has_errors());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(fs::metadata(&source)?.permissions().mode() & 0o077, 0);
            assert_eq!(fs::metadata(saved.backup.parent().unwrap_or(&saved.backup))?.permissions().mode() & 0o077, 0);
        }
    }
    Ok(())
}

#[test]
fn discard_validation_and_external_changes_do_not_publish() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let referenced = dir.path().join("extra.ctl");
    let original = b"System\nName Original\nEnd System\nInclude extra.ctl\n";
    fs::write(&entry, original)?;
    fs::write(
        &referenced,
        b"Access Sysop\nLevel value-not-for-output\nEnd Access\n",
    )?;
    let mut app = App::new(Edits::open(dir.path()));
    assert!(
        app.edits
            .stage_name("incompatible \u{1f642}".into())
            .is_err()
    );
    app.edits.stage_name("Proposed".into())?;
    assert!(app.edits.check().has_errors());
    assert!(app.edits.save_name().is_err());
    app.select_group(DIAGNOSTICS);
    let diagnostics = screen(&app);
    assert!(diagnostics.contains("extra.ctl:2"));
    assert!(!diagnostics.contains("value-not-for-output"));
    key(&mut app, KeyCode::Char('d'));
    assert_eq!(fs::read_dir(dir.path())?.count(), 2);
    assert_eq!(fs::read(&entry)?, original);

    fs::write(&referenced, b"; valid\n")?;
    let mut edits = Edits::open(&entry);
    edits.stage_name("Proposed".into())?;
    fs::write(&referenced, b"; externally updated\n")?;
    assert!(edits.save_name().is_err());
    assert!(edits.dirty());
    assert_eq!(fs::read(&entry)?, original);
    assert_eq!(fs::read(&referenced)?, b"; externally updated\n");
    Ok(())
}

#[test]
fn rejected_file_replacement_leaves_the_original_and_a_recovery_copy() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let original = b"System\nName Original\nEnd System\n";
    fs::write(&entry, original)?;
    let permissions = fs::metadata(&entry)?.permissions();
    let mut read_only = permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&entry, read_only)?;
    let mut edits = Edits::open(&entry);
    edits.stage_name("Proposed".into())?;
    let result = edits.save_name();
    fs::set_permissions(&entry, permissions)?;
    assert!(result.is_err_and(|error| error.to_string().contains("recovery directory")));
    assert!(edits.dirty());
    assert_eq!(fs::read(&entry)?, original);
    let backup = fs::read_dir(dir.path())?
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".impcfg-backup-")
        })
        .ok_or_else(|| anyhow::anyhow!("missing recovery directory"))?;
    assert_eq!(fs::read(backup.path().join("max.ctl"))?, original);
    Ok(())
}

#[test]
fn passwords_remain_masked_and_conflicts_do_not_undo_a_prior_file_save() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let database = Database::open(dir.path().join("Imperator.db"))?;
    let mut link = ftn_links::Link::new("1:2/3".parse()?);
    link.credentials.robot = Some("old-test-password".into());
    link.credentials.packet = Some("packet".into());
    database.write(|tx| ftn_links::put(tx, &link))?;
    drop(database);
    fs::write(&entry, b"System\nName Original\nEnd System\n")?;
    let mut app = App::new(Edits::open(&entry));
    app.edits.stage_name("Changed".into())?;
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Enter);
    for ch in "new-test-password".chars() {
        key(&mut app, KeyCode::Char(ch));
    }
    assert!(screen(&app).contains("********"));
    assert!(!screen(&app).contains("new-test-password"));
    key(&mut app, KeyCode::Enter);
    let review = screen(&app);
    assert!(review.contains("replace (hidden)"));
    assert!(!review.contains("old-test-password"));
    assert!(!review.contains("new-test-password"));
    key(&mut app, KeyCode::Enter);
    assert!(app.status.contains("restart impd"));
    assert!(app.edits.password.is_some());
    assert_eq!(fs::read(&entry)?, b"System\nName \"Changed\"\nEnd System\n");

    let database = Database::open(dir.path().join("Imperator.db"))?;
    link.credentials.robot = Some("external-change".into());
    database.write(|tx| ftn_links::put(tx, &link))?;
    key(&mut app, KeyCode::Enter);
    assert!(app.status.contains("changed; reopen"));
    assert!(app.edits.password.is_some());
    assert!(!screen(&app).contains("external-change"));
    drop(database);
    let mut reopened = Edits::open(&entry);
    reopened.stage_password(0, Some("new-test-password".into()))?;
    reopened.save_password()?;
    let stored = Database::inspect_existing(&dir.path().join("Imperator.db"), ftn_links::list)?;
    assert_eq!(
        stored[0].credentials.robot.as_deref(),
        Some("new-test-password")
    );
    assert_eq!(stored[0].credentials.packet, link.credentials.packet);
    Ok(())
}
