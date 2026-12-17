//! `ARCmail` ZIP and independently implemented archiver interoperability.
#![allow(clippy::unwrap_used)]

use std::io::{Cursor, Write};
use std::path::Path;

use imp_config::{ArchiverDefinitions, V3Platform};
use imp_ftn::bundle::{self, Error, Member};
use imp_paths::SysPath;
use zip::{ZipWriter, write::SimpleFileOptions};

fn packets() -> [Member; 2] {
    [
        Member {
            name: "00000001.PKT".into(),
            bytes: b"\0\xfffirst".to_vec(),
        },
        Member {
            name: "00000002.pkt".into(),
            bytes: b"\0\x80second".to_vec(),
        },
    ]
}

#[tokio::test]
async fn zip_arc_mail_round_trips_without_external_tools() {
    let temp = tempfile::tempdir().unwrap();
    let paths = SysPath::new(temp.path()).unwrap();
    let packets = packets();
    let zip = bundle::pack(&packets, None, &paths).await.unwrap();
    let output = bundle::unpack(&zip, &ArchiverDefinitions::default(), &paths)
        .await
        .unwrap();
    assert_eq!(output, packets);
    for good in ["000000ff.mo0", "bundle.SUZ", "1234.wEa"] {
        assert!(bundle::is_bundle_name(good));
    }
    for bad in ["00000001.pkt", "bundle.TU", "x.THA0", r"..\bundle.mo0"] {
        assert!(!bundle::is_bundle_name(bad));
    }
    let option_like = Member {
        name: "-opt.pkt".into(),
        bytes: vec![],
    };
    assert!(matches!(
        bundle::pack(&[option_like], None, &paths).await,
        Err(Error::Entry(_))
    ));
}

#[tokio::test]
async fn zip_rejects_path_entries_and_case_collisions() {
    let temp = tempfile::tempdir().unwrap();
    let paths = SysPath::new(temp.path()).unwrap();
    let definitions = ArchiverDefinitions::default();
    for names in [
        ["../escape.pkt", "00000002.pkt"],
        [r"..\escape.pkt", "00000002.pkt"],
        ["00000001.PKT", "00000001.pkt"],
    ] {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for name in names {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"packet").unwrap();
        }
        let zip = writer.finish().unwrap().into_inner();
        assert!(matches!(
            bundle::unpack(&zip, &definitions, &paths).await,
            Err(Error::Entry(_))
        ));
    }
}

#[tokio::test]
#[ignore = "requires a native tar on PATH"]
async fn compress_cfg_drives_native_tar_pack_and_extraction() {
    let temp = tempfile::tempdir().unwrap();
    let paths = SysPath::new(temp.path()).unwrap();
    let definitions = ArchiverDefinitions::parse(
        b"Archiver Tar\n Extension tar\n Ident 257,7573746172\n Add tar -cf %a %f\n Extract tar -xf %a\nEnd\n",
        Path::new("compress.cfg"),
        V3Platform::Nt,
    );
    let packets = packets();
    let archive = bundle::pack(&packets, definitions.find("tar"), &paths)
        .await
        .unwrap();
    assert_eq!(&archive[257..262], b"ustar");
    let output = bundle::unpack(&archive, &definitions, &paths)
        .await
        .unwrap();
    assert_eq!(output, packets);
}
