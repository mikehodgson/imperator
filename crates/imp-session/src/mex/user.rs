use imp_mex::{HostCall, Reference, Vm, VmError};
use imp_store::users::User;
use jiff::civil::{Date, DateTime};

use super::{Error, dword, encode, word};

const SIZE: usize = 181;
const NAME: usize = 0;
const CITY: usize = 6;
const ALIAS: usize = 12;
const PHONE: usize = 18;
const HELP: usize = 34;
const VIDEO: usize = 35;
const NULLS: usize = 36;
const HOTKEYS: usize = 37;
const CHAT_UNAVAILABLE: usize = 38;
const FULL_SCREEN_READER: usize = 39;
const RAW_TABS: usize = 42;
const RIP: usize = 44;
const IBM_CHARS: usize = 46;
const LINE_EDITOR: usize = 47;
const MORE_PROMPT: usize = 48;
const CLEAR_SCREEN: usize = 50;
const DATA_PHONE: usize = 53;
const WIDTH: usize = 71;
const HEIGHT: usize = 72;
const SEX: usize = 93;
const DOB: usize = 133;
pub(super) const STRINGS: [usize; 10] =
    [NAME, CITY, ALIAS, PHONE, 26, DATA_PHONE, 100, 120, 126, DOB];

pub(super) fn install(vm: &mut Vm<'_>, user: &User) -> Result<(), VmError> {
    vm.set_global("usr", &scalars(user))?;
    for (offset, text) in strings(user) {
        vm.set_global_string("usr", offset, &text)?;
    }
    Ok(())
}

pub(super) fn export(
    call: &mut HostCall<'_, '_>,
    target: Reference,
    user: &User,
) -> Result<(), VmError> {
    // Release existing strings before overwriting their descriptors.
    for offset in STRINGS {
        call.write_string(target, legacy_offset(offset), b"")?;
    }
    call.write(target, 0, &scalars(user))?;
    for (offset, text) in strings(user) {
        call.write_string(target, legacy_offset(offset), &text)?;
    }
    Ok(())
}

fn strings(user: &User) -> Vec<(usize, Vec<u8>)> {
    [
        (NAME, user.name.clone()),
        (CITY, user.city.clone()),
        (ALIAS, user.alias.clone().unwrap_or_default()),
        (PHONE, user.voice_phone.clone()),
        (26, String::new()),
        (DATA_PHONE, user.data_phone.clone()),
        (100, keys(user.keys)),
        (120, user.msg_area.clone()),
        (126, user.file_area.clone()),
        (DOB, birthdate(user)),
    ]
    .into_iter()
    .map(|(offset, text)| (offset, encode(&text)))
    .collect()
}

fn legacy_offset(offset: usize) -> u32 {
    u32::try_from(offset).unwrap_or_default()
}

pub(super) fn scalars(user: &User) -> [u8; SIZE] {
    let mut packed = [0; SIZE];
    let stats = &user.stats;
    let flags = &user.flags;
    let settings = &user.settings;
    for (offset, value) in [
        (24, user.lastread_slot.unwrap_or_default()),
        (32, legacy_word(stats.times_called)),
        (51, user.priv_level),
        (59, legacy_word(stats.minutes_today)),
        (73, legacy_word(stats.netmail_credit)),
        (75, legacy_word(stats.netmail_debit)),
        (77, user.expiry.priv_level.unwrap_or_default()),
        (163, legacy_word(stats.minutes_added_today)),
        (179, legacy_word(stats.calls_today)),
    ] {
        word(&mut packed, offset, value);
    }
    for (offset, value) in [
        (63, stats.msgs_posted),
        (67, stats.msgs_read),
        (85, user.expiry.minutes),
        (108, stats.kb_uploaded),
        (112, stats.kb_downloaded),
        (116, stats.kb_downloaded_today),
        (151, stats.files_uploaded),
        (155, stats.files_downloaded),
        (159, stats.files_downloaded_today),
        (165, stats.point_credit),
        (169, stats.point_debit),
    ] {
        dword(&mut packed, offset, value);
    }
    for (offset, value) in [
        (HELP, settings.help_level),
        (
            VIDEO,
            if settings.video == 3 {
                1
            } else {
                settings.video
            },
        ),
        (NULLS, settings.nulls),
        (WIDTH, settings.screen_width),
        (HEIGHT, settings.screen_height),
        (SEX, user.sex),
        (106, settings.language),
        (107, settings.default_protocol.cast_unsigned()),
        (132, settings.archiver.unwrap_or_default()),
    ] {
        packed[offset] = value;
    }
    for (offset, flag) in [
        (HOTKEYS, flags.hotkeys),
        (CHAT_UNAVAILABLE, flags.chat_unavailable),
        (FULL_SCREEN_READER, flags.fs_reader),
        (40, flags.nerd),
        (41, flags.hidden),
        (RAW_TABS, flags.raw_tabs),
        (43, true),
        (RIP, flags.rip || settings.video == 3),
        (45, flags.last_logon_failed),
        (IBM_CHARS, flags.ibm_chars),
        (LINE_EDITOR, flags.line_editor),
        (MORE_PROMPT, flags.more_prompt),
        (49, flags.configured),
        (CLEAR_SCREEN, flags.clear_screen),
        (61, user.is_deleted()),
        (62, user.permanent),
        (89, user.expiry.flags & 1 != 0),
        (90, user.expiry.flags & 2 != 0),
        (91, user.expiry.flags & 4 != 0),
        (92, user.expiry.flags & 8 != 0),
    ] {
        packed[offset] = u8::from(flag);
    }
    for (offset, value) in [
        (79, user.expiry.date),
        (94, user.last_call_at),
        (139, user.first_call_at),
        (145, user.password_changed_at),
        (173, user.new_files_since),
    ] {
        packed[offset..offset + 6].copy_from_slice(&stamp(value));
    }
    packed
}

