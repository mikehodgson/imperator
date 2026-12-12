//! Tests for `protocol.ctl`, `compress.cfg`, and `reader.ctl`.

use std::error::Error;
use std::path::{Path, PathBuf};

use max_config::{
    ArchiverCommand, ArchiverDefinitions, ProtocolDefinitions, ProtocolIo, ProtocolType,
    ReaderSettings, Severity, SystemConfig, V3Platform,
};
use max_paths::SysPath;

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

fn load_text(name: &str, text: &str) -> Result<SystemConfig, Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join(name);
    std::fs::write(&path, text)?;
    Ok(SystemConfig::load(&path)?.0)
}

#[test]
fn shipped_protocol_file_defines_no_protocols() -> TestResult {
    let (config, _) = SystemConfig::load(fixture_root().join("protocol.ctl"))?;
    let protocols = ProtocolDefinitions::parse(&config)?;
    assert_eq!(protocols.protocols, Vec::new());
    assert_eq!(protocols.diagnostics, Vec::new());
    Ok(())
}

#[test]
fn external_protocols_parse_and_report_unusable_definitions() -> TestResult {
    let config = load_text(
        "protocol.ctl",
        concat!(
            "Protocol DSZ/Moby\n",
            "    Type Batch\n",
            "    Type Opus\n",
            "    LogFile DSZ%K.Log\n",
            "    DownloadCmd command.com /c rdsz DSZ%K.Log %P\n",
            "    DownloadKeyword \" S \"\n",
            "    FilenameWord 10\n",
            "End Protocol\n",
        ),
    )?;
    let protocols = ProtocolDefinitions::parse(&config)?;
    let [protocol] = protocols.protocols.as_slice() else {
        return Err("expected one protocol".into());
    };
    assert_eq!(protocol.name, "DSZ/Moby");
    assert_eq!(protocol.types, [ProtocolType::Batch, ProtocolType::Opus]);
    assert_eq!(protocol.log_file.as_deref(), Some("DSZ%K.Log"));
    assert_eq!(
        protocol.download_command.as_deref(),
        Some("command.com /c rdsz DSZ%K.Log %P")
    );
    assert_eq!(protocol.download_keyword.as_deref(), Some(" S "));
    assert_eq!(protocol.filename_word, Some(10));
    assert_eq!(protocol.io(false), Some(ProtocolIo::Socket));
    assert_eq!(protocol.io(true), None);
    let messages: Vec<_> = protocols
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.severity, diagnostic.message.as_str()))
        .collect();
    assert_eq!(
        messages,
        [(
            Severity::Warning,
            "external protocol `DSZ/Moby` writes control lines but has no ControlFile"
        )]
    );

    let empty = load_text("protocol.ctl", "Protocol Nothing\nEnd Protocol\n")?;
    assert_eq!(ProtocolDefinitions::parse(&empty)?.diagnostics.len(), 2);

    let bad = load_text("protocol.ctl", "Protocol X\n Type Sideways\nEnd Protocol\n")?;
    assert!(ProtocolDefinitions::parse(&bad).is_err());
    Ok(())
}

#[test]
fn sexyz_definitions_are_usable() -> TestResult {
    let config = load_text(
        "protocol.ctl",
        concat!(
            "Protocol Zmodem (SEXYZ)\n",
            "    Type Batch\n",
            "    LogFile %Ksexyz.log\n",
            "    ControlFile %Ksexyz.lst\n",
            "    DownloadCmd sexyz %P sz @%Ksexyz.lst\n",
            "    UploadCmd sexyz %P rz %v\n",
            "    DownloadString %s\n",
            "    DownloadKeyword z\n",
            "    UploadKeyword Z\n",
            "    FilenameWord 10\n",
            "End Protocol\n",
            "Protocol Zmodem (stdio)\n",
            "    Type Batch\n",
            "    LogFile 100%%.log\n",
            "    DownloadCmd sexyz -raw sz %m\n",
            "    UploadCmd sexyz -raw rz %%P%v\n",
            "    DownloadKeyword z\n",
            "    UploadKeyword Z\n",
            "    FilenameWord 10\n",
            "End Protocol\n",
        ),
    )?;
    let protocols = ProtocolDefinitions::parse(&config)?;
    assert_eq!(protocols.diagnostics, Vec::new());
    let [socket, stdio] = protocols.protocols.as_slice() else {
        return Err("expected two protocols".into());
    };
    assert_eq!(socket.name, "Zmodem (SEXYZ)");
    assert!(socket.has_type(ProtocolType::Batch));
    assert_eq!(
        (socket.io(false), socket.io(true)),
        (Some(ProtocolIo::Socket), Some(ProtocolIo::Socket))
    );
    assert_eq!(
        (stdio.io(false), stdio.io(true)),
        (Some(ProtocolIo::Stdio), Some(ProtocolIo::Stdio))
    );
    Ok(())
}

