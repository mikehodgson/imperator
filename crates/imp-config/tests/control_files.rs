//! Config lexer and loader contract tests.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use imp_config::{ConfigItem, SectionKind, Severity, SystemConfig, lex};
use imp_paths::{PathRemap, SysPath};

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

#[test]
fn lexes_each_shipped_control_file() {
    let mut count = 0;
    for entry in fs::read_dir(fixture_root()).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ctl"))
        {
            let bytes = fs::read(&path).unwrap();
            lex(&path, &bytes).unwrap();
            count += 1;
        }
    }
    assert!(count >= 10);
}

#[test]
fn lexer_preserves_cp437_case_substitutions_and_quoted_paths() {
    let path = Path::new("sample.ctl");
    let lines = lex(path, b"  % comment\r\n; comment\n*** banner\n\tUsEs Logo \"C:\\Max BBS\\Caf\x82;%\" ; note\nFormat Date %C-%D-%Y % note\n").unwrap();
    assert_eq!(lines.len(), 2);
    let uses = &lines[0];
    assert!(uses[0].is_keyword("uses"));
    assert_eq!(uses[0].text, "UsEs");
    assert_eq!(uses[2].text, "C:\\Max BBS\\Caf\u{e9};%");
    assert!(uses[2].quoted);
    assert_eq!(uses[2].location.to_string(), "sample.ctl:4:12");
    assert_eq!(lines[1][2].text, "%C-%D-%Y");
    assert_eq!(lines[1].len(), 3);

    let error = lex(path, b"\n Name \"unterminated").unwrap_err();
    assert_eq!(
        error.to_string(),
        "sample.ctl:2:7: unterminated quoted value"
    );
    let error = lex(path, b"\xef\xbb\xbfName \"\xc3\xa9\"\nA\xff").unwrap_err();
    assert_eq!(error.to_string(), "sample.ctl:2:2: invalid UTF-8");
}

#[test]
fn expands_includes_in_order_and_deduplicates_diagnostics() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("Control")).unwrap();
    fs::write(root.join("max.ctl"), "Include \"C:\\Max\\control\\extra file.ctl\"\nInclude MAIN.Ctl\nSystem\n FOSSIL\nEnd System\n").unwrap();
    fs::write(
        root.join("Control").join("Extra File.ctl"),
        "Include main.ctl\nSystem\n Surprise Value\nEnd System\n",
    )
    .unwrap();
    fs::write(
        root.join("Main.ctl"),
        "System\n surprise Other\n Swap\nEnd\n",
    )
    .unwrap();
    let mut resolver = SysPath::new(root).unwrap();
    resolver.add_remap(PathRemap::new(r"C:\Max", root));
    let (config, notes) =
        SystemConfig::load_with_resolver(root.join("max.ctl"), &resolver).unwrap();
    let files: Vec<_> = config
        .files
        .iter()
        .map(|file| file.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(files, ["max.ctl", "Extra File.ctl", "Main.ctl", "Main.ctl"]);
    assert_eq!(config.items.len(), 4);
    assert_eq!(
        notes.iter().map(|note| note.severity).collect::<Vec<_>>(),
        [Severity::Warning, Severity::Info, Severity::Info]
    );
    assert_eq!(notes[0].location.line, 2);
    assert!(notes[0].location.file.ends_with("Main.ctl"));
    let ConfigItem::Section(first) = &config.items[0] else {
        panic!("expected System block")
    };
    assert_eq!(first.directives.len(), 1);
    assert_eq!(first.directives[0].keyword.text, "surprise");
}

#[test]
fn include_failures_point_to_the_referencing_token() {
    let temp = tempfile::tempdir().unwrap();
    let entry = temp.path().join("max.ctl");
    let child = temp.path().join("child.ctl");
    fs::write(&entry, "Include child.ctl\n").unwrap();
    fs::write(&child, "\n Include MAX.CTL\n").unwrap();
    let error = SystemConfig::load(&entry).unwrap_err();
    assert_eq!(error.severity, Severity::Error);
    assert!(error.location.file.ends_with("child.ctl"));
    assert_eq!((error.location.line, error.location.column), (2, 10));
    assert!(error.message.starts_with("include cycle:"));

    fs::write(&child, "Include absent.ctl\n").unwrap();
    let error = SystemConfig::load(&entry).unwrap_err();
    assert!(error.location.file.ends_with("child.ctl"));
    assert_eq!((error.location.line, error.location.column), (1, 9));
    assert!(error.message.starts_with("cannot resolve Include:"));
}

