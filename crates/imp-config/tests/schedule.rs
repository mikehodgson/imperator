//! Tests for `colors.ctl` and `events*.bbs`.

use std::error::Error;
use std::path::{Path, PathBuf};

use imp_config::{
    ColorDefinitions, ColorSlot, DAY_ALL, EventFile, EventTime, Severity, SystemConfig,
};

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

#[test]
fn shipped_colors_file_defines_every_slot() -> TestResult {
    let (config, _) = SystemConfig::load(fixture_root().join("colors.ctl"))?;
    let colors = ColorDefinitions::parse(&config)?;
    assert_eq!(colors.diagnostics, Vec::new());
    let expected = [
        0x70, 0xf0, 0x70, 0x1f, 0x1e, 0x1e, 0x70, 0x47, 0x1f, 0x1e, 0x17, 0x1a, 0x1e, 0x1f, 0x1f,
        0x1b, 0x0e, 0x0f,
    ];
    let slots: Vec<_> = ColorSlot::all().zip(expected).collect();
    assert_eq!(colors.attributes, slots);
    assert_eq!(colors.get(ColorSlot::StatusChat), Some(0xf0));
    Ok(())
}

#[test]
fn colour_statements_warn_and_reject_bad_names() -> TestResult {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("colors.ctl");
    std::fs::write(
        &path,
        "Colours Section\n Menu Name Yellow\n WFC Line red\n WFC Line cyan on red\nEnd Colours Section\n",
    )?;
    let (config, _) = SystemConfig::load(&path)?;
    let colors = ColorDefinitions::parse(&config)?;
    assert_eq!(colors.attributes, [(ColorSlot::WfcLine, 0x43)]);
    assert_eq!(colors.diagnostics.len(), 1);
    assert_eq!(colors.diagnostics[0].severity, Severity::Warning);
    assert!(colors.diagnostics[0].message.contains("obsolete"));

    std::fs::write(
        &path,
        "Colors Section\n Popup Text mauve\nEnd Colors Section\n",
    )?;
    let (config, _) = SystemConfig::load(&path)?;
    let error = ColorDefinitions::parse(&config)
        .err()
        .ok_or("expected an error")?;
    assert_eq!((error.severity, error.location.line), (Severity::Error, 2));
    Ok(())
}

#[test]
fn extended_colour_slots_keep_full_style_and_respect_legacy_overrides() -> TestResult {
    use imp_term::{Colour, Rgb, Style};

    let directory = tempfile::tempdir()?;
    let path = directory.path().join("colors.ctl");
    std::fs::write(
        &path,
        "Colors Section\n Status Bar v4color rgb:028cff idx:236\n WFC Line v4color idx:40 idx:0\n WFC Line cyan on red\nEnd Colors Section\n",
    )?;
    let (config, _) = SystemConfig::load(&path)?;
    let definitions = ColorDefinitions::parse(&config)?;
    assert_eq!(
        definitions.style(ColorSlot::StatusBar),
        Some(Style::new(
            Colour::Rgb(Rgb::new(2, 140, 255)),
            Colour::Indexed(236)
        )),
    );
    assert_eq!(definitions.get(ColorSlot::WfcLine), Some(0x43));
    assert_eq!(
        definitions.style(ColorSlot::WfcLine),
        Some(Style::new(Colour::Classic(3), Colour::Classic(4)))
    );
    Ok(())
}

#[test]
fn shipped_event_files_parse() -> TestResult {
    for task in [0, 1] {
        let file = EventFile::load(&fixture_root().join(EventFile::file_name(task)))?;
        assert_eq!(file.diagnostics, Vec::new());
        let [event] = file.events.as_slice() else {
            return Err(format!("expected one event, got {:?}", file.events).into());
        };
        assert_eq!(event.days, DAY_ALL);
        assert_eq!(
            event.start,
            EventTime {
                hour: 13,
                minute: 0
            }
        );
        assert_eq!(
            event.end,
            EventTime {
                hour: 23,
                minute: 0
            }
        );
        assert_eq!((event.bells, event.max_yells), (Some(3), 3));
        assert_eq!(
            (event.tune.as_str(), event.exit_errorlevel),
            ("random", None)
        );
        assert!(event.is_active(3, 13 * 60 + 30));
    }
    Ok(())
}
