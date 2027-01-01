use std::fs;
use std::path::Path;

use imp_config::ConfigCheck;
use imp_store::{Database, ftn_areafix, ftn_links, messages};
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

fn mail_menu(app: &mut App) {
    for _ in 0..3 {
        hotkey(app, 'm');
    }
    press(app, &[KeyCode::Enter]);
}

fn select_mail(app: &mut App, label: &str) {
    let Some(Window::Menu(menu, row)) = app.stack.last_mut() else {
        panic!("mail menu not open");
    };
    *row = menu
        .items
        .iter()
        .position(|item| item.0 == label)
        .expect("menu item");
    press(app, &[KeyCode::Enter]);
}

fn configure_peer(app: &mut App, address: &str, endpoint: &str, password: &str) {
    select_mail(app, "Binkp peers");
    press(app, &[KeyCode::Insert]);
    typed(app, &format!("{address} {endpoint}"));
    assert!(app.dialog.is_none(), "{}", app.status);
    assert!(screen(app).contains("UNSECURED"));
    press(app, &[KeyCode::Char('p')]);
    for ch in password.chars() {
        press(app, &[KeyCode::Char(ch)]);
    }
    assert!(!screen(app).contains(password));
    press(app, &[KeyCode::Enter]);
    assert!(app.dialog.is_none(), "{}", app.status);
    assert!(!screen(app).contains(password));
    press(app, &[KeyCode::Esc]);
}

fn configure_text(app: &mut App, label: &str, value: &str) {
    select_mail(app, label);
    replace(app, value);
    assert!(app.dialog.is_none(), "{}", app.status);
}

#[tokio::test]
async fn binkp_tui_configured_nodes_exchange() -> anyhow::Result<()> {
    use imp_config::{MaxCtlSettings, SystemConfig, system_resolver};
    use imp_core::syslog::{LogMode, SysLog, SysLogOptions};
    use imp_ftn::{
        binkp::Mailer,
        bso::{Destination, Flavour},
    };
    use std::sync::Arc;
    use tokio::net::TcpListener;

    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir()?;
    for (site, address) in [(&a, "2:244/1"), (&b, "2:244/2")] {
        fs::write(
            site.path().join("max.ctl"),
            b"System\nName Test\nEnd System\n",
        )?;
        fs::write(
            site.path().join("mail.cfg"),
            format!("Address {address}\nNetFile in\nOutbound out\n"),
        )?;
        fs::create_dir(site.path().join("in"))?;
        fs::create_dir(site.path().join("out"))?;
    }
    let mut receiver = App::open(&b.path().join("max.ctl"));
    mail_menu(&mut receiver);
    configure_text(&mut receiver, "Binkp Squish file", "mail.cfg");
    configure_text(&mut receiver, "Binkp listener", "127.0.0.1:0");
    select_mail(&mut receiver, "Binkp automatic mail jobs");
    press(&mut receiver, &[KeyCode::Down, KeyCode::Enter]);
    configure_peer(&mut receiver, "2:244/1", "-", "session-test-secret");
    assert!(receiver.save(), "{}", receiver.status);
    let (control, _) = SystemConfig::load(b.path().join("max.ctl"))?;
    let settings = MaxCtlSettings::parse(&control)?;
    let listener = TcpListener::bind(settings.v4.binkp.listen.context("listener")?).await?;
    let endpoint = listener.local_addr()?;
    let options = SysLogOptions {
        mode: LogMode::TRACE,
        ..SysLogOptions::default()
    };
    let receiver_log = Arc::new(SysLog::open(b.path().join("max.log"), options.clone())?);
    let receiver_mailer = Mailer::load(
        system_resolver(&control, Some(&settings))?,
        &control,
        &settings.v4,
        None,
    )?
    .with_system_log(Some(receiver_log), None);
    configure_text(&mut receiver, "Binkp listener", "off");
    assert!(receiver.save(), "{}", receiver.status);
    let (disabled, _) = SystemConfig::load(b.path().join("max.ctl"))?;
    assert!(MaxCtlSettings::parse(&disabled)?.v4.binkp.listen.is_none());

    let mut sender = App::open(&a.path().join("max.ctl"));
    mail_menu(&mut sender);
    configure_text(&mut sender, "Binkp Squish file", "mail.cfg");
    select_mail(&mut sender, "Binkp automatic mail jobs");
    press(&mut sender, &[KeyCode::Down, KeyCode::Enter]);
    configure_peer(
        &mut sender,
        "2:244/2",
        &endpoint.to_string(),
        "session-test-secret",
    );
    assert!(sender.save(), "{}", sender.status);
    let (control, _) = SystemConfig::load(a.path().join("max.ctl"))?;
    let settings = MaxCtlSettings::parse(&control)?;
    let paths = system_resolver(&control, Some(&settings))?;
    let destination = Destination::new(&paths, "out", 2, &"2:244/2".parse()?)?;
    let packet = destination.packet(Flavour::Normal)?;
    fs::write(&packet, b"queued mail")?;
    let sender_log = Arc::new(SysLog::open(a.path().join("max.log"), options)?);
    let sender_mailer =
        Mailer::load(paths, &control, &settings.v4, None)?.with_system_log(Some(sender_log), None);
    let accept = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        receiver_mailer.accept(stream).await
    });
    sender_mailer.poll(&"2:244/2".parse()?).await?;
    accept.await??;
    assert!(!packet.exists());
    let delivery = fs::read_dir(b.path().join("in"))?
        .next()
        .context("received file")??;
    assert_eq!(fs::read(delivery.path())?, b"queued mail");
    for site in [&a, &b] {
        let log = fs::read_to_string(site.path().join("max.log"))?;
        assert!(log.contains("completed"), "{log}");
        assert!(!log.contains("session-test-secret"));
    }
    Ok(())
}

