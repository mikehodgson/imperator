//! Semantic area-control parser tests.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use imp_config::{
    AreaDefinitions, AreaEntry, FileAreaFlag, MessageBaseFormat, MessageStyleFlag, OriginAddress,
    SystemConfig,
};

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

fn parse_text(text: &str) -> Result<AreaDefinitions, imp_config::Diagnostic> {
    let temp = tempfile::tempdir().unwrap();
    let entry = temp.path().join("areas.ctl");
    fs::write(&entry, text).unwrap();
    let (config, _) = SystemConfig::load(&entry)?;
    AreaDefinitions::parse(&config)
}

#[test]
fn parses_the_shipped_message_and_file_area_fixtures() {
    let (config, _) = SystemConfig::load(fixture_root().join("msgarea.ctl")).unwrap();
    let messages = AreaDefinitions::parse(&config).unwrap();
    assert_eq!(messages.diagnostics, Vec::<imp_config::Diagnostic>::new());
    assert_eq!(messages.message.len(), 4);
    let [
        AreaEntry::Area(private),
        AreaEntry::Area(public),
        AreaEntry::Area(muffin),
        AreaEntry::Area(netmail),
    ] = messages.message.as_slice()
    else {
        panic!("expected four named message areas");
    };
    assert_eq!(private.name, "1");
    assert_eq!(private.path.as_deref(), Some(r"Msg\Private"));
    assert_eq!(private.renum.max_messages, Some(100));
    assert!(private.style.flags.contains(&MessageStyleFlag::Private));
    assert_eq!(public.name, "2");
    assert!(public.style.flags.contains(&MessageStyleFlag::Public));
    assert_eq!(muffin.tag.as_deref(), Some("MUFFIN"));
    assert_eq!(muffin.style.format, MessageBaseFormat::Squish);
    assert!(muffin.style.flags.contains(&MessageStyleFlag::EchoMail));
    assert_eq!(netmail.name, "NET");
    assert!(netmail.style.flags.contains(&MessageStyleFlag::Netmail));

    let (config, _) = SystemConfig::load(fixture_root().join("filearea.ctl")).unwrap();
    let files = AreaDefinitions::parse(&config).unwrap();
    assert_eq!(files.diagnostics, Vec::<imp_config::Diagnostic>::new());
    assert_eq!(files.file.len(), 4);
    let [
        AreaEntry::Area(unchecked),
        AreaEntry::Area(new_files),
        AreaEntry::Area(utilities),
        AreaEntry::Area(maximus),
    ] = files.file.as_slice()
    else {
        panic!("expected four named file areas");
    };
    assert_eq!(unchecked.name, "0");
    assert_eq!(unchecked.download.as_deref(), Some(r"File\Uncheck"));
    assert_eq!(unchecked.upload.as_deref(), Some(r"File\Uncheck"));
    assert_eq!(new_files.name, "1");
    assert_eq!(utilities.name, "2");
    assert_eq!(maximus.name, "3");
}

