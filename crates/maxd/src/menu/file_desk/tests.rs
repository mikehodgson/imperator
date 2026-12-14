use super::*;

#[test]
#[allow(clippy::unwrap_used)]
fn title_rows_keep_the_v3_columns_counter_and_offline_marker() {
    let temp = tempfile::tempdir().unwrap();
    let config = temp.path().join("max.ctl");
    fs::write(&config, "FileArea TEST\n Type DateAuto\nEnd FileArea\n").unwrap();
    let (config, _) = max_config::SystemConfig::load(config).unwrap();
    let definition = max_config::AreaDefinitions::parse(&config).unwrap();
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