#[test]
fn binkp_preflight_blocks_all_saves_for_staged_squish_mismatch_and_bad_routes() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let database_path = dir.path().join("Imperator.db");
    let source = b"System\nName Test\nEnd System\n";
    fs::write(&entry, source)?;
    fs::write(
        dir.path().join("squish.cfg"),
        b"Address 2:244/1\nNetFile in\nOutbound out\n",
    )?;
    fs::write(
        dir.path().join("other.cfg"),
        b"Address 2:244/1\nNetFile in\nOutbound out\n",
    )?;
    let db = Database::open(&database_path)?;
    db.write(|tx| ftn_links::put(tx, &ftn_links::Link::new("2:244/2".parse().unwrap())))?;
    drop(db);
    let mut app = App::open(&entry);
    app.links.set_groups(0, "STAGED")?;
    app.squish
        .as_mut()
        .context("Squish")?
        .set(None, Some("Origin staged"))?;
    mail_menu(&mut app);
    configure_text(&mut app, "Binkp Squish file", "other.cfg");
    configure_peer(&mut app, "5000:244/2", "-", "secret-test-value");
    assert!(!app.save());
    assert!(
        app.status.contains("selected Squish file changed"),
        "{}",
        app.status
    );
    assert_eq!(fs::read(&entry)?, source);
    assert_eq!(
        Database::read_existing(&database_path, ftn_links::list)?[0].groups,
        ""
    );
    configure_text(&mut app, "Binkp Squish file", "squish.cfg");
    assert!(!app.save());
    assert!(app.status.contains("outbound route"), "{}", app.status);
    assert_eq!(fs::read(&entry)?, source);
    assert_eq!(
        Database::read_existing(&database_path, ftn_links::list)?[0].groups,
        ""
    );
    assert!(!screen(&app).contains("secret-test-value"));
    Ok(())
}

