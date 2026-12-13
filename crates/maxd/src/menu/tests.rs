use super::*;
use max_config::{AccessDefinitions, MenuDefinitions, SystemConfig};
use max_term::OutputCharset;
use std::path::Path;

#[test]
fn shipped_v3_menu_snapshots() -> anyhow::Result<()> {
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
                assert!(!applies(&file.levels, help, false));
                assert!(applies(&file.levels, help, true));
            }
            snapshots.push_str(&format!("[{name}: {level}]\n"));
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
fn line_keys_keep_order_and_support_default_and_scan_bindings() -> anyhow::Result<()> {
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
