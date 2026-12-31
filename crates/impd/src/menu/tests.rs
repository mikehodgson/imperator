use super::*;
use imp_config::{AccessDefinitions, MenuCommand, MenuDefinitions, SystemConfig};
use imp_term::OutputCharset;
use std::fmt::Write as _;
use std::path::Path;

#[test]
fn shipped_v3_menu_snapshots() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system");
    let (config, _) = SystemConfig::load(root.join("menus.ctl"))?;
    let menus = MenuDefinitions::parse(&config)?;
    let (config, _) = SystemConfig::load(root.join("access.ctl"))?;
    let access = AccessDefinitions::parse(&config)?.evaluator();
    let caller = Caller {
        access: &access,
        context: &AccessContext {
            privilege: 30,
            real_privilege: 30,
            keys: 0,
            name: "Test Caller".to_owned(),
            alias: String::new(),
        },
        area: AreaTypes::LOCAL,
        local: false,
        rip: false,
    };
    let mut snapshots = String::new();
    for name in ["MAIN", "MESSAGE", "FILE", "CHANGE"] {
        let menu = menus
            .find(name)
            .ok_or_else(|| anyhow::anyhow!("missing {name}"))?;
        for (level, help) in [("novice", Help::from(6)), ("expert", Help::from(2))] {
            if let Some(file) = &menu.menu_file {
                assert!(!applies(file.levels, help, false));
                assert!(applies(file.levels, help, true));
            }
            writeln!(snapshots, "[{name}: {level}]")?;
            let bytes = generated(
                menu,
                name,
                &caller,
                help,
                80,
                TerminalEncoder::new(VideoMode::Tty, OutputCharset::Utf8),
            )?;
            for line in String::from_utf8(bytes)?.lines() {
                snapshots.push_str(line.trim_end());
                snapshots.push('\n');
            }
        }
    }
    insta::assert_snapshot!("v3-menu-help", snapshots);
    Ok(())
}

#[test]
fn line_keys_keep_order_and_support_default_and_scan_bindings() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("menus.ctl");
    std::fs::write(
        &path,
        "Menu MAIN\nReturn \"\" \"|Default\"\nReturn \"\" \"`75 Left\"\nEnd Menu\n",
    )?;
    let (config, _) = SystemConfig::load(path)?;
    let menus = MenuDefinitions::parse(&config)?;
    let menu = menus
        .find("MAIN")
        .ok_or_else(|| anyhow::anyhow!("missing MAIN"))?;
    let mut stacked = Stacked::default();
    stacked.append_line("a b");
    stacked.append_line("");
    assert_eq!(stacked.next(), Some(Key::Char('a')));
    assert_eq!(stacked.next(), Some(Key::Char('b')));
    assert!(
        stacked
            .next()
            .is_some_and(|key| matches_key(&menu.options[0], key))
    );
    assert!(matches_key(&menu.options[1], Key::Left));
    assert_eq!(stacked.next(), None);
    Ok(())
}

#[test]
fn seven_links_can_return_and_display_does_not_push() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("menus.ctl");
    std::fs::write(
        &path,
        "Menu MAIN\nEnd Menu\nMenu CHILD\nEnd Menu\nMenu NEXT\nEnd Menu\n",
    )?;
    let (config, _) = SystemConfig::load(path)?;
    let system = Menus::load(
        &config,
        &MaxCtlSettings::parse(&config)?,
        SysPath::new(root.path())?,
        &AccessDefinitions::default(),
    )?;
    let user = User::new(
        "Test",
        imp_store::password::PasswordHash::hash("test password")?,
        "2026-01-01T00:00:00".parse()?,
    );
    let mut session = system
        .session(&user)
        .ok_or_else(|| anyhow::anyhow!("missing menu session"))?;
    for _ in 0..7 {
        assert!(session.enter("CHILD", true));
    }
    assert!(!session.enter("NEXT", true));
    assert_eq!(session.current.names[0], "CHILD");
    assert!(session.enter("NEXT", false));
    for _ in 0..7 {
        assert!(!session.return_to_parent());
    }
    assert_eq!(session.current.names[0], "MAIN");
    assert!(session.return_to_parent());
    Ok(())
}