#[test]
fn squish_selection_and_staged_sidecars_are_checked_before_database_save() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let database_path = dir.path().join("Imperator.db");
    let original = b"System\nName Test\nEnd System\n";
    fs::write(&entry, original)?;
    fs::write(
        dir.path().join("squish.cfg"),
        b"Address 2:244/1\nNetFile in\nOutbound out\nPassword 2:244/2 packet-secret\n",
    )?;
    fs::write(
        dir.path().join("bad.cfg"),
        b"Password invalid parser-secret\n",
    )?;
    let db = Database::open(&database_path)?;
    let address = "2:244/2".parse()?;
    db.write(|tx| ftn_links::put(tx, &ftn_links::Link::new(address)))?;
    drop(db);
    let mut app = App::open(&entry);
    app.links.set_groups(0, "STAGED")?;
    mail_menu(&mut app);
    select_mail(&mut app, "Squish configuration");
    assert!(!screen(&app).contains("packet-secret"));
    press(&mut app, &[KeyCode::Home, KeyCode::Enter]);
    assert!(!app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)));
    for ch in "Address 2:244/7".chars() {
        press(&mut app, &[KeyCode::Char(ch)]);
    }
    assert!(screen(&app).contains("Address 2:244/7"));
    press(&mut app, &[KeyCode::Esc, KeyCode::End, KeyCode::Enter]);
    assert!(!screen(&app).contains("packet-secret"));
    assert!(screen(&app).contains("********"));
    press(&mut app, &[KeyCode::Esc, KeyCode::Insert]);
    for ch in "pAsSwOrD 2:244/2 ".chars() {
        press(&mut app, &[KeyCode::Char(ch)]);
    }
    let mut partial = String::new();
    for ch in "new-session-secret".chars() {
        partial.push(ch);
        press(&mut app, &[KeyCode::Char(ch)]);
        if partial.len() >= 4 {
            assert!(!screen(&app).contains(&partial));
        }
    }
    press(&mut app, &[KeyCode::Esc]);
    press(&mut app, &[KeyCode::Insert]);
    typed(&mut app, "Password invalid secret-not-for-display");
    assert!(app.dialog.is_some());
    assert!(!screen(&app).contains("secret-not-for-display"));
    press(&mut app, &[KeyCode::Esc, KeyCode::Insert]);
    typed(&mut app, "Routing missing.cfg");
    assert!(!screen(&app).contains("packet-secret"));
    press(&mut app, &[KeyCode::Esc]);
    assert!(!app.save());
    assert_eq!(fs::read(&entry)?, original);
    assert_eq!(
        Database::read_existing(&database_path, ftn_links::list)?[0].groups,
        ""
    );
    assert!(!screen(&app).contains("packet-secret"));
    app.squish = None;
    configure_text(&mut app, "Binkp Squish file", "bad.cfg");
    assert!(!app.save());
    assert!(!screen(&app).contains("parser-secret"));
    assert_eq!(fs::read(&entry)?, original);
    assert_eq!(
        Database::read_existing(&database_path, ftn_links::list)?[0].groups,
        ""
    );
    fs::write(dir.path().join("bad-spool.cfg"), b"NetFile C:\\UNMAPPED\n")?;
    configure_text(&mut app, "Binkp Squish file", "bad-spool.cfg");
    assert!(!app.save());
    assert!(app.status.contains("spool path"), "{}", app.status);
    assert_eq!(fs::read(&entry)?, original);
    assert_eq!(
        Database::read_existing(&database_path, ftn_links::list)?[0].groups,
        ""
    );
    Ok(())
}

#[test]
fn newly_selected_squish_uses_staged_bytes_before_any_publish() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let database_path = dir.path().join("Imperator.db");
    let original = b"System\nName Test\nEnd System\n";
    fs::write(&entry, original)?;
    let db = Database::open(&database_path)?;
    let address = "2:244/2".parse()?;
    db.write(|tx| ftn_links::put(tx, &ftn_links::Link::new(address)))?;
    drop(db);
    let mut app = App::open(&entry);
    app.links.set_groups(0, "STAGED")?;
    mail_menu(&mut app);
    configure_text(&mut app, "Binkp Squish file", "new.cfg");
    select_mail(&mut app, "Squish configuration");
    for line in [
        "Address 2:244/1",
        "NetFile in",
        "Outbound out",
        "Routing missing.cfg",
    ] {
        press(&mut app, &[KeyCode::Insert]);
        typed(&mut app, line);
        assert!(app.dialog.is_none(), "{}", app.status);
    }
    press(&mut app, &[KeyCode::Esc]);
    configure_peer(&mut app, "2:244/2", "-", "new-session-secret");
    assert!(!app.save());
    assert_eq!(fs::read(&entry)?, original);
    assert!(!dir.path().join("new.cfg").exists());
    assert_eq!(
        Database::read_existing(&database_path, ftn_links::list)?[0].groups,
        ""
    );
    app.squish
        .as_mut()
        .context("staged Squish")?
        .set(Some(3), None)?;
    assert!(app.save(), "{}", app.status);
    assert!(dir.path().join("new.cfg").exists());
    assert_eq!(
        Database::read_existing(&database_path, ftn_links::list)?[0].groups,
        "STAGED"
    );
    Ok(())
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
    press(&mut app, &[KeyCode::Enter, KeyCode::Down, KeyCode::Enter]);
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
    for _ in 0..3 {
        hotkey(&mut app, 'm');
    }
    press(
        &mut app,
        &[KeyCode::Enter, KeyCode::End, KeyCode::Enter, KeyCode::Enter],
    );
    for ch in "new-test-password".chars() {
        press(&mut app, &[KeyCode::Char(ch)]);
    }
    let input = screen(&app);
    assert!(input.contains("*****************"));
    assert!(!input.contains("new-test-password"));
    press(&mut app, &[KeyCode::Enter]);
    let rows = screen(&app);
    assert!(rows.contains("AreaFix: changed"));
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
    for _ in 0..3 {
        hotkey(&mut app, 'm');
    }
    press(
        &mut app,
        &[KeyCode::Enter, KeyCode::End, KeyCode::Enter, KeyCode::Enter],
    );
    replace(&mut app, "new-test-password");
    press(&mut app, &[KeyCode::Esc, KeyCode::Esc]);
    hotkey(&mut app, 'y');
    assert!(app.status.contains("no restart needed"), "{}", app.status);
    let stored = Database::read_existing(&dir.path().join("Imperator.db"), ftn_links::list)?;
    assert_eq!(
        stored[0].credentials.robot.as_deref(),
        Some("new-test-password")
    );
    assert_eq!(stored[0].credentials.packet, link.credentials.packet);
    Ok(())
}

