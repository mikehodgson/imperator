use super::{
    native_doors::{driver, login},
    *,
};
use max_store::files::{self, EntryData, FileData};
use tokio::io::AsyncBufReadExt;

const DATA: &[u8] = b"\0\xff\xffss\xff\r\n\x80\n";
const UPLOAD_REPEATS: usize = 4096;
const USERS: [&str; 3] = ["Ada Lovelace", "Alan Turing", "Grace Hopper"];

async fn fixture() -> (tempfile::TempDir, Daemon, Vec<i64>) {
    let root = tempfile::Builder::new()
        .prefix("protocol test ")
        .tempdir()
        .unwrap();
    let drivers = root.path().join("Driver Files");
    std::fs::create_dir(&drivers).unwrap();
    let program = driver(&drivers, "max-xfer-testdriver");
    let config = format!(
        r#"{MAX_CTL}
Access Caller
 Level 0
End Access
FileArea PUBLIC
 Download Public
 Upload Public
End FileArea
Menu MAIN
 File_Download "" "D Download"
 File_Upload "" "U Upload"
End Menu
Protocol MenuLoop
 Type Bi
 Type Opus
 Type Errorlevel
 LogFile %Kloop.log
 ControlFile %Kloop.lst
 DownloadCmd "Driver Files/{program}" %P exchange @%Kloop.lst "%v"
 UploadCmd "Driver Files/{program}" - recv-menu "%v"
 DownloadString %s
 DownloadKeyword z
 UploadKeyword Z
 FilenameWord 10
 DescriptWord 13
End Protocol
"#,
    );
    std::fs::write(root.path().join("max.ctl"), config).unwrap();
    std::fs::create_dir(root.path().join("Public")).unwrap();
    for name in ["CONFIRM.BIN", "NOLOG.BIN"] {
        std::fs::write(root.path().join("Public").join(name), DATA).unwrap();
    }
    let daemon = Daemon::start(root.path()).await.unwrap();
    let ids = daemon
        .database()
        .write_async(|db| {
            let area = files::ensure_area(db, "PUBLIC")?;
            for name in ["CONFIRM.BIN", "NOLOG.BIN"] {
                files::append(
                    db,
                    area,
                    &EntryData::File(FileData {
                        name: name.into(),
                        size: Some(DATA.len().try_into().unwrap()),
                        ..FileData::default()
                    }),
                )?;
            }
            USERS
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let mut user = User::new(
                        *name,
                        PasswordHash::hash("analytical-engine").unwrap(),
                        "2026-01-01T00:00:00".parse().unwrap(),
                    );
                    if index != 0 {
                        user.settings.default_protocol = 0;
                    }
                    users::insert(db, &user)
                })
                .collect()
        })
        .await
        .unwrap();
    (root, daemon, ids)
}

async fn read_file(reader: &mut (impl tokio::io::AsyncBufRead + Unpin), name: &str) {
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line.trim(), name);
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line.trim().parse::<usize>().unwrap(), DATA.len());
    let mut bytes = vec![0; DATA.len()];
    reader.read_exact(&mut bytes).await.unwrap();
    assert_eq!(bytes, DATA);
}

async fn send_files(writer: &mut (impl AsyncWrite + Unpin), names: &[&str]) {
    let data = DATA.repeat(UPLOAD_REPEATS);
    for name in names {
        writer
            .write_all(format!("{name}\n{}\n", data.len()).as_bytes())
            .await
            .unwrap();
        writer.write_all(&data).await.unwrap();
    }
    writer.write_all(b"\n").await.unwrap();
    writer.flush().await.unwrap();
}