#[test]
fn command_matrix_matches_the_runtime_for_every_keyword() -> Result<()> {
    use std::collections::BTreeMap;

    use super::dispatch::Handler;

    let document = include_str!("../../../../docs/compatibility.md");
    let section = document
        .split("## 2. Menu commands")
        .nth(1)
        .and_then(|tail| tail.split("## 3.").next())
        .ok_or_else(|| anyhow::anyhow!("missing command matrix"))?;
    let mut documented = BTreeMap::new();
    for row in section.lines().filter(|row| row.starts_with("| `")) {
        let columns: Vec<_> = row.split('|').map(str::trim).collect();
        let status = columns[3];
        assert!(
            matches!(status, "IMPLEMENTED" | "UNSUPPORTED"),
            "unexpected status in {row}"
        );
        for keyword in columns[1].split('`').skip(1).step_by(2) {
            assert!(
                documented.insert(keyword, status).is_none(),
                "duplicate {keyword}"
            );
        }
    }
    for &(keyword, command) in MenuCommand::keywords() {
        assert_eq!(MenuCommand::from_keyword(keyword), Some(command));
        let status = documented
            .remove(keyword)
            .ok_or_else(|| anyhow::anyhow!("{keyword} is missing from the compatibility matrix"))?;
        assert_eq!(
            Handler::from(command) != Handler::Unavailable,
            status == "IMPLEMENTED",
            "{keyword} does not match its documented status"
        );
    }
    assert!(
        documented.is_empty(),
        "unrecognized matrix keywords: {documented:?}"
    );
    Ok(())
}

#[test]
fn compatibility_matrix_has_no_open_rows_and_links_existing_tests() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let document = include_str!("../../../../docs/compatibility.md");
    let (_, body) = document.split_once("## 1. Files and artifacts").unwrap();
    let (artifacts, commands) = body.split_once("## 2. Menu commands").unwrap();
    for row in artifacts.lines().filter(|row| row.starts_with("| ")) {
        let columns: Vec<_> = row.split('|').map(str::trim).collect();
        let status = columns[columns.len() - 3];
        match status {
            "Status" | "IGNORED" | "UNSUPPORTED" => {}
            "PARSED" | "IMPORTED" | "RENDERED" | "IMPLEMENTED" | "REPLACED" => assert!(
                columns[columns.len() - 2].contains("](../crates/"),
                "no test link: {row}"
            ),
            _ => panic!("unexpected status {status:?}: {row}"),
        }
    }
    for block in commands.split("\n### ").skip(1) {
        assert!(block.contains("\nTests: ["), "no test link for {block}");
    }
    for link in document.split("](../crates/").skip(1) {
        let path = link.split([')', '#']).next().unwrap();
        assert!(
            docs.join("../crates").join(path).is_file(),
            "missing {path}"
        );
    }
}

#[test]
fn every_reference_page_is_verified() -> Result<()> {
    let pages = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/v3-reference");
    for entry in std::fs::read_dir(pages)? {
        let path = entry?.path();
        if path.file_name().is_some_and(|name| name != "README.md") {
            assert!(
                std::fs::read_to_string(&path)?.contains("Status: VERIFIED"),
                "{} is not VERIFIED",
                path.display()
            );
        }
    }
    Ok(())
}

#[test]
fn visibility_and_execution_share_access_and_terminal_filters() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("menus.ctl");
    std::fs::write(
        &path,
        r#"Menu MAIN
Local NoRIP UsrRemote Return "/1" "Allowed"
NoDsp Return "" "Hidden"
UsrLocal Return "" "Console"
RIP Return "" "Graphics"
End Menu
"#,
    )?;
    let (config, _) = SystemConfig::load(path)?;
    let menus = MenuDefinitions::parse(&config)?;
    let menu = &menus.menus[0];
    let context = AccessContext {
        privilege: 0,
        real_privilege: 0,
        keys: 1,
        name: String::new(),
        alias: String::new(),
    };
    let mut caller = Caller {
        access: &AccessEvaluator::default(),
        context: &context,
        area: AreaTypes::LOCAL,
        local: false,
        rip: false,
    };
    let visible = String::from_utf8(generated(
        menu,
        "Main",
        &caller,
        Help::Novice,
        80,
        TerminalEncoder::new(VideoMode::Tty, OutputCharset::Utf8),
    )?)?;
    assert!(visible.contains("A)llowed"));
    assert!(!visible.contains("H)idden") && caller.allows(&menu.options[1]));
    assert!(!caller.allows(&menu.options[2]));
    assert!(!caller.allows(&menu.options[3]));
    caller.rip = true;
    assert!(!caller.allows(&menu.options[0]) && caller.allows(&menu.options[3]));
    caller.rip = false;
    caller.area = AreaTypes::ECHO;
    assert!(!caller.allows(&menu.options[0]));
    caller.area = AreaTypes::LOCAL;
    let keyless = AccessContext {
        keys: 0,
        ..context.clone()
    };
    caller.context = &keyless;
    assert!(!caller.allows(&menu.options[0]));
    Ok(())
}