#[test]
fn live_database_links_and_subscriptions_can_be_edited() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    fs::write(&entry, b"System\nName Test\nEnd System\n")?;
    let database = Database::open(dir.path().join("Imperator.db"))?;
    let address: imp_core::ftn_address::FtnAddress = "1:2/3".parse()?;
    database.write(|tx| {
        ftn_links::put(tx, &ftn_links::Link::new(address.clone()))?;
        ftn_links::subscribe(tx, "EXISTING", &address, true)
    })?;

    let mut app = App::open(&entry);
    mail_menu(&mut app);
    select_mail(&mut app, "FTN links");
    assert!(screen(&app).contains("1:2/3"));
    app.links.set_groups(0, "LIVE")?;
    press(&mut app, &[KeyCode::Esc]);
    select_mail(&mut app, "FTN echo subscriptions");
    assert!(screen(&app).contains("EXISTING"));
    app.links.add_subscription("NEW 1:2/3")?;
    assert!(app.save(), "{}", app.status);
    database.read(|conn| {
        assert_eq!(ftn_links::list(conn)?[0].groups, "LIVE");
        assert_eq!(
            ftn_links::subscriptions(conn)?,
            vec![
                ("EXISTING".into(), "1:2/3".into()),
                ("NEW".into(), "1:2/3".into())
            ]
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn live_database_subscription_conflict_preserves_external_changes() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    fs::write(&entry, b"System\nName Test\nEnd System\n")?;
    let database = Database::open(dir.path().join("Imperator.db"))?;
    let address: imp_core::ftn_address::FtnAddress = "1:2/3".parse()?;
    database.write(|tx| ftn_links::put(tx, &ftn_links::Link::new(address.clone())))?;
    let mut app = App::open(&entry);
    app.links.set_groups(0, "STAGED")?;
    app.links.add_subscription("STAGED 1:2/3")?;
    database.write(|tx| ftn_links::subscribe(tx, "EXTERNAL", &address, true))?;
    assert!(!app.save());
    assert!(app.status.contains("changed; reopen"), "{}", app.status);
    database.read(|conn| {
        assert_eq!(ftn_links::list(conn)?[0].groups, "");
        assert_eq!(
            ftn_links::subscriptions(conn)?,
            vec![("EXTERNAL".into(), "1:2/3".into())]
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "covers multiple uplinks, cache reuse, cancellation, and subscription changes"
)]
fn uplink_echo_selection_queues_only_confirmed_changes_and_reuses_cache() -> anyhow::Result<()> {
    use crate::links::SubscriptionRow;
    use imp_core::ftn_address::FtnAddress;

    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let database_path = dir.path().join("Imperator.db");
    fs::write(
        &entry,
        b"System\nName Test\nPath Database Imperator.db\nEnd System\n\
          Matrix and EchoMail Section\nAddress 1:2/3\nEnd Matrix and EchoMail Section\n\
          AreaFix Uplink 1:2/4\nAreaFix Uplink 1:2/5\n",
    )?;
    fs::write(
        dir.path().join("squish.cfg"),
        b"Address 1:2/3\nNetFile inbound\nOutbound outbound 2\n",
    )?;
    let addresses = ["1:2/4", "1:2/5"]
        .map(str::parse::<FtnAddress>)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    let database = Database::open(&database_path)?;
    database.write(|tx| {
        for address in &addresses {
            let mut link = ftn_links::Link::new(address.clone());
            link.credentials.robot = Some("area-fix-secret".into());
            ftn_links::put(tx, &link)?;
        }
        Ok(())
    })?;

    let mut app = App::open(&entry);
    app.open_subscriptions(false);
    assert_eq!(
        database.read(ftn_areafix::recent_requests)?.len(),
        2,
        "{}",
        app.status
    );
    let list_requests = database.read(ftn_areafix::recent_requests)?;
    database.write(|tx| {
        for request in &list_requests {
            ftn_areafix::complete_list(tx, &request.address, &["DUPLICATE".into()])?;
            ftn_areafix::finish_request(tx, request.id, "confirmed", "confirmed")?;
        }
        Ok(())
    })?;
    app.links.reload_cache()?;
    let rows = app.links.display_rows();
    assert_eq!(
        rows.iter()
            .filter(|row| matches!(row, SubscriptionRow::Echo { tag, .. } if tag == "DUPLICATE"))
            .count(),
        2
    );
    app.open_subscriptions(false);
    assert_eq!(database.read(ftn_areafix::recent_requests)?.len(), 2);

    let first_address: FtnAddress = "1:2/4".parse()?;
    let row = app
        .links
        .display_rows()
        .iter()
        .position(|row| {
            matches!(row, SubscriptionRow::Echo { tag, address, .. }
                if tag == "DUPLICATE" && address == &first_address.to_string())
        })
        .context("first upstream echo row missing")?;
    app.links.toggle_row(row)?;
    app.finish(false, 1);
    assert!(
        database
            .read(ftn_areafix::recent_requests)?
            .iter()
            .all(|request| request.action == "list")
    );
    assert_eq!(
        database.read(ftn_links::subscriptions)?,
        Vec::<(String, String)>::new()
    );

    app.open_subscriptions(false);
    let row = app
        .links
        .display_rows()
        .iter()
        .position(|row| {
            matches!(row, SubscriptionRow::Echo { tag, address, checked: false }
                if tag == "DUPLICATE" && address == &first_address.to_string())
        })
        .context("first upstream echo row missing after cancellation")?;
    app.links.toggle_row(row)?;
    assert!(app.save(), "{}", app.status);

    let requests = database.read(ftn_areafix::recent_requests)?;
    let change = requests
        .iter()
        .find(|request| request.action == "subscribe")
        .context("subscribe request was not queued")?;
    assert_eq!(change.address, first_address);
    assert_eq!(change.tag.as_deref(), Some("DUPLICATE"));
    let message = database
        .read(|conn| messages::by_id(conn, change.message_id))?
        .context("queued AreaFix request missing")?;
    assert_eq!(message.data.body, "+DUPLICATE");
    assert!(!message.data.subject.contains("area-fix-secret"));
    assert!(!message.data.body.contains("area-fix-secret"));
    assert_eq!(
        database.read(ftn_links::subscriptions)?,
        vec![("DUPLICATE".into(), "1:2/4".into())]
    );

    let row = app
        .links
        .display_rows()
        .iter()
        .position(|row| {
            matches!(row, SubscriptionRow::Echo { tag, address, checked: true }
                if tag == "DUPLICATE" && address == &first_address.to_string())
        })
        .context("checked upstream echo row missing")?;
    app.links.toggle_row(row)?;
    assert!(app.save(), "{}", app.status);
    assert!(
        database
            .read(ftn_areafix::recent_requests)?
            .iter()
            .any(|request| request.action == "unsubscribe" && request.address == first_address)
    );
    assert_eq!(
        database.read(ftn_links::subscriptions)?,
        Vec::<(String, String)>::new()
    );
    Ok(())
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "covers the complete Mail Networks UI workflow"
)]
fn mail_networks_edit_squish_area_fix_and_sqlite_subscriptions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let database_path = dir.path().join("Imperator.db");
    let generated = b"; Imperator AreaFix generated areas - do not edit\r\n";
    fs::write(
        &entry,
        b"System\n    Name Test\n    Path Database Imperator.db\nEnd System\n\
          Matrix and EchoMail Section\n    Address 1:2/3\nEnd Matrix and EchoMail Section\n",
    )?;
    fs::write(dir.path().join("area-generated.ctl"), generated)?;
    let address: imp_core::ftn_address::FtnAddress = "1:2/4".parse()?;
    let database = Database::open(&database_path)?;
    database.write(|tx| {
        let mut link = ftn_links::Link::new(address.clone());
        link.groups = "DOWNLINKS".into();
        ftn_links::put(tx, &link)?;
        ftn_links::mark_initialized(tx)
    })?;
    drop(database);

    let mut app = App::open(&entry);
    for _ in 0..3 {
        hotkey(&mut app, 'm');
    }
    press(&mut app, &[KeyCode::Enter]);
    hotkey(&mut app, 's');
    press(&mut app, &[KeyCode::Enter]);
    for line in [
        "Address 1:2/3 1:3/3",
        "NetFile inbound",
        "Outbound outbound 2",
        "EchoArea TEST Echo\\Test -$ 1:2/9",
        "Route Crash 1:2/4 1:2/9",
    ] {
        press(&mut app, &[KeyCode::Insert]);
        typed(&mut app, line);
        assert!(
            app.dialog.is_none(),
            "could not add {line:?}: {}",
            app.status
        );
    }
    let squish_before_invalid_route = app.squish.as_ref().map(Squish::list);
    press(&mut app, &[KeyCode::Insert]);
    typed(&mut app, "Route Crash");
    assert!(
        app.dialog.is_some(),
        "malformed Squish routes must be rejected"
    );
    assert_eq!(
        app.squish.as_ref().map(Squish::list),
        squish_before_invalid_route
    );
    press(&mut app, &[KeyCode::Esc]);
    press(&mut app, &[KeyCode::Esc, KeyCode::Down, KeyCode::Enter]);
    for line in [
        "Enable On",
        "Uplink 1:2/4",
        "Group TEST DOWNLINKS",
        "Include area-generated.ctl",
    ] {
        press(&mut app, &[KeyCode::Insert]);
        typed(&mut app, line);
        assert!(
            app.dialog.is_none(),
            "could not add {line:?}: {}",
            app.status
        );
    }
    press(
        &mut app,
        &[KeyCode::Esc, KeyCode::Down, KeyCode::Down, KeyCode::Enter],
    );
    press(&mut app, &[KeyCode::Insert]);
    typed(&mut app, "1:2/9");
    press(&mut app, &[KeyCode::End, KeyCode::Char('p')]);
    typed(&mut app, "pktpass");
    press(&mut app, &[KeyCode::Char('g')]);
    typed(&mut app, "DOWNLINKS");
    press(&mut app, &[KeyCode::Char('f')]);
    replace(&mut app, "crash");
    press(&mut app, &[KeyCode::Char('a'), KeyCode::Enter]);
    typed(&mut app, "robot-secret");
    let link_screen = screen(&app);
    assert!(!link_screen.contains("robot-secret"), "{link_screen}");
    assert!(link_screen.contains("auto-create: yes"), "{link_screen}");

    press(
        &mut app,
        &[KeyCode::Esc, KeyCode::Up, KeyCode::Enter, KeyCode::Insert],
    );
    typed(&mut app, "TEST 1:2/9");
    press(&mut app, &[KeyCode::Esc, KeyCode::Esc, KeyCode::Char('y')]);
    assert!(
        app.status.contains("Saved"),
        "unexpected save status: {}",
        app.status
    );

    let (config, _) = imp_config::SystemConfig::load(&entry)?;
    let settings = imp_config::MaxCtlSettings::parse(&config)?;
    assert!(settings.v4.areafix.enabled);
    assert_eq!(
        settings.v4.areafix.groups.get("TEST").map(String::as_str),
        Some("DOWNLINKS")
    );
    let paths = imp_paths::SysPath::new(dir.path())?;
    let squish = imp_config::squish::SquishConfig::load(&paths, "squish.cfg")?;
    assert_eq!(squish.addresses.len(), 2);
    assert_eq!(squish.areas[0].tag, "TEST");
    assert_eq!(
        squish.routes[0].flavour,
        Some(imp_core::ftn_address::FtnFlavour::Crash)
    );

    let links = Database::read_existing(&database_path, ftn_links::list)?;
    let configured_address: imp_core::ftn_address::FtnAddress = "1:2/9".parse()?;
    let configured = links
        .iter()
        .find(|link| link.address == configured_address)
        .context("configured FTN link missing")?;
    assert_eq!(
        configured.credentials.robot.as_deref(),
        Some("robot-secret")
    );
    assert_eq!(configured.credentials.packet.as_deref(), Some("pktpass"));
    assert_eq!(configured.groups, "DOWNLINKS");
    assert_eq!(configured.flavour, imp_core::ftn_address::FtnFlavour::Crash);
    assert!(configured.auto_create);
    assert_eq!(
        Database::read_existing(&database_path, ftn_links::subscriptions)?,
        vec![("TEST".into(), "1:2/9".into())]
    );
    assert_eq!(fs::read(dir.path().join("area-generated.ctl"))?, generated);
    Ok(())
}

fn typed(app: &mut App, value: &str) {
    for ch in value.chars() {
        press(app, &[KeyCode::Char(ch)]);
    }
    press(app, &[KeyCode::Enter]);
}

#[test]
fn message_areas_are_copied_grouped_and_moved() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    let areas = dir.path().join("msgarea.ctl");
    fs::write(
        &entry,
        b"System\n    Name Test\nEnd System\nAccess Normal\n    Level 10\nEnd Access\nInclude msgarea.ctl\n",
    )?;
    fs::write(
        &areas,
        b"MsgArea General\n    Desc General chat\n    ACS Normal\n    Style Squish Echo\n    Path Msg\\General\n    Tag GENERAL\nEnd MsgArea\n",
    )?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 'm');
    press(&mut app, &[KeyCode::Enter, KeyCode::F(5)]);
    typed(&mut app, "General");
    assert!(app.status.contains("already exists"), "{}", app.status);
    replace(&mut app, "Chat");
    press(&mut app, &[KeyCode::Insert, KeyCode::Down, KeyCode::Enter]);
    typed(&mut app, "Fun");
    press(&mut app, &[KeyCode::Up, KeyCode::Char(']')]);
    let list = screen(&app);
    assert!(list.contains("[Fun]") && list.contains("  Chat") && list.contains("[end Fun]"));

    press(&mut app, &[KeyCode::Esc]);
    hotkey(&mut app, 'y');
    assert!(app.status.contains("Saved msgarea.ctl"), "{}", app.status);
    assert_eq!(
        fs::read_to_string(&areas)?,
        "MsgArea General\n    Desc General chat\n    ACS Normal\n    Style Squish Echo\n    Path Msg\\General\n    Tag GENERAL\nEnd MsgArea\nMsgDivisionBegin Fun Normal Misc\\Fun Fun\nMsgArea Chat\n    Desc General chat\n    ACS Normal\n    Style Squish Echo\n    Path Msg\\Chat\nEnd MsgArea\nMsgDivisionEnd\n"
    );
    assert!(!ConfigCheck::run(&entry).has_errors());

    press(
        &mut app,
        &[
            KeyCode::Enter,
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Down,
            KeyCode::Enter,
        ],
    );
    replace(&mut app, "Nobody");
    assert!(app.status.starts_with("Not changed"), "{}", app.status);
    press(&mut app, &[KeyCode::Esc, KeyCode::Esc, KeyCode::Delete]);
    hotkey(&mut app, 'y');
    let list = screen(&app);
    assert!(!list.contains("[Fun]") && list.contains("Chat"));
    Ok(())
}