#[test]
fn reports_invalid_block_boundaries() {
    let temp = tempfile::tempdir().unwrap();
    let entry = temp.path().join("max.ctl");
    for (text, line, column, message) in [
        ("MsgArea one\nEnd FileArea\n", 2, 5, "expected End MsgArea"),
        ("  MsgArea one\n", 1, 3, "unclosed MsgArea section"),
        ("End\n", 1, 1, "End without an open section"),
        ("Menu\n", 1, 1, "section requires a name"),
    ] {
        fs::write(&entry, text).unwrap();
        let error = SystemConfig::load(&entry).unwrap_err();
        assert_eq!((error.location.line, error.location.column), (line, column));
        assert_eq!(error.message, message);
    }
}

#[test]
fn diagnoses_unknown_menu_commands_at_the_verb_after_modifiers() {
    let temp = tempfile::tempdir().unwrap();
    let entry = temp.path().join("max.ctl");
    fs::write(
        &entry,
        "Menu Main\n NoDsp NoRIP Link_Menu Main Normal \"Return\"\n NoDsp Bogus Normal \"Other\"\nEnd Menu\n",
    )
    .unwrap();
    let (config, notes) = SystemConfig::load(&entry).unwrap();
    let ConfigItem::Section(menu) = &config.items[0] else {
        panic!("expected menu");
    };
    assert_eq!(menu.directives.len(), 2);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].message, "unknown keyword: Bogus");
    assert_eq!((notes[0].location.line, notes[0].location.column), (3, 8));
}

#[test]
fn accepts_binkp_system_directives_without_diagnostics() {
    let temp = tempfile::tempdir().unwrap();
    let entry = temp.path().join("max.ctl");
    fs::write(
        &entry,
        "System Section\n Binkp Listen *:24554\n Binkp Peer 2:244/1 mail.example.net:24554 secret\n Proxy Allow 192.0.2.0/24\nEnd System Section\n",
    )
    .unwrap();
    let (_, notes) = SystemConfig::load(&entry).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn shipped_system_snapshot() {
    let (config, diagnostics) = SystemConfig::load(fixture_root().join("max.ctl")).unwrap();
    let mut snapshot = String::new();
    for file in &config.files {
        writeln!(
            snapshot,
            "load {}",
            file.file_name().unwrap().to_string_lossy()
        )
        .unwrap();
    }
    for item in &config.items {
        match item {
            ConfigItem::Section(section) => {
                let args = section
                    .header
                    .arguments
                    .iter()
                    .map(|token| token.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                writeln!(
                    snapshot,
                    "{:?} {args} ({} directives)",
                    section.kind,
                    section.directives.len()
                )
                .unwrap();
                if matches!(
                    section.kind,
                    SectionKind::System | SectionKind::MsgArea | SectionKind::FileArea
                ) {
                    for directive in &section.directives {
                        let args = directive
                            .arguments
                            .iter()
                            .map(|token| token.text.as_str())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if args.is_empty() {
                            writeln!(snapshot, "  {}", directive.keyword.text).unwrap();
                        } else {
                            writeln!(snapshot, "  {} {args}", directive.keyword.text).unwrap();
                        }
                    }
                }
            }
            ConfigItem::Directive(directive) => {
                writeln!(snapshot, "directive {}", directive.keyword.text).unwrap();
            }
        }
    }
    for note in diagnostics {
        let file = note.location.file.file_name().unwrap().to_string_lossy();
        writeln!(
            snapshot,
            "{:?} {file}:{}:{}: {}",
            note.severity, note.location.line, note.location.column, note.message
        )
        .unwrap();
    }
    insta::assert_snapshot!(snapshot);
}
