//! Semantic tests for Maximus access-class configuration.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use imp_config::{AccessDefinitions, AccessFlag, MailFlag, SystemConfig};

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

#[test]
fn parses_every_class_and_flag_in_the_shipped_access_file() {
    let (config, _) = SystemConfig::load(fixture_root().join("access.ctl")).unwrap();
    let definitions = AccessDefinitions::parse(&config).unwrap();

    assert_eq!(
        definitions
            .classes
            .iter()
            .map(|class| class.name.as_str())
            .collect::<Vec<_>>(),
        [
            "Transient",
            "Demoted",
            "Limited",
            "Normal",
            "Worthy",
            "Privil",
            "Favored",
            "Extra",
            "Clerk",
            "AsstSysop",
            "Sysop",
            "Hidden",
        ]
    );
    assert_eq!(definitions.diagnostics, Vec::new());

    let transient = &definitions.classes[0];
    assert_eq!(transient.level, 0);
    assert_eq!(transient.description, "Transient");
    assert_eq!(transient.alias.as_deref(), Some("Twit"));
    assert_eq!(transient.key, 'T');
    assert_eq!(transient.call_time_minutes, 15);
    assert_eq!(transient.daily_time_minutes, 15);
    assert_eq!(transient.calls_per_day, None);
    assert_eq!(transient.file_limit_kilobytes, 0);
    assert_eq!(transient.free_ratio_kilobytes, 250);
    assert_eq!(transient.old_privilege, Some(-2));

    let assistant = &definitions.classes[9];
    assert!(assistant.access_flags.contains(AccessFlag::ShowHidden));
    assert!(assistant.access_flags.contains(AccessFlag::ShowAllFiles));
    assert!(assistant.access_flags.contains(AccessFlag::DownloadHidden));
    assert!(!assistant.access_flags.contains(AccessFlag::UploadAny));
    assert!(assistant.mail_flags.contains(MailFlag::LocalEditor));
    assert!(assistant.mail_flags.contains(MailFlag::NetFree));
    assert!(assistant.mail_flags.contains(MailFlag::WriteReadOnly));
    assert_eq!(assistant.access_flags.bits(), 0x0e);
    assert_eq!(assistant.mail_flags.bits(), 0x4c00_0000);

    let sysop = &definitions.classes[10];
    assert!(sysop.access_flags.contains(AccessFlag::UploadAny));
    assert!(sysop.access_flags.contains(AccessFlag::NoFileLimit));
    assert!(sysop.mail_flags.contains(MailFlag::MessageAttributeAny));
    assert!(sysop.mail_flags.contains(MailFlag::NoRealName));
    assert_eq!(sysop.access_flags.bits(), 0x4f);
    assert_eq!(sysop.mail_flags.bits(), 0xdc00_0000);

    let hidden = &definitions.classes[11];
    assert!(hidden.access_flags.contains(AccessFlag::Hangup));
    assert!(hidden.access_flags.contains(AccessFlag::Hide));
    assert_eq!(hidden.minimum_transfer_baud, 1200);
}

#[test]
fn applies_v3_defaults_aliases_compound_flags_and_user_flag_formats() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("access.ctl");
    std::fs::write(
        &path,
        "Access Guest\n\
         Alias NewUser\n\
         Desc A guest class\n\
         Key g\n\
         Calls -1\n\
         Logon 359\n\
         Xfer 1200\n\
         FileRatio 4\n\
         Free 250\n\
         Reward 50\n\
         File LOGIN.BBS\n\
         Flags NoLimits\n\
         Mail ShowPvt Editor\n\
         UserFlags $80000001\n\
         Oldpriv -2\n\
         End Access\n\
         Access Bare\n\
         UserFlags 42\n\
         End Access\n",
    )
    .unwrap();
    let (config, _) = SystemConfig::load(path).unwrap();
    let definitions = AccessDefinitions::parse(&config).unwrap();

    let guest = &definitions.classes[0];
    assert_eq!(guest.description, "A guest class");
    assert_eq!(guest.alias.as_deref(), Some("NewUser"));
    assert_eq!(guest.key, 'G');
    assert_eq!(guest.calls_per_day, None);
    assert_eq!(guest.minimum_logon_baud, 300);
    assert_eq!(guest.minimum_transfer_baud, 1200);
    assert_eq!(guest.file_ratio, 4);
    assert_eq!(guest.free_ratio_kilobytes, 250);
    assert_eq!(guest.upload_reward_percent, 50);
    assert_eq!(guest.login_file.as_deref(), Some("LOGIN.BBS"));
    assert_eq!(guest.access_flags.bits(), 0xc0);
    assert!(guest.access_flags.contains(AccessFlag::NoLimits));
    assert!(guest.mail_flags.contains(MailFlag::ShowPrivate));
    assert!(guest.mail_flags.contains(MailFlag::Editor));
    assert_eq!(guest.user_flags, 0x8000_0001);
    assert_eq!(guest.old_privilege, Some(-2));

    let bare = &definitions.classes[1];
    assert_eq!(bare.level, 10);
    assert_eq!(bare.description, "Bare");
    assert_eq!(bare.key, 'B');
    assert_eq!(bare.call_time_minutes, 45);
    assert_eq!(bare.daily_time_minutes, 60);
    assert_eq!(bare.minimum_logon_baud, 300);
    assert_eq!(bare.minimum_transfer_baud, 300);
    assert_eq!(bare.file_limit_kilobytes, 1000);
    assert_eq!(bare.old_privilege, None);
    assert_eq!(bare.user_flags, 42);
}

#[test]
fn warns_on_unknown_flag_values_and_errors_on_invalid_class_data() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("access.ctl");
    std::fs::write(
        &path,
        "Access Normal\nFlags UnknownFlag\nMailFlags UnknownMail\nEnd Access\n",
    )
    .unwrap();
    let (config, _) = SystemConfig::load(&path).unwrap();
    let definitions = AccessDefinitions::parse(&config).unwrap();
    assert_eq!(definitions.diagnostics.len(), 2);
    assert_eq!(
        definitions.diagnostics[0].message,
        "unknown access flag: UnknownFlag"
    );
    assert_eq!(
        definitions.diagnostics[1].message,
        "unknown mail flag: UnknownMail"
    );
    assert_eq!(definitions.diagnostics[0].location.line, 2);

    std::fs::write(&path, "Access Normal\nLevel 65536\nEnd Access\n").unwrap();
    let (config, _) = SystemConfig::load(&path).unwrap();
    let error = AccessDefinitions::parse(&config).unwrap_err();
    assert_eq!(error.location.line, 2);
    assert!(error.message.contains("Level exceeds"));

    std::fs::write(
        &path,
        "Access Normal\nEnd Access\nAccess normal\nEnd Access\n",
    )
    .unwrap();
    let (config, _) = SystemConfig::load(path).unwrap();
    let error = AccessDefinitions::parse(&config).unwrap_err();
    assert_eq!(error.message, "duplicate access class `normal`");
}
