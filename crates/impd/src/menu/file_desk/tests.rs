use super::*;
use imp_config::AccessDefinitions;

fn caller_class(file_limit: u32, ratio: u16, free_ratio: u16, flags: &str) -> AccessClass {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("max.ctl");
    fs::write(
        &config,
        format!(
            "Access Caller\n Level 0\n FileLimit {file_limit}\n FileRatio {ratio}\n RatioFree {free_ratio}\n Flags {flags}\nEnd Access\n"
        ),
    )
    .unwrap();
    let (config, _) = imp_config::SystemConfig::load(config).unwrap();
    AccessDefinitions::parse(&config).unwrap().classes.remove(0)
}

fn caller() -> User {
    User::new(
        "Ada Lovelace",
        imp_store::password::PasswordHash::hash("analytical-engine").unwrap(),
        "2026-01-01T00:00:00".parse().unwrap(),
    )
}

fn available(size: u64, free_bytes: bool) -> AvailableFile {
    AvailableFile {
        id: 1,
        name: "test.zip".into(),
        path: PathBuf::from("test.zip"),
        size,
        free_bytes,
    }
}

#[test]
#[allow(clippy::unwrap_used)]
fn title_rows_keep_the_v3_columns_counter_and_offline_marker() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("max.ctl");
    fs::write(&config, "FileArea TEST\n Type DateAuto\nEnd FileArea\n").unwrap();
    let (config, _) = imp_config::SystemConfig::load(config).unwrap();
    let definition = imp_config::AreaDefinitions::parse(&config).unwrap();
    let area = area(&definition.file[0]).unwrap();
    let date = "2026-01-02T00:00:00".parse().unwrap();
    let style = FileDateStyle {
        automatic: false,
        format: "%m-%d-%y",
    };
    let available = title_row(
        &style,
        area,
        &FileData {
            name: "DEMO.ZIP".into(),
            size: Some(2031),
            file_date: Some(date),
            download_count: 12,
            description: vec!["This description wraps when it reaches the edge".into()],
            ..FileData::default()
        },
        "offline",
        61,
        Some(date),
    );
    let offline = title_row(
        &style,
        area,
        &FileData {
            name: "GONE.ZIP".into(),
            flags: FileFlags::OFFLINE | FileFlags::DLCTR,
            description: vec!["Legacy listing".into()],
            ..FileData::default()
        },
        "offline",
        61,
        Some(date),
    );
    insta::assert_snapshot!(format!("{available}{offline}"), @r"
    DEMO.ZIP        2031 01-02-26 * [  12] This description wraps
                                    when it reaches the edge
    GONE.ZIP     offline            [   0] Legacy listing
    ");
}

#[test]
#[allow(clippy::unwrap_used)]
fn date_list_rows_use_catalogue_size_and_date() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("max.ctl");
    fs::write(&config, "FileArea TEST\n Type DateList\nEnd FileArea\n").unwrap();
    let (config, _) = imp_config::SystemConfig::load(config).unwrap();
    let definition = imp_config::AreaDefinitions::parse(&config).unwrap();
    let row = title_row(
        &FileDateStyle {
            automatic: false,
            format: "%m-%d-%y",
        },
        area(&definition.file[0]).unwrap(),
        &FileData {
            name: "DEMO.ZIP".into(),
            size: Some(2031),
            file_date: Some("2026-01-02T00:00:00".parse().unwrap()),
            description: vec!["Description".into()],
            ..FileData::default()
        },
        "offline",
        80,
        None,
    );
    assert!(row.contains("2031 01-02-26"));
    assert!(row.contains("Description"));
}

#[test]
#[allow(clippy::unwrap_used)]
fn custom_area_rows_support_widths_and_two_columns() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("max.ctl");
    fs::write(&config, "FileArea FIRST\n Desc First area\nEnd FileArea\nFileArea SECOND\n Desc Second area\nEnd FileArea\n").unwrap();
    let (config, _) = imp_config::SystemConfig::load(config).unwrap();
    let definition = imp_config::AreaDefinitions::parse(&config).unwrap();
    let entries: Vec<_> = definition.file.iter().collect();
    let rows = formatted_area_rows(&entries, "", "%-8.8# %-12.12n%2c%x0a");
    assert_eq!(rows, ["FIRST    First area  ", "SECOND   Second area \n"]);
}

#[test]
#[allow(clippy::unwrap_used)]
fn download_limits_check_daily_kilobytes_and_ratio_allowance() {
    let class = caller_class(10, 2, 5, "");
    let mut user = caller();
    user.stats.kb_uploaded = 3;
    user.stats.kb_downloaded = 5;
    user.stats.kb_downloaded_today = 4;
    assert!(download_limits_allow(
        &class,
        &user,
        &[available(1024, false)]
    ));

    user.stats.kb_downloaded_today = 10;
    assert!(!download_limits_allow(
        &class,
        &user,
        &[available(1, false)]
    ));

    user.stats.kb_downloaded_today = 0;
    assert!(!download_limits_allow(
        &class,
        &user,
        &[available(5 * 1024, false)]
    ));
    // Uploaded allowance (6 KB) and RatioFree (5 KB) are alternatives.
    assert!(!download_limits_allow(
        &class,
        &user,
        &[available(2048, false)]
    ));
}

#[test]
#[allow(clippy::unwrap_used)]
fn download_limits_allow_free_bytes_and_no_file_limit_classes() {
    let class = caller_class(0, 5, 0, "");
    let mut user = caller();
    user.stats.kb_downloaded = 50;
    user.stats.kb_downloaded_today = 10;
    assert!(!download_limits_allow(
        &class,
        &user,
        &[available(1024 * 1024, false)]
    ));
    assert!(download_limits_allow(
        &class,
        &user,
        &[available(1024 * 1024, true)]
    ));

    let unlimited = caller_class(0, 5, 0, "NoFileLimit");
    assert!(download_limits_allow(
        &unlimited,
        &user,
        &[available(1024 * 1024, false)]
    ));
}

#[test]
#[allow(clippy::unwrap_used)]
fn download_limits_apply_free_ratio_and_unrestricted_ratio() {
    let class = caller_class(100, 2, 5, "");
    let user = caller();
    assert!(download_limits_allow(
        &class,
        &user,
        &[available(5 * 1024, false)]
    ));

    let no_ratio = caller_class(100, 0, 0, "");
    assert!(download_limits_allow(
        &no_ratio,
        &user,
        &[available(100 * 1024, false)]
    ));
}

#[test]
fn download_count_limit_includes_free_files_and_allows_an_exact_limit() {
    let mut class = caller_class(100, 0, 0, "Hide\n FileCountLimit 2");
    assert_eq!(class.file_count_limit, Some(2));
    let mut user = caller();
    user.stats.files_downloaded_today = 1;
    let files = [available(1, true), available(1, false)];
    assert!(download_limits_allow(&class, &user, &files[..1]));
    assert!(!download_limits_allow(&class, &user, &files));
    class.access_flags = caller_class(0, 0, 0, "NoFileLimit").access_flags;
    assert!(download_limits_allow(&class, &user, &files));
}

#[test]
fn download_protocol_names_map_to_built_in_selections() {
    assert_eq!(protocol_number("Xmodem"), Some(-2));
    assert_eq!(protocol_number("YMODEM-G"), Some(-7));
    assert_eq!(protocol_number("Zmodem"), Some(-6));
    assert_eq!(protocol_number("SEALINK"), None);
}
