//! Tests for the offline system check behind `maxctl config check`.

use std::error::Error;
use std::path::{Path, PathBuf};

use max_config::{ConfigCheck, Severity};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

fn has_message(check: &ConfigCheck, severity: Severity, text: &str) -> bool {
    check
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == severity && diagnostic.message.contains(text))
}

#[test]
fn shipped_system_checks_without_errors() {
    let check = ConfigCheck::run(fixture_root().join("max.ctl"));
    assert_eq!(check.count(Severity::Error), 0, "{:#?}", check.diagnostics);
    assert_eq!(
        check.count(Severity::Warning),
        0,
        "{:#?}",
        check.diagnostics
    );
    assert!(has_message(
        &check,
        Severity::Info,
        "obsolete keyword ignored: Video"
    ));
    let summary = check.summary;
    assert_eq!(
        (summary.message_areas, summary.file_areas, summary.menus),
        (4, 4, 9)
    );
    assert_eq!(
        (
            summary.access_classes,
            summary.languages,
            summary.languages_loaded
        ),
        (12, 1, 1)
    );
    assert_eq!((summary.archivers, summary.events), (5, 1));
    let names: Vec<String> = check
        .files
        .iter()
        .filter_map(|file| file.file_name())
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .collect();
    for expected in [
        "max.ctl",
        "menus.ctl",
        "english.mad",
        "compress.cfg",
        "events01.bbs",
    ] {
        assert!(names.iter().any(|name| name == expected), "{names:?}");
    }
}

#[test]
fn reports_problems_in_every_file_and_groups_them() -> TestResult {
    let directory = tempfile::tempdir()?;
    let root = directory.path();
    std::fs::write(
        root.join("max.ctl"),
        "System Section\n  Path System D:\\Bbs\\\n  Path Language Lang\\\n  Frobnicate yes\nEnd System Section\n\
         Include Menus.Ctl\n\
         Language Section\n  Language Klingon\nEnd Language Section\n",
    )?;
    std::fs::write(
        root.join("menus.ctl"),
        "Menu Main\n  Display_Menu Nowhere Demoted \"Go\"\n  Xtern_Concur program Demoted \"Run\"\n\
         Xtern_Erlvl 5 Demoted \"Action\"\n  Xtern_Chain @door Demoted \"Chain\"\n\
         Display_Menu main Demoted \"Again\"\nEnd Menu\n",
    )?;
    let check = ConfigCheck::run(root.join("max.ctl"));

    assert!(has_message(&check, Severity::Warning, "Frobnicate"));
    assert!(has_message(
        &check,
        Severity::Warning,
        "undefined menu `Nowhere`"
    ));
    assert!(has_message(&check, Severity::Info, "`Xtern_Concur`"));
    assert!(!has_message(&check, Severity::Info, "`Xtern_Erlvl`"));
    assert!(!has_message(&check, Severity::Info, "`Xtern_Chain`"));
    assert!(has_message(&check, Severity::Error, "Lang\\Klingon.mad"));
    assert!(has_message(&check, Severity::Info, "events00.bbs"));
    assert!(check.has_errors());
    assert_eq!(check.summary.menus, 1);

    let groups = check.by_file();
    let names: Vec<_> = groups
        .iter()
        .filter_map(|(file, _)| file.file_name())
        .collect();
    assert_eq!(names, ["max.ctl", "menus.ctl"]);
    let lines: Vec<_> = groups[1]
        .1
        .iter()
        .map(|diagnostic| diagnostic.location.line)
        .collect();
    assert_eq!(lines, [2, 3]);
    Ok(())
}

#[test]
fn unreadable_entry_is_a_single_error() {
    let check = ConfigCheck::run("definitely-missing/max.ctl");
    assert_eq!(check.count(Severity::Error), 1);
    assert_eq!(check.files, Vec::<PathBuf>::new());
}
