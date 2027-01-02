//! Users: `USER.BBS` (and the `USER.IDX` consistency check) into the `users` table.

use std::collections::HashMap;
use std::fs;

use anyhow::Result;
use imp_config::SystemFile;
use imp_core::timestamp::DosStamp;
use imp_legacy::users::{self as v3, Password};
use imp_store::Error as StoreError;
use imp_store::password::PasswordHash;
use imp_store::users::{self, Expiry, Flags, Settings, Stats, User};

use crate::Importer;
use crate::report::Step;

/// Obsolete `bits2` values kept verbatim in `legacy_bits2`.
const LEGACY_BITS2: u16 = 0xFF24;

pub(crate) fn import(imp: &mut Importer<'_>) -> Result<()> {
    let Some(file) = load(imp)? else {
        return Ok(());
    };
    let converted = prepare(imp, &file)?;
    insert(imp, converted, file.users.len())
}

/// Reads `USER.BBS` and checks `USER.IDX` against it. `None` when there is no user file.
fn load(imp: &mut Importer<'_>) -> Result<Option<v3::UserFile>> {
    let Some(name) = imp.system.system_file(SystemFile::Password, ".BBS") else {
        imp.report.warn(
            Step::Users,
            "max.ctl",
            "no `File Password`; no users imported",
        );
        return Ok(None);
    };
    let path = match imp.system.resolve(&name) {
        Ok(path) if path.is_file() => path,
        _ => {
            imp.report.warn(
                Step::Users,
                name,
                "the user file does not exist; no users imported",
            );
            return Ok(None);
        }
    };
    let data = fs::read(&path)?;
    let file = v3::read_user_file(&data);
    for d in &file.diagnostics {
        imp.report
            .skip(Step::Users, path.display().to_string(), d.to_string());
    }
    let index_path = crate::sibling(&path, "IDX");
    match fs::read(&index_path) {
        Ok(index) => {
            let entries = v3::read_user_index(&index);
            for d in v3::check_user_index(&data, &entries) {
                imp.report.warn(
                    Step::Users,
                    index_path.display().to_string(),
                    format!("{d} (the index is rebuilt in the database)"),
                );
            }
        }
        Err(_) => imp.report.warn(
            Step::Users,
            index_path.display().to_string(),
            "no user index; not needed by Imperator",
        ),
    }
    Ok(Some(file))
}

/// A converted user: Maximus record number, report label, and the Imperator user.
type Prepared = (usize, String, User);

/// Converts the records, reporting unnamed records, shared last-read slots, and unknown
/// current areas.
fn prepare(imp: &mut Importer<'_>, file: &v3::UserFile) -> Result<Vec<Prepared>> {
    imp.report.users.read = file.users.len();
    imp.report.users.skipped += file.diagnostics.len();
    let message_areas: Vec<String> = imp
        .system
        .message_areas()
        .iter()
        .map(|a| a.name.to_ascii_uppercase())
        .collect();
    let file_areas: Vec<String> = imp
        .system
        .file_areas()
        .iter()
        .map(|a| a.name.to_ascii_uppercase())
        .collect();

    let mut slots: HashMap<u16, String> = HashMap::new();
    let mut converted = Vec::with_capacity(file.users.len());
    for (record, v3_user) in file.users.iter().enumerate() {
        let item = format!("user #{record} `{}`", v3_user.name);
        if v3_user.name.trim().is_empty() {
            imp.report.users.skipped += 1;
            imp.report.skip(Step::Users, item, "the record has no name");
            continue;
        }
        let mut user = convert(v3_user, imp.now)?;
        if let Some(owner) = slots.get(&v3_user.lastread_ptr) {
            imp.report.warn(
                Step::Users,
                &item,
                format!(
                    "last-read slot {} is also used by `{owner}`; this user's last-read \
                     pointers are not imported",
                    v3_user.lastread_ptr
                ),
            );
            user.lastread_slot = None;
        } else {
            slots.insert(v3_user.lastread_ptr, v3_user.name.clone());
        }
        if !user.msg_area.is_empty() && !message_areas.contains(&user.msg_area.to_ascii_uppercase())
        {
            imp.report.warn(
                Step::Users,
                &item,
                format!("current message area `{}` is not defined", user.msg_area),
            );
        }
        if !user.file_area.is_empty() && !file_areas.contains(&user.file_area.to_ascii_uppercase())
        {
            imp.report.warn(
                Step::Users,
                &item,
                format!("current file area `{}` is not defined", user.file_area),
            );
        }
        converted.push((record, item, user));
    }
    Ok(converted)
}

