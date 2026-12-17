//! Symbol, formatting, and RIP alternate compatibility with MAID.

use std::path::Path;

use imp_config::{MadFile, V3Platform};
use imp_display::language::{Language, LanguageError, Languages, Param, StringId, render};
use imp_paths::SysPath;
use imp_term::avatar::AvatarTranslator;
use imp_term::{OutputCharset, TerminalEncoder, VideoMode};

fn english() -> Result<MadFile, Box<dyn std::error::Error>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system");
    Ok(
        MadFile::load("Lang\\english.mad", &SysPath::new(path)?, V3Platform::Nt)
            .map_err(|error| error.message)?,
    )
}

#[test]
fn symbolic_ids_match_english_source_and_compiled_slots() {
    let english = english().unwrap();
    for id in [
        StringId::WrongPassword,
        StringId::PressEnter,
        StringId::Password,
        StringId::LogInvalidPassword,
        StringId::InvalidPassword,
        StringId::City,
        StringId::Phone,
        StringId::Handle,
        StringId::ListOption,
        StringId::PressEnterContinue,
        StringId::LogCalling,
        StringId::RipStatus,
        StringId::LogUnknownName,
        StringId::LogApplication,
        StringId::LogBadName,
        StringId::FirstName,
        StringId::LastName,
        StringId::AliasSuffix,
        StringId::InvalidName,
        StringId::PrivateSystem,
        StringId::CreatePassword,
        StringId::RepeatPassword,
    ] {
        assert_eq!(english.symbol(id.symbol()).unwrap().number, id.number());
        let languages = Languages {
            default: Language::Compiled(&english.table),
            selected: Some(Language::Source(&english)),
        };
        assert_eq!(
            languages.get(id, false).unwrap(),
            english.table.string(id.number()).unwrap()
        );
        assert_eq!(
            languages.get(id, true).unwrap(),
            english
                .table
                .alternate(id.number())
                .unwrap_or_else(|| languages.get(id, false).unwrap())
        );
    }
}

#[test]
fn missing_local_symbol_falls_back_and_formats_authentic_template() {
    let english = english().unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("local.mad"),
        b":global\r\npress_enter_s=\"Ready\";\r\n@RIP press_enter_s=\"!|*\\n\";\r\n",
    )
    .unwrap();
    let local = MadFile::load(
        "local.mad",
        &SysPath::new(dir.path()).unwrap(),
        V3Platform::Nt,
    )
    .unwrap();
    let languages = Languages {
        default: Language::Source(&english),
        selected: Some(Language::Source(&local)),
    };
    assert_eq!(
        languages.get(StringId::PressEnter, false).unwrap(),
        b"Ready"
    );
    assert!(
        languages
            .get(StringId::PressEnter, true)
            .unwrap()
            .starts_with(b"!|*")
    );
    let template = languages.get(StringId::ListOption, false).unwrap();
    let mut tty = AvatarTranslator::new(TerminalEncoder::new(VideoMode::Tty, OutputCharset::Utf8));
    assert_eq!(
        render(template, &[Param::Int(3), Param::Text("Entrée")], &mut tty).unwrap(),
        "  3) Entrée\r\n".as_bytes()
    );
    assert!(matches!(
        render(template, &[Param::UInt(3)], &mut tty),
        Err(LanguageError::Format(_))
    ));
    let mut ansi =
        AvatarTranslator::new(TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8));
    assert!(
        render(template, &[Param::Int(3), Param::Text("Entrée")], &mut ansi)
            .unwrap()
            .starts_with(b"\x1b[")
    );
}

#[test]
fn applies_c_width_precision_and_sign() {
    let mut terminal =
        AvatarTranslator::new(TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Cp437));
    let bytes = render(
        b"%-*.*s %+04ld %04X %%",
        &[
            Param::Int(5),
            Param::Int(3),
            Param::Text("Maximus"),
            Param::Int(-3),
            Param::UInt(42),
        ],
        &mut terminal,
    )
    .unwrap();
    assert_eq!(bytes, b"Max   -003 002A %");
}

#[test]
fn v4_colour_source_is_identical_in_maid_and_mecca() {
    use imp_display::compiler::{SourceKind, compile};
    use imp_term::ColourDepth;

    let dir = tempfile::tempdir().unwrap();
    let paths = SysPath::new(dir.path()).unwrap();
    std::fs::write(
        dir.path().join("art.mad"),
        b":global\r\npress_enter_s=V4COLOR(rgb:028cff,idx:236) \"Hi\";\r\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("art.mec"),
        b"[v4color rgb:028cff idx:236]Hi",
    )
    .unwrap();
    let mad = MadFile::load("art.mad", &paths, V3Platform::Nt).unwrap();
    let language = Languages {
        default: Language::Source(&mad),
        selected: None,
    };
    let bytes = language.get(StringId::PressEnter, false).unwrap();
    assert_eq!(compile(&paths, "art.mec", SourceKind::Mec).unwrap(), bytes);
    let mut ansi = AvatarTranslator::new(
        TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Utf8)
            .with_colour(ColourDepth::TrueColor, false),
    );
    assert_eq!(
        render(bytes, &[], &mut ansi).unwrap(),
        b"\x1b[38;2;2;140;255;48;5;236;25mHi"
    );
}
