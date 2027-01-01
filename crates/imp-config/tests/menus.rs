//! Semantic tests for Maximus menu definitions.

use std::error::Error;
use std::path::{Path, PathBuf};

use imp_config::{
    AreaTypes, MenuCommand, MenuDefinitions, MenuHeader, MenuHotkey, OptionModifier, Severity,
    SystemConfig,
};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

fn parse_text(name: &str, text: &str) -> Result<MenuDefinitions, Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join(name);
    std::fs::write(&path, text)?;
    let (config, _) = SystemConfig::load(&path)?;
    Ok(MenuDefinitions::parse(&config)?)
}

#[test]
fn parses_every_menu_in_the_shipped_file() -> TestResult {
    let (config, _) = SystemConfig::load(fixture_root().join("menus.ctl"))?;
    let menus = MenuDefinitions::parse(&config)?;
    assert_eq!(menus.diagnostics, Vec::new());
    let names: Vec<_> = menus
        .menus
        .iter()
        .map(|menu| menu.names[0].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "MAIN", "MESSAGE", "FILE", "CHANGE", "EDIT", "CHAT", "READER", "MEX", "SYSOP"
        ]
    );

    let main = menus.find("main").ok_or("MAIN missing")?;
    assert_eq!(main.title.as_deref(), Some("MAIN (%t mins)"));
    let menu_file = main.menu_file.as_ref().ok_or("menu file")?;
    assert_eq!(menu_file.path, "Rip\\Max_Main");
    assert!(menu_file.levels.rip && !menu_file.levels.novice);
    assert_eq!(main.option_width, 20);
    assert_eq!(main.menu_colour, None);
    assert_eq!(main.header, MenuHeader::None);
    assert_eq!(main.options.len(), 18);

    let first = &main.options[0];
    assert_eq!(first.command, MenuCommand::DisplayMenu);
    assert_eq!(first.argument.as_deref(), Some("Message"));
    assert_eq!(first.access, "Demoted");
    assert_eq!(first.description, "Message areas");
    assert_eq!(first.hotkey(), Some(MenuHotkey::Char('M')));
    assert_eq!(first.area_types, AreaTypes::ALL);

    let press = &main.options[5];
    assert_eq!(press.command, MenuCommand::PressEnter);
    assert!(press.modifiers.contains(OptionModifier::NoDisplay));
    assert_eq!(press.argument, None);

    let message = menus.find("MESSAGE").ok_or("MESSAGE missing")?;
    assert_eq!(
        message.header_file.as_ref().map(|file| file.path.as_str()),
        Some(":m\\headmsg")
    );
    let bracket = &message.options[2];
    assert_eq!(bracket.description, "[");
    assert_eq!(bracket.key_poke.as_deref(), Some("["));
    let reply_area = message
        .options
        .iter()
        .find(|option| option.command == MenuCommand::MsgReplyArea)
        .ok_or("reply area")?;
    assert_eq!(reply_area.argument, None);
    let scan = message
        .options
        .iter()
        .find(|option| option.description == "`75")
        .ok_or("scan option")?;
    assert_eq!(scan.hotkey(), Some(MenuHotkey::Scan(75)));
    let echo_help = message.options.last().ok_or("echo help")?;
    assert_eq!(echo_help.area_types, AreaTypes::ECHO);
    let rip = &message.options[1];
    assert!(rip.modifiers.contains(OptionModifier::Rip));
    assert_eq!(rip.argument.as_deref(), Some("M\\Msgarea"));

    let change = menus.find("CHANGE").ok_or("CHANGE missing")?;
    assert_eq!(change.options[0].command, MenuCommand::ChgRealName);
    assert_eq!(change.options[0].keyword, "Chg_Alias");

    let sysop = menus.find("SYSOP").ok_or("SYSOP missing")?;
    let shell = &sysop.options[1];
    assert_eq!(shell.command, MenuCommand::XternRun);
    assert!(shell.modifiers.contains(OptionModifier::UserRemote));
    assert_eq!(shell.argument.as_deref(), Some("Command.Com_>com%P_<com%P"));
    Ok(())
}

#[test]
fn command_table_preserves_v3_codes_and_accepts_v4_alias() {
    assert_eq!(MenuCommand::keywords().len(), 117);
    assert_eq!(
        MenuCommand::from_keyword("XTERN_OS2"),
        Some(MenuCommand::XternDos)
    );
    assert_eq!(
        MenuCommand::from_keyword("xtern_shell"),
        Some(MenuCommand::XternDos)
    );
    assert_eq!(MenuCommand::XternDos.keyword(), "xtern_dos");
    assert_eq!(MenuCommand::DisplayMenu.code(), 101);
    assert_eq!(MenuCommand::MsgReplyArea.code(), 431);
    assert_eq!(MenuCommand::FileArea.code(), 513);
    assert_eq!(
        MenuCommand::from_keyword("File_Type"),
        Some(MenuCommand::FileView)
    );
    assert_eq!(MenuCommand::FileView.keyword(), "file_view");
    assert_eq!(MenuCommand::ChatPvt.code(), 805);
    assert_eq!(
        MenuCommand::from_keyword("statistics"),
        Some(MenuCommand::Statistics)
    );
}

#[test]
fn applies_v3_defaults_modifiers_and_diagnostics() -> TestResult {
    let menus = parse_text(
        "menus.ctl",
        "Menu Test Copy\n\
         SilentMenuHeader Chat\n\
         OptionWidth 2\n\
         MenuColour 14\n\
         MenuLength 12\n\
         HeaderFile Hdr Novice Bogus\n\
         Reset\n\
         Then Local Echo Goodbye Normal \"Bye\"\n\
         Frobnicate Normal \"Frob\"\n\
         Else Mex M\\Foo Normal Unquoted text\n\
         End Menu\n",
    )?;
    let menu = &menus.menus[0];
    assert_eq!(menu.names, ["Test", "Copy"]);
    assert_eq!(menu.header, MenuHeader::Chat);
    assert!(menu.silent_header && menu.reset);
    assert_eq!(menu.option_width, 6);
    assert_eq!(menu.menu_colour, Some(14));
    assert_eq!(menu.menu_length, 12);
    let header = menu.header_file.as_ref().ok_or("header")?;
    assert!(header.levels.novice && !header.levels.regular);
    assert_eq!(menu.options.len(), 2);
    let bye = &menu.options[0];
    assert_eq!(bye.modifiers.bits(), 0x0009);
    assert_eq!(bye.area_types.bits(), 0x05);
    assert_eq!(menu.options[1].description, "Unquoted text");
    assert_eq!(menu.options[1].modifiers.bits(), 0x0011);
    let messages: Vec<_> = menus
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.severity, diagnostic.message.as_str()))
        .collect();
    assert_eq!(
        messages,
        [
            (Severity::Warning, "unknown display-file level `Bogus`"),
            (Severity::Warning, "unknown menu command `Frobnicate`"),
        ]
    );
    Ok(())
}

#[test]
fn rejects_options_missing_required_fields() -> TestResult {
    let error = parse_text("menus.ctl", "Menu Test\nDisplay_Menu\nEnd Menu\n")
        .err()
        .ok_or("expected error")?;
    assert!(error.to_string().contains("requires an argument"));
    let error = parse_text("menus.ctl", "Menu Test\nGoodbye\nEnd Menu\n")
        .err()
        .ok_or("expected error")?;
    assert!(error.to_string().contains("requires an access level"));
    Ok(())
}