/// Inserts the users in one transaction. A clashing alias is dropped; a clashing name gets
/// the Maximus record number appended, and the user is skipped if that clashes too.
fn insert(imp: &mut Importer<'_>, converted: Vec<Prepared>, total: usize) -> Result<()> {
    let mut renamed = 0;
    let mut deleted = 0;
    let mut imported = 0;
    let mut by_slot = HashMap::new();
    let mut notes = Vec::new();
    let mut skipped = Vec::new();
    imp.db.write(|tx| {
        for (done, (record, item, mut user)) in converted.into_iter().enumerate() {
            let mut changed = false;
            let id = loop {
                match users::insert(tx, &user) {
                    Ok(id) => break Some(id),
                    Err(StoreError::Conflict {
                        what: "user alias",
                        value,
                    }) => {
                        notes.push((
                            item.clone(),
                            format!("alias `{value}` is already a user's name or alias; dropped"),
                        ));
                        user.alias = None;
                        changed = true;
                    }
                    Err(StoreError::Conflict { value, .. }) if !user.name.contains(" (v3 #") => {
                        let new_name = format!("{} (v3 #{record})", user.name);
                        notes.push((
                            item.clone(),
                            format!("name `{value}` is already taken; imported as `{new_name}`"),
                        ));
                        user.name = new_name;
                        changed = true;
                    }
                    Err(StoreError::Conflict { value, .. }) => {
                        skipped.push((item.clone(), format!("name `{value}` is already taken")));
                        break None;
                    }
                    Err(e) => return Err(e),
                }
            };
            (imp.progress)(crate::Progress::Items {
                name: "users",
                done: done + 1,
                total,
            });
            let Some(id) = id else { continue };
            renamed += usize::from(changed);
            deleted += usize::from(user.is_deleted());
            imported += 1;
            if let Some(slot) = user.lastread_slot {
                by_slot.insert(slot, id);
            }
        }
        Ok(())
    })?;
    imp.report.users.skipped += skipped.len();
    for (item, note) in skipped {
        imp.report.skip(Step::Users, item, note);
    }
    for (item, note) in notes {
        imp.report.warn(Step::Users, item, note);
    }
    imp.report.users.imported = imported;
    imp.report.users.deleted = deleted;
    imp.report.users.renamed = renamed;
    imp.users_by_slot = by_slot;
    Ok(())
}

/// Maps one `_usr` record to an Imperator user (`docs/v3-reference/user-file.md#v4-storage-mapping`).
fn convert(v3_user: &v3::User, now: jiff::civil::DateTime) -> Result<User> {
    let password = match &v3_user.password {
        Password::Md5(digest) => PasswordHash::legacy_md5(*digest),
        Password::Plain(text) => PasswordHash::hash(text)?,
    };
    let mut user = User::new(v3_user.name.trim(), password, now);
    let bits = v3_user.bits;
    let bits2 = v3_user.bits2;
    user.alias = Some(v3_user.alias.clone());
    user.city.clone_from(&v3_user.city);
    user.voice_phone.clone_from(&v3_user.phone);
    user.data_phone.clone_from(&v3_user.data_phone);
    user.password_changed_at = date(v3_user.date_pwd_chg);
    user.priv_level = v3_user.privilege;
    user.keys = v3_user.xkeys;
    user.lastread_slot = Some(v3_user.lastread_ptr);
    user.settings = Settings {
        utf8: None,
        colour_bits: None,
        help_level: v3_user.help,
        video: v3_user.video,
        nulls: v3_user.nulls,
        screen_width: v3_user.width,
        screen_height: v3_user.len,
        language: v3_user.lang,
        default_protocol: v3_user.def_proto,
        archiver: v3_user.compress.checked_sub(1),
    };
    user.flags = Flags {
        hotkeys: bits & v3::bits::HOTKEYS != 0,
        chat_unavailable: bits & v3::bits::NO_CHAT != 0,
        fs_reader: bits & v3::bits::FS_READER != 0,
        nerd: bits & v3::bits::NERD != 0,
        hidden: bits & v3::bits::HIDDEN != 0,
        raw_tabs: bits & v3::bits::RAW_TABS != 0,
        rip: bits & v3::bits::RIP != 0,
        last_logon_failed: bits2 & v3::bits2::BAD_LOGON != 0,
        ibm_chars: bits2 & v3::bits2::IBM_CHARS != 0,
        line_editor: bits2 & v3::bits2::LINE_EDITOR != 0,
        more_prompt: bits2 & v3::bits2::MORE != 0,
        configured: bits2 & v3::bits2::CONFIGURED != 0,
        clear_screen: bits2 & v3::bits2::CLEAR_SCREEN != 0,
        legacy_bits2: bits2 & LEGACY_BITS2,
    };
    user.sex = v3_user.sex;
    user.dob_year = Some(v3_user.dob_year).filter(|&v| v != 0);
    user.dob_month = Some(v3_user.dob_month).filter(|&v| v != 0);
    user.dob_day = Some(v3_user.dob_day).filter(|&v| v != 0);
    user.stats = Stats {
        times_called: u32::from(v3_user.times),
        calls_today: u32::from(v3_user.call),
        minutes_today: u32::from(v3_user.time),
        minutes_added_today: u32::from(v3_user.time_added),
        msgs_posted: v3_user.msgs_posted,
        msgs_read: v3_user.msgs_read,
        netmail_credit: u32::from(v3_user.credit),
        netmail_debit: u32::from(v3_user.debit),
        point_credit: v3_user.point_credit,
        point_debit: v3_user.point_debit,
        kb_uploaded: v3_user.up,
        kb_downloaded: v3_user.down,
        kb_downloaded_today: u32::try_from(v3_user.downtoday).unwrap_or(0),
        files_uploaded: v3_user.nup,
        files_downloaded: v3_user.ndown,
        files_downloaded_today: u32::try_from(v3_user.ndowntoday).unwrap_or(0),
    };
    user.expiry = Expiry {
        priv_level: Some(v3_user.xp_priv).filter(|&v| v != 0),
        date: date(v3_user.xp_date),
        minutes: v3_user.xp_mins,
        flags: v3_user.xp_flag,
    };
    user.first_call_at = date(v3_user.date_1stcall);
    user.last_call_at = date(v3_user.ludate);
    user.new_files_since = date(v3_user.date_newfile);
    user.msg_area.clone_from(&v3_user.msg_area);
    user.file_area.clone_from(&v3_user.file_area);
    user.permanent = v3_user.is_permanent();
    user.deleted_at = v3_user.is_deleted().then_some(now);
    Ok(user)
}

/// A DOS stamp, with zero and invalid values as unknown.
fn date(stamp: DosStamp) -> Option<jiff::civil::DateTime> {
    stamp.to_datetime()
}
