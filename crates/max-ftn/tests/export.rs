//! External toss-log notification and retry tests.
#![allow(clippy::unwrap_used)]

use std::fs;

use max_ftn::export::{self, Error};
use max_paths::SysPath;
use max_store::ftn::{self, ExportKind};
use max_store::{Database, messages};

#[tokio::test]
async fn flush_retries_after_io_failure_without_duplication_or_consuming_the_queue() {
    let temp = tempfile::tempdir().unwrap();
    let paths = SysPath::new(temp.path()).unwrap();
    let db = Database::open(temp.path().join("test.db")).unwrap();
    let post = |tag, kind| {
        db.write(|tx| {
            let area = messages::ensure_area(tx, tag)?;
            let message = messages::append(tx, area, &messages::MessageData::default())?;
            ftn::queue_local_export(tx, message.id, tag, kind)
        })
        .unwrap();
    };
    post("Echo.test", ExportKind::Echo);
    post("echo.test", ExportKind::Echo);
    post("Net", ExportKind::Netmail);
    let log = String::from(r"logs\echotoss.log");
    let flush = || export::flush_legacy_log(&db, paths.clone(), log.clone());
    assert!(matches!(flush().await, Err(Error::Io(_))));

    fs::create_dir(temp.path().join("logs")).unwrap();
    let file = paths.resolve(&log).unwrap();
    fs::write(&file, b"echo.test").unwrap();
    let (a, b) = tokio::join!(flush(), flush());
    a.unwrap();
    b.unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"echo.test\r\nNET\r\n");
    assert_eq!(db.read(ftn::local_exports).unwrap().len(), 3);

    // A mailer consumed the log. Only a new post should recreate it.
    fs::remove_file(&file).unwrap();
    flush().await.unwrap();
    assert!(!file.exists());
    post("New.echo", ExportKind::Echo);
    flush().await.unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"NEW.ECHO\r\n");
}