async fn external_round_trip<S: AsyncRead + AsyncWrite + Unpin>(stream: S, index: usize) {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut reader = tokio::io::BufReader::new(reader);
    let mut dialog = vec![
        ("Select an option: ", "d\r"),
        ("Filename or mask (? for help): ", "CONFIRM.BIN NOLOG.BIN\r"),
    ];
    if index == 0 {
        dialog.push((
            "Transfer protocol [XMODEM/YMODEM/ZMODEM/MenuLoop]: ",
            "MenuLoop\r",
        ));
    }
    dialog.push(("Start a MenuLoop download now.\r\n", ""));
    transfer_menu(&mut reader, &mut writer, &dialog).await;
    read_file(&mut reader, "CONFIRM.BIN").await;
    read_file(&mut reader, "NOLOG.BIN").await;
    assert_eq!(reader.read_u8().await.unwrap(), b'\n');
    writer.write_all(b"ok\n").await.unwrap();
    let bidirectional = format!("BI{index}.DAT");
    let unconfirmed = format!("NOLOG{index}.DAT");
    send_files(&mut writer, &[&bidirectional, &unconfirmed]).await;
    transfer_menu(
        &mut reader,
        &mut writer,
        &[
            ("ok\n", ""),
            ("Uploaded 1 file(s).", ""),
            ("Select an option: ", "u\r"),
        ],
    )
    .await;
    let mut dialog = Vec::new();
    if index == 0 {
        dialog.push((
            "Transfer protocol [XMODEM/YMODEM/ZMODEM/MenuLoop]: ",
            "MenuLoop\r",
        ));
    }
    dialog.push(("Start a MenuLoop upload now.\r\n", ""));
    transfer_menu(&mut reader, &mut writer, &dialog).await;
    let upload = format!("UP{index}.DAT");
    send_files(&mut writer, &[&upload]).await;
    transfer_menu(
        &mut reader,
        &mut writer,
        &[
            ("ok\n", ""),
            ("Uploaded 1 file(s).", ""),
            ("Select an option: ", ""),
        ],
    )
    .await;
    if index == 0 {
        writer.write_all(b"u\r").await.unwrap();
        transfer_menu(
            &mut reader,
            &mut writer,
            &[
                (
                    "Transfer protocol [XMODEM/YMODEM/ZMODEM/MenuLoop]: ",
                    "MenuLoop\r",
                ),
                ("Start a MenuLoop upload now.\r\n", ""),
            ],
        )
        .await;
        send_files(&mut writer, &["ERROR.DAT"]).await;
        transfer_menu(
            &mut reader,
            &mut writer,
            &[("ok\n", ""), ("The file transfer did not complete.", "")],
        )
        .await;
    }
}

#[tokio::test]
async fn external_transfers_credit_only_confirmed_files_over_all_transports() {
    let (root, daemon, ids) = fixture().await;
    let telnet = async {
        let socket = TcpStream::connect(daemon.address(Transport::Telnet).unwrap())
            .await
            .unwrap();
        let mut stream = telnet_data(socket);
        login(&mut stream, USERS[0]).await;
        external_round_trip(stream, 0).await;
    };
    let rlogin = async {
        let mut stream = TcpStream::connect(daemon.address(Transport::RLogin).unwrap())
            .await
            .unwrap();
        stream
            .write_all(b"\0client\0Alan Turing\0ansi/38400\0")
            .await
            .unwrap();
        read_until(&mut stream, "Name: Alan Turing").await;
        stream.write_all(b"\r").await.unwrap();
        read_until(&mut stream, "Password: ").await;
        stream.write_all(b"analytical-engine\r").await.unwrap();
        external_round_trip(stream, 1).await;
    };
    let ssh = async {
        let mut client = ssh_connect(daemon.address(Transport::Ssh).unwrap()).await;
        assert!(
            client
                .authenticate_password(USERS[2], "analytical-engine")
                .await
                .unwrap()
                .success()
        );
        external_round_trip(ssh_shell(&client).await.into_stream(), 2).await;
    };
    tokio::time::timeout(Duration::from_secs(30), async {
        tokio::join!(telnet, rlogin, ssh)
    })
    .await
    .unwrap();
    daemon
        .database()
        .read(|db| {
            for id in ids {
                let stats = users::get_active(db, id)?.stats;
                assert_eq!(stats.files_downloaded, 1);
                assert_eq!(stats.files_uploaded, 2);
            }
            let area = files::area_by_tag(db, "PUBLIC")?.unwrap();
            for (name, downloads) in [("CONFIRM.BIN", 3), ("NOLOG.BIN", 0)] {
                let entry = files::find(db, area.id, name)?.unwrap();
                let file = entry.data.as_file().unwrap();
                assert_eq!(file.download_count, downloads);
            }
            for index in 0..3 {
                for prefix in ["BI", "UP"] {
                    let name = format!("{prefix}{index}.DAT");
                    let entry = files::find(db, area.id, &name)?.unwrap();
                    assert_eq!(
                        entry.data.as_file().unwrap().description,
                        ["Confirmed in protocol log"]
                    );
                    assert_eq!(
                        std::fs::read(root.path().join("Public").join(name)).unwrap(),
                        DATA.repeat(UPLOAD_REPEATS)
                    );
                }
                assert!(files::find(db, area.id, &format!("NOLOG{index}.DAT"))?.is_none());
            }
            assert!(files::find(db, area.id, "ERROR.DAT")?.is_none());
            Ok(())
        })
        .unwrap();
    assert!(!root.path().join("Public").join("ERROR.DAT").exists());
    daemon.shutdown("Done", Duration::from_secs(2)).await;
}