#[test]
fn protocols_archivers_and_reader_settings_are_edited() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    fs::write(&entry, b"System\n    Name Test\nEnd System\n")?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 'f');
    hotkey(&mut app, 'f');
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Insert]);
    typed(&mut app, "Zmodem");
    press(
        &mut app,
        &[KeyCode::Esc, KeyCode::Down, KeyCode::Enter, KeyCode::Insert],
    );
    typed(&mut app, "ZIP");
    press(
        &mut app,
        &[KeyCode::Enter, KeyCode::Down, KeyCode::Down, KeyCode::Enter],
    );
    replace(&mut app, "nonsense");
    assert!(app.status.starts_with("Not changed"), "{}", app.status);
    replace(&mut app, "0,504b0304");
    press(
        &mut app,
        &[
            KeyCode::Esc,
            KeyCode::Esc,
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Down,
            KeyCode::Enter,
        ],
    );
    typed(&mut app, "TESTBBS");
    press(&mut app, &[KeyCode::Esc, KeyCode::Esc]);
    hotkey(&mut app, 'y');
    assert!(app.status.contains("Saved compress.cfg"), "{}", app.status);
    assert_eq!(
        fs::read_to_string(dir.path().join("compress.cfg"))?,
        "Archiver ZIP\n    Extension zip\n    Ident 0,504b0304\nEnd Archiver\n"
    );
    assert_eq!(
        fs::read_to_string(&entry)?,
        "System\n    Name Test\nEnd System\nProtocol Zmodem\n    Type Batch\n    LogFile Zmodem%K.Log\n    DownloadCmd Zmodem send %P %F\n    UploadCmd Zmodem receive %P %v\nEnd Protocol\nReader Section\n    Packet Name TESTBBS\nEnd Reader Section\n"
    );
    assert!(!ConfigCheck::run(&entry).has_errors());
    Ok(())
}

