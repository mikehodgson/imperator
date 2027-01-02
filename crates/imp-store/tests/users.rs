//! S02: the user repository and password hashing.

use std::error::Error as StdError;

use imp_store::password::{PasswordHash, Verification};
use imp_store::users::{self, ListOptions, User};
use imp_store::{Database, Error};
use jiff::civil::{DateTime, date};
use md5::{Digest, Md5};

type TestResult = Result<(), Box<dyn StdError>>;

fn now() -> DateTime {
    date(2026, 1, 2).at(3, 4, 5, 0)
}

fn open() -> Result<(tempfile::TempDir, Database), Box<dyn StdError>> {
    let dir = tempfile::tempdir()?;
    let db = Database::open(dir.path().join("max.db"))?;
    Ok((dir, db))
}

fn md5_user(name: &str, cp437_password: &[u8]) -> User {
    let digest: [u8; 16] = Md5::digest(cp437_password).into();
    User::new(name, PasswordHash::legacy_md5(digest), now())
}

#[test]
fn insert_get_update_round_trip() -> TestResult {
    let (_dir, db) = open()?;
    let mut user = md5_user("Kim Sysop", b"secret");
    user.alias = Some("Kimmy".into());
    user.city = "Toronto, ON".into();
    user.priv_level = 100;
    user.keys = 0x8000_0001;
    user.lastread_slot = Some(7);
    user.flags.hotkeys = true;
    user.flags.legacy_bits2 = 0x0104;
    user.settings.default_protocol = -1;
    user.dob_year = Some(1970);
    user.stats.kb_downloaded = 123_456;
    user.expiry.date = Some(date(2027, 1, 1).at(0, 0, 0, 0));
    user.last_call_at = Some(now());
    user.settings.archiver = None;

    let id = db.write(|tx| users::insert(tx, &user))?;
    user.id = id;
    let inserted = db.read(|c| users::get(c, id))?.ok_or("missing user")?;
    assert!(inserted.password.is_legacy());
    user.password = inserted.password.clone();
    assert_eq!(inserted, user);

    user.city = "Ottawa".into();
    user.flags.rip = true;
    db.write(|tx| users::update(tx, &user))?;
    assert_eq!(db.read(|c| users::get(c, id))?, Some(user));
    Ok(())
}

#[test]
fn door_key_survives_rename_but_not_account_replacement() -> TestResult {
    let (_dir, db) = open()?;
    let mut user = md5_user("Original", b"x");
    user.id = db.write(|tx| users::insert(tx, &user))?;
    let key = db.read(|conn| users::door_key(conn, user.id))?;
    user.name = "Renamed".to_owned();
    db.write(|tx| users::update(tx, &user))?;
    assert_eq!(db.read(|conn| users::door_key(conn, user.id))?, key);

    db.write(|tx| {
        users::soft_delete(tx, user.id, now())?;
        users::purge_deleted(tx)
    })?;
    let replacement = db.write(|tx| users::insert(tx, &user))?;
    assert_eq!(replacement, user.id, "SQLite reused the numeric record ID");
    assert_ne!(db.read(|conn| users::door_key(conn, replacement))?, key);
    Ok(())
}

#[test]
fn names_and_aliases_share_a_case_insensitive_namespace() -> TestResult {
    let (_dir, db) = open()?;
    let mut first = User::new("Ann Smith", PasswordHash::legacy_md5([0; 16]), now());
    first.alias = Some("Zed".into());
    db.write(|tx| users::insert(tx, &first))?;

    for (name, alias) in [
        ("ANN SMITH", None),
        ("zed", None),
        ("Bob", Some("ann smith")),
        ("Bob", Some("ZED")),
    ] {
        let mut other = User::new(name, PasswordHash::legacy_md5([0; 16]), now());
        other.alias = alias.map(Into::into);
        assert!(
            matches!(
                db.write(|tx| users::insert(tx, &other)),
                Err(Error::Conflict { .. })
            ),
            "{name}/{alias:?} should conflict"
        );
    }

    let found = db.read(|c| users::find_by_login(c, "zED"))?;
    assert_eq!(found.map(|u| u.name), Some("Ann Smith".to_owned()));
    assert!(db.read(|c| users::find_by_alias(c, "zed"))?.is_some());
    assert!(db.read(|c| users::find_by_name(c, "ann SMITH"))?.is_some());

    // An empty alias is "no alias", so many users can have one.
    for name in ["C", "D"] {
        let mut user = User::new(name, PasswordHash::legacy_md5([0; 16]), now());
        user.alias = Some("  ".into());
        db.write(|tx| users::insert(tx, &user))?;
    }
    Ok(())
}

#[test]
fn soft_delete_list_and_purge() -> TestResult {
    let (_dir, db) = open()?;
    let ids = db.write(|tx| {
        ["A", "B", "C"]
            .into_iter()
            .map(|n| users::insert(tx, &md5_user(n, b"x")))
            .collect::<imp_store::Result<Vec<_>>>()
    })?;
    db.write(|tx| users::soft_delete(tx, ids[1], now()))?;

    let active = db.read(|c| users::list(c, ListOptions::default()))?;
    assert_eq!(
        active.iter().map(|u| u.name.as_str()).collect::<Vec<_>>(),
        ["A", "C"]
    );
    let all = ListOptions {
        include_deleted: true,
        ..ListOptions::default()
    };
    assert_eq!(db.read(|c| users::count(c, true))?, 3);
    let page = db.read(|c| {
        users::list(
            c,
            ListOptions {
                offset: 1,
                limit: Some(1),
                ..all
            },
        )
    })?;
    assert_eq!(page[0].name, "B");
    assert!(page[0].is_deleted());

    // A deleted user still owns its name until purged.
    assert!(
        db.write(|tx| users::insert(tx, &md5_user("b", b"x")))
            .is_err()
    );
    assert!(users::authenticate(&db, "B", "x")?.is_none());

    db.write(|tx| users::undelete(tx, ids[1]))?;
    db.write(|tx| users::soft_delete(tx, ids[1], now()))?;
    assert_eq!(db.write(|tx| users::purge_deleted(tx))?, 1);
    assert_eq!(db.read(|c| users::count(c, true))?, 2);
    db.write(|tx| users::insert(tx, &md5_user("b", b"x")))?;
    assert!(matches!(
        db.write(|tx| users::soft_delete(tx, 9999, now())),
        Err(Error::NotFound(_))
    ));
    Ok(())
}