pub(super) fn changes(vm: &Vm<'_>, before: User) -> Result<Option<Patch>, Error> {
    profile_changes(vm.global("usr")?, before, |offset| {
        vm.global_string("usr", offset).map(<[u8]>::to_vec)
    })
}

pub(super) fn referenced_changes(
    call: &HostCall<'_, '_>,
    source: Reference,
    before: User,
) -> Result<Option<Patch>, Error> {
    profile_changes(call.read(source, 0, SIZE)?, before, |offset| {
        call.read_string(source, legacy_offset(offset))
            .map(<[u8]>::to_vec)
    })
}

fn profile_changes(
    bytes: &[u8],
    before: User,
    read_string: impl Fn(usize) -> Result<Vec<u8>, VmError>,
) -> Result<Option<Patch>, Error> {
    let changed_text = |offset, original: &str, max_len, field| {
        let bytes = read_string(offset)?;
        if bytes == encode(original) {
            return Ok(None);
        }
        if bytes.len() > max_len || bytes.iter().any(u8::is_ascii_control) {
            return Err(Error::InvalidField(field));
        }
        Ok(Some(
            super::Charset::Cp437.decode(&bytes, super::ControlMode::Text)?,
        ))
    };
    let mut after = before.clone();
    for (offset, original, target, max, name) in [
        (CITY, &before.city, &mut after.city, 35, "usr.city"),
        (
            PHONE,
            &before.voice_phone,
            &mut after.voice_phone,
            14,
            "usr.phone",
        ),
        (
            DATA_PHONE,
            &before.data_phone,
            &mut after.data_phone,
            18,
            "usr.dataphone",
        ),
    ] {
        if let Some(text) = changed_text(offset, original, max, name)? {
            *target = text;
        }
    }
    if let Some(text) = changed_text(DOB, &birthdate(&before), 10, "usr.dob")? {
        let date = parse_birthdate(&text)?;
        after.dob_year = date.map(|d| d.year().cast_unsigned());
        after.dob_month = date.map(|d| d.month().cast_unsigned());
        after.dob_day = date.map(|d| d.day().cast_unsigned());
    }
    edit_preferences(bytes, &before, &mut after)?;
    Ok((before != after).then_some(Patch { before, after }))
}

fn edit_preferences(bytes: &[u8], before: &User, after: &mut User) -> Result<(), Error> {
    after.sex = changed_byte(bytes[SEX], before.sex, |v| v <= 2, "usr.sex")?;
    let settings = &mut after.settings;
    settings.help_level = changed_byte(
        bytes[HELP],
        before.settings.help_level,
        |v| matches!(v, 0 | 2 | 4 | 6 | 32),
        "usr.help",
    )?;
    settings.nulls = bytes[NULLS];
    settings.screen_width = changed_byte(
        bytes[WIDTH],
        before.settings.screen_width,
        |v| v != 0,
        "usr.width",
    )?;
    settings.screen_height = changed_byte(
        bytes[HEIGHT],
        before.settings.screen_height,
        |v| v != 0,
        "usr.len",
    )?;
    let flags = &mut after.flags;
    let rip = bytes[RIP] != 0;
    let old_video = before.settings.video;
    let old_rip = before.flags.rip || old_video == 3;
    let legacy_video = if old_video == 3 { 1 } else { old_video };
    if bytes[VIDEO] != legacy_video || rip != old_rip {
        let video = changed_byte(bytes[VIDEO], legacy_video, |v| v <= 2, "usr.video")?;
        settings.video = if rip { 3 } else { video };
        flags.rip = rip;
    }
    flags.hotkeys = bytes[HOTKEYS] != 0;
    flags.chat_unavailable = bytes[CHAT_UNAVAILABLE] != 0;
    flags.fs_reader = bytes[FULL_SCREEN_READER] != 0;
    flags.raw_tabs = bytes[RAW_TABS] != 0;
    flags.ibm_chars = bytes[IBM_CHARS] != 0;
    flags.line_editor = bytes[LINE_EDITOR] != 0;
    flags.more_prompt = bytes[MORE_PROMPT] != 0;
    flags.clear_screen = bytes[CLEAR_SCREEN] != 0;
    Ok(())
}