#[test]
fn doors_are_added_edited_renamed_and_saved() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    fs::write(&entry, b"System\n    Name Test\nEnd System\n")?;
    fs::write(dir.path().join("door.exe"), b"")?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 'd');
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Insert]);
    replace(&mut app, "Lord");
    replace(&mut app, "door.exe");
    assert!(screen(&app).contains("Lord  stdio   door.exe"));

    press(&mut app, &[KeyCode::Enter, KeyCode::Down, KeyCode::Enter]);
    press(&mut app, &[KeyCode::Up, KeyCode::Enter]);
    let door = screen(&app);
    assert!(door.contains("door.sys"), "{door}");
    assert!(door.contains("COM port"));
    hotkey(&mut app, 's');
    press(
        &mut app,
        &[
            KeyCode::Enter,
            KeyCode::Char(' '),
            KeyCode::Down,
            KeyCode::Char(' '),
            KeyCode::Enter,
        ],
    );
    press(&mut app, &[KeyCode::Home, KeyCode::Enter]);
    replace(&mut app, "Lord2");
    press(&mut app, &[KeyCode::Esc, KeyCode::Esc, KeyCode::Esc]);
    hotkey(&mut app, 'y');
    assert!(app.status.contains("restart impd"), "{}", app.status);
    let text = fs::read_to_string(&entry)?;
    assert!(
        text.contains("    Door Profile Lord2 dosbox door.sys door.exe . 1 door.bat\n"),
        "{text}"
    );
    assert!(
        text.contains("    Door Share Lord2 realname location\n"),
        "{text}"
    );
    assert!(!text.contains("Lord "), "{text}");
    assert!(!ConfigCheck::run(&entry).has_errors());
    Ok(())
}