#[test]
fn legacy_md5_login_upgrades_to_argon2id() -> TestResult {
    let (_dir, db) = open()?;
    // Maximus hashes the lower-cased CP437 bytes: "grüße" is 67 72 81 E1 65.
    let id = db.write(|tx| users::insert(tx, &md5_user("Hans", b"gr\x81\xe1e")))?;

    assert!(users::authenticate(&db, "hans", "wrong")?.is_none());
    let user = users::authenticate(&db, "HANS", "GRüße")?.ok_or("login failed")?;
    assert!(matches!(user.password, PasswordHash::Argon2id(_)));

    let stored = db.read(|c| users::get(c, id))?.ok_or("missing")?;
    assert_eq!(stored.password, user.password);
    assert_eq!(stored.password_changed_at, Some(now()));
    assert!(users::authenticate(&db, "Hans", "GRüße")?.is_some());
    assert!(users::authenticate(&db, "Hans", "grüße")?.is_none());
    assert!(users::authenticate(&db, "Hans", "grusse")?.is_none());
    Ok(())
}

#[test]
fn opening_database_rewraps_persisted_md5_hashes() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("max.db");
    let legacy = PasswordHash::legacy_md5(Md5::digest(b"secret").into());
    let ids = {
        let db = Database::open(&path)?;
        let ids = db.write(|tx| {
            let first = users::insert(tx, &md5_user("First", b"secret"))?;
            let second = users::insert(tx, &md5_user("Second", b"secret"))?;
            tx.execute("UPDATE users SET password = ?1", [legacy.to_stored()])?;
            Ok([first, second])
        })?;
        drop(db);
        ids
    };

    let db = Database::open(&path)?;
    let first = db
        .read(|conn| users::get(conn, ids[0]))?
        .ok_or("missing first")?;
    let second = db
        .read(|conn| users::get(conn, ids[1]))?
        .ok_or("missing second")?;
    assert!(first.password.is_legacy());
    assert!(second.password.is_legacy());
    assert!(
        first
            .password
            .to_stored()
            .starts_with("md5-argon2id:$argon2id$")
    );
    assert_ne!(
        first.password.to_stored(),
        second.password.to_stored(),
        "each account must get its own Argon2 salt"
    );
    assert_eq!(first.password.verify("wrong")?, Verification::Mismatch);
    assert!(matches!(
        first.password.verify("Secret")?,
        Verification::Upgraded(PasswordHash::Argon2id(_))
    ));

    let authenticated = users::authenticate(&db, "First", "Secret")?.ok_or("login failed")?;
    assert!(matches!(authenticated.password, PasswordHash::Argon2id(_)));
    Ok(())
}

#[test]
fn password_hash_forms() -> TestResult {
    let hash = PasswordHash::hash("Secret")?;
    assert!(hash.to_stored().starts_with("$argon2id$"));
    assert_eq!(hash.verify("Secret")?, Verification::Match);
    assert_eq!(hash.verify("SECRET")?, Verification::Mismatch);
    assert_eq!(hash.verify("secret")?, Verification::Mismatch);
    assert_eq!(hash.verify("other")?, Verification::Mismatch);
    assert_eq!(PasswordHash::from_stored(&hash.to_stored())?, hash);

    let legacy = PasswordHash::legacy_md5(Md5::digest(b"secret").into());
    assert!(legacy.is_legacy());
    assert_eq!(legacy.to_stored(), "md5:5ebe2294ecd0e0f08eab7690d2a6ee69");
    assert_eq!(PasswordHash::from_stored(&legacy.to_stored())?, legacy);
    let Verification::Upgraded(upgraded) = legacy.verify("Secret")? else {
        return Err("legacy password not upgraded".into());
    };
    assert_eq!(upgraded.verify("Secret")?, Verification::Match);
    assert_eq!(upgraded.verify("secret")?, Verification::Mismatch);
    // A character with no CP437 form cannot match a Maximus digest.
    assert_eq!(legacy.verify("secret\u{1F600}")?, Verification::Mismatch);

    assert!(PasswordHash::from_stored("plain").is_err());
    assert!(PasswordHash::from_stored("md5:zz").is_err());
    assert!(!format!("{legacy:?}").contains("5ebe"));
    Ok(())
}

#[test]
fn previously_lowercased_argon2id_requires_lowercase_password() -> TestResult {
    // Older Imperator releases hashed the ASCII-lowercased input, without a format marker.
    let old = PasswordHash::from_stored(&PasswordHash::hash("secret")?.to_stored())?;
    assert_eq!(old.verify("secret")?, Verification::Match);
    assert_eq!(old.verify("Secret")?, Verification::Mismatch);
    Ok(())
}