#[test]
fn preserves_nested_division_names_and_area_settings() {
    let settings = parse_text(
        r"
MsgDivisionBegin tech Sysop misc\tech Tech Support
MsgArea general
 ACS Normal
 Desc General discussion
 Style *.MSG Matrix Public Anonymous HighBit
 Origin 2:500/1 . Regional origin
 Renum Days 30
 MenuName MESSAGE TECHMSG
 Override MESSAGE msg_reply Sysop R
 Barricade MESSAGE deny.dat
End MsgArea
MsgDivisionBegin nested Normal misc\nested Nested topic
MsgArea faq
End MsgArea
MsgDivisionEnd
MsgDivisionEnd
FileDivisionBegin archives Sysop misc\archives Old files
FileArea docs
 Type CD FreeBytes FreeTime NoIndex
 FileList catalogs\docs.bbs
 Download files\docs
 Upload incoming
End FileArea
FileDivisionEnd
",
    )
    .unwrap();
    assert_eq!(settings.diagnostics, Vec::<imp_config::Diagnostic>::new());
    let [AreaEntry::Division(tech)] = settings.message.as_slice() else {
        panic!("expected root message division");
    };
    assert_eq!(tech.qualified_name, "tech");
    assert_eq!(tech.description, "Tech Support");
    let [AreaEntry::Area(general), AreaEntry::Division(nested)] = tech.children.as_slice() else {
        panic!("expected area followed by nested division");
    };
    assert_eq!(general.name, "tech.general");
    assert_eq!(general.style.format, MessageBaseFormat::Sdm);
    assert!(general.style.flags.contains(&MessageStyleFlag::Netmail));
    assert!(general.style.flags.contains(&MessageStyleFlag::Public));
    assert!(general.style.flags.contains(&MessageStyleFlag::Anonymous));
    assert_eq!(
        general.origin.as_ref().unwrap().primary,
        OriginAddress::Address("2:500/1".to_owned())
    );
    assert_eq!(
        general.origin.as_ref().unwrap().seen_by,
        OriginAddress::SystemDefault
    );
    assert_eq!(general.origin.as_ref().unwrap().text, "Regional origin");
    assert_eq!(general.renum.max_age_days, Some(30));
    assert_eq!(general.menu_names[0].replacement, "TECHMSG");
    assert_eq!(general.overrides[0].hotkey.as_deref(), Some("R"));
    assert_eq!(general.barricades[0].file, "deny.dat");
    assert_eq!(nested.qualified_name, "tech.nested");
    let [AreaEntry::Area(faq)] = nested.children.as_slice() else {
        panic!("expected nested FAQ area");
    };
    assert_eq!(faq.name, "tech.nested.faq");

    let [AreaEntry::Division(archives)] = settings.file.as_slice() else {
        panic!("expected root file division");
    };
    assert_eq!(archives.qualified_name, "archives");
    let [AreaEntry::Area(docs)] = archives.children.as_slice() else {
        panic!("expected docs file area");
    };
    assert_eq!(docs.name, "archives.docs");
    for flag in [
        FileAreaFlag::Slow,
        FileAreaFlag::Staged,
        FileAreaFlag::NoNew,
        FileAreaFlag::FreeBytes,
        FileAreaFlag::FreeTime,
        FileAreaFlag::NoIndex,
    ] {
        assert!(docs.kind.flags.contains(&flag), "missing {flag:?}");
    }
    assert_eq!(docs.file_list.as_deref(), Some(r"catalogs\docs.bbs"));
}

#[test]
fn reports_invalid_area_and_division_data_at_the_source() {
    for (text, line, expected) in [
        (
            "MsgArea foo.bar\nEnd MsgArea\n",
            1,
            "area or division name cannot contain `.`",
        ),
        (
            "MsgDivisionEnd\n",
            1,
            "division end without an open division",
        ),
        (
            "MsgDivisionBegin foo Sysop display\n",
            1,
            "division requires a name, access, display-file path, and description",
        ),
        (
            "MsgArea one\n Renum Max nope\nEnd MsgArea\n",
            2,
            "Renum value must be a non-negative integer",
        ),
        (
            "MsgArea one\n Origin bad . text\nEnd MsgArea\n",
            2,
            "invalid Origin address `bad`",
        ),
        (
            "MsgArea one\n Origin All . text\nEnd MsgArea\n",
            2,
            "invalid Origin address `All`",
        ),
    ] {
        let error = parse_text(text).unwrap_err();
        assert_eq!(error.location.line, line);
        assert_eq!(error.message, expected);
    }

    let error = parse_text("MsgDivisionBegin group Sysop menu Description\n").unwrap_err();
    assert_eq!(error.message, "unclosed division `group`");
    assert_eq!(error.location.line, 1);
}

#[test]
fn expands_file_area_compound_flags_and_warns_on_unknown_values() {
    let settings = parse_text("FileArea x\n Type CD Free Mystery\nEnd FileArea\n").unwrap();
    let [AreaEntry::Area(area)] = settings.file.as_slice() else {
        panic!("expected file area");
    };
    assert_eq!(
        area.kind.flags,
        [
            FileAreaFlag::Slow,
            FileAreaFlag::Staged,
            FileAreaFlag::NoNew,
            FileAreaFlag::FreeTime,
            FileAreaFlag::FreeBytes
        ]
    );
    assert!(
        settings
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message == "unknown file-area Type value: Mystery")
    );
}