#[test]
fn shipped_compress_cfg_honours_platform_prefixes() -> TestResult {
    let resolver = SysPath::new(fixture_root())?;
    let path = resolver.resolve_existing("compress.cfg")?;
    let nt = ArchiverDefinitions::load(&path, V3Platform::Nt)?;
    assert_eq!(nt.diagnostics, Vec::new());
    let names: Vec<_> = nt
        .archivers
        .iter()
        .map(|archiver| archiver.name.as_str())
        .collect();
    assert_eq!(names, ["ARC", "ZIP", "LH113", "LHarc", "ARJ"]);

    let zip = nt.find("zip").ok_or("ZIP")?;
    assert_eq!(zip.extension.as_deref(), Some("ZIP"));
    assert_eq!(
        zip.format_command(ArchiverCommand::Add, "C:\\OLR\\MAXIMUS.QWK", "*.*")
            .as_deref(),
        Some("pkzip -a C:\\OLR\\MAXIMUS.QWK *.*")
    );
    assert_eq!(
        zip.command(ArchiverCommand::Extract),
        Some("pkunzip -n %a %f")
    );
    assert_eq!(zip.command(ArchiverCommand::View), Some("pkzip -v %a"));
    assert_eq!(nt.find("ARC").and_then(|arc| arc.add.as_deref()), None);

    let dos = ArchiverDefinitions::load(&path, V3Platform::Dos)?;
    assert_eq!(dos.archivers.len(), 7);
    assert_eq!(
        dos.find("PAK").and_then(|pak| pak.view.as_deref()),
        Some("pak v %a")
    );
    let os2 = ArchiverDefinitions::load(&path, V3Platform::Os2)?;
    assert_eq!(
        os2.find("ARJ").and_then(|arj| arj.add.as_deref()),
        Some("--- arj not supported under OS/2 ---")
    );
    Ok(())
}

#[test]
fn detects_archives_by_signature() -> TestResult {
    let resolver = SysPath::new(fixture_root())?;
    let path = resolver.resolve_existing("compress.cfg")?;
    let archivers = ArchiverDefinitions::load(&path, V3Platform::Dos)?;
    let detect = |data: &[u8]| {
        archivers
            .detect(data)
            .map(|archiver| archiver.name.as_str())
    };
    assert_eq!(detect(b"PK\x03\x04rest of zip"), Some("ZIP"));
    assert_eq!(detect(b"\x60\xea header"), Some("ARJ"));
    assert_eq!(detect(b"\x1a\x08arc"), Some("ARC"));
    assert_eq!(detect(b"..-lh5-"), Some("LHarc"), "later definition wins");
    assert_eq!(detect(b"ZOO 2.10 Archive"), Some("ZOO"));
    assert_eq!(detect(b"stuff\xfe\x00"), Some("PAK"));
    assert_eq!(detect(b"plain text"), None);
    Ok(())
}

#[test]
fn shipped_reader_settings_parse() -> TestResult {
    let (config, _) = SystemConfig::load(fixture_root().join("reader.ctl"))?;
    let reader = ReaderSettings::parse(&config)?;
    assert_eq!(reader.archivers.as_deref(), Some("Compress.Cfg"));
    assert_eq!(reader.packet_name.as_deref(), Some("MAXIMUS"));
    assert_eq!(reader.work_directory.as_deref(), Some("Olr\\"));
    assert_eq!(reader.phone_number.as_deref(), Some("(123) 456-7890"));
    assert_eq!(reader.max_messages, Some(1200));
    assert_eq!(reader.diagnostics, Vec::new());

    let long = load_text(
        "reader.ctl",
        "Reader Section\n Packet Name LONGPACKETNAME\n Max Messages lots\nEnd Reader Section\n",
    )?;
    assert!(ReaderSettings::parse(&long).is_err());
    let long = load_text(
        "reader.ctl",
        "Reader Section\n Packet Name LONGPACKETNAME\nEnd Reader Section\n",
    )?;
    let reader = ReaderSettings::parse(&long)?;
    assert_eq!(reader.packet_name.as_deref(), Some("LONGPACK"));
    assert_eq!(reader.diagnostics.len(), 1);
    Ok(())
}