fn changed_byte(
    value: u8,
    original: u8,
    valid: impl FnOnce(u8) -> bool,
    field: &'static str,
) -> Result<u8, Error> {
    if value == original || valid(value) {
        Ok(value)
    } else {
        Err(Error::InvalidField(field))
    }
}

pub(super) struct Patch {
    before: User,
    after: User,
}

impl Patch {
    pub(super) fn apply(self, latest: &mut User) {
        macro_rules! merge_changed {
            ($($($field:ident).+),+ $(,)?) => {
                $(if self.after.$($field).+ != self.before.$($field).+ {
                    latest.$($field).+ = self.after.$($field).+;
                })+
            };
        }
        let dob = |u: &User| (u.dob_year, u.dob_month, u.dob_day);
        if dob(&self.after) != dob(&self.before) {
            (latest.dob_year, latest.dob_month, latest.dob_day) = dob(&self.after);
        }
        merge_changed!(
            city,
            voice_phone,
            data_phone,
            sex,
            settings.help_level,
            settings.nulls,
            settings.screen_width,
            settings.screen_height,
            flags.hotkeys,
            flags.chat_unavailable,
            flags.fs_reader,
            flags.raw_tabs,
            flags.ibm_chars,
            flags.line_editor,
            flags.more_prompt,
            flags.clear_screen,
        );
        if self.after.settings.video != self.before.settings.video
            || self.after.flags.rip != self.before.flags.rip
        {
            latest.settings.video = self.after.settings.video;
            latest.flags.rip = self.after.flags.rip;
        }
    }
}

fn legacy_word(value: u32) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

pub(super) fn keys(bits: u32) -> String {
    b"12345678ABCDEFGHIJKLMNOPQRSTUVWX"
        .iter()
        .enumerate()
        .filter_map(|(bit, &key)| (bits & (1 << bit) != 0).then_some(char::from(key)))
        .collect()
}

fn birthdate(user: &User) -> String {
    format!(
        "{:04}.{:02}.{:02}",
        user.dob_year.unwrap_or_default(),
        user.dob_month.unwrap_or_default(),
        user.dob_day.unwrap_or_default()
    )
}

fn parse_birthdate(value: &str) -> Result<Option<Date>, Error> {
    if matches!(value, "" | "0000.00.00") {
        return Ok(None);
    }
    let invalid = Error::InvalidField("usr.dob");
    let mut fields = value.split('.');
    let (Some(year), Some(month), Some(day), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Err(invalid);
    };
    if year.len() != 4
        || !(1..=2).contains(&month.len())
        || !(1..=2).contains(&day.len())
        || !year
            .bytes()
            .chain(month.bytes())
            .chain(day.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return Err(invalid);
    }
    let year = year.parse().map_err(|_| Error::InvalidField("usr.dob"))?;
    let month = month.parse().map_err(|_| Error::InvalidField("usr.dob"))?;
    let day = day.parse().map_err(|_| Error::InvalidField("usr.dob"))?;
    if year == 0 {
        return Err(invalid);
    }
    Date::new(year, month, day).map(Some).map_err(|_| invalid)
}

pub(super) fn stamp(value: Option<DateTime>) -> [u8; 6] {
    let Some(date) = value.filter(|date| (1980..=2107).contains(&date.year())) else {
        return [0; 6];
    };
    [
        date.day().cast_unsigned(),
        date.month().cast_unsigned(),
        (date.year() - 1980).to_le_bytes()[0],
        date.hour().cast_unsigned(),
        date.minute().cast_unsigned(),
        date.second().cast_unsigned() / 2,
    ]
}