#[test]
fn events_need_a_mapped_exit_level() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    fs::write(
        &entry,
        b"System\n    Name Test\n    Event Action 7 nightly exclusive maintenance\nEnd System\n",
    )?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 'e');
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Insert]);
    replace(&mut app, "wkday 02:00 03:00 exit=9");
    assert!(app.status.contains("errorlevel 9"), "{}", app.status);
    replace(&mut app, "wkday 25:00");
    assert!(app.status.contains("Start time"), "{}", app.status);
    replace(&mut app, "wkday 02:00 03:00 exit=7");
    assert!(screen(&app).contains("wkday 02:00 03:00 exit=7"));
    press(&mut app, &[KeyCode::Esc, KeyCode::Esc]);
    hotkey(&mut app, 'y');
    assert!(app.status.contains("events00.bbs"), "{}", app.status);
    assert_eq!(
        fs::read(dir.path().join("events00.bbs"))?,
        b"Event wkday 02:00 03:00 exit=7\n"
    );

    fs::write(
        &entry,
        b"System\n    Name Test\n    Event Action 8 nightly exclusive maintenance\nEnd System\n",
    )?;
    let app = App::open(&entry);
    assert!(
        app.check()
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("exit level 7"))
    );
    Ok(())
}

#[test]
fn menu_options_and_display_files_are_edited() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entry = dir.path().join("max.ctl");
    fs::write(
        &entry,
        b"System\n    Name Test\nEnd System\nAccess Normal\n    Level 10\nEnd Access\n\
          Menu MAIN\n    Title Main\n    Goodbye Normal \"Goodbye\"\nEnd Menu\n",
    )?;
    fs::write(dir.path().join("logo.bbs"), b"Hello")?;
    let mut app = App::open(&entry);
    hotkey(&mut app, 'd');
    hotkey(&mut app, 'd');
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Enter]);
    press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
    assert!(screen(&app).contains("Goodbye Normal \"Goodbye\""));
    press(&mut app, &[KeyCode::Insert]);
    replace(&mut app, "Bogus Normal \"Nothing\"");
    assert!(app.status.contains("Bogus"), "{}", app.status);
    replace(&mut app, "Userlist Normal \"User list\"");
    press(&mut app, &[KeyCode::Char('[')]);
    let rows = screen(&app);
    assert!(
        rows.find("Userlist").unwrap_or(usize::MAX) < rows.find("Goodbye Normal").unwrap_or(0),
        "{rows}"
    );

    press(&mut app, &[KeyCode::Esc, KeyCode::Esc, KeyCode::Esc]);
    hotkey(&mut app, 'd');
    press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
    replace(&mut app, "nologo");
    assert!(app.status.starts_with("Not changed"), "{}", app.status);
    replace(&mut app, "logo");
    press(&mut app, &[KeyCode::Esc, KeyCode::Esc]);
    hotkey(&mut app, 'y');
    let text = fs::read_to_string(&entry)?;
    assert!(
        text.contains(
            "Menu MAIN\n    Title Main\n    Userlist Normal \"User list\"\n    Goodbye Normal \"Goodbye\"\nEnd Menu\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("Session Section\n    Uses Logo logo\n"),
        "{text}"
    );
    assert!(!ConfigCheck::run(&entry).has_errors());
    Ok(())
}
