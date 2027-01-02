use anyhow::Result;
use imp_display::language::{Param, StringId};
use imp_store::{
    Error, messages,
    password::PasswordHash,
    security::{self, AuditEntry},
    users::{self, User},
};
use jiff::{ZonedDateTime, civil::Date};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{
    application::new_password,
    login::{Login, LoginIo, normalize_name},
};

use super::{
    Session,
    change::{ask, rejected, saved},
};

enum Edit {
    Delete,
    Undelete,
    Password(PasswordHash),
    Field(String, String),
}

impl Session<'_> {
    pub(super) async fn edit_user<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        actor: &mut User,
        from_message: bool,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let displays = &login.displays;
        let Some(level) = self.system.sysop_level else {
            return rejected(displays, io, "sysop access is required").await;
        };
        let actor_id = actor.id;
        let Some(operator) = login
            .database
            .read_async(move |db| users::get(db, actor_id))
            .await?
            .filter(|user| authorized(user, level))
        else {
            tracing::warn!(actor = actor_id, "user editor denied");
            return rejected(displays, io, "sysop access is required").await;
        };
        let Some(target) = self.select_user(login, io, &operator, from_message).await? else {
            return Ok(());
        };
        if target.priv_level > operator.priv_level {
            return rejected(displays, io, "account has higher privilege").await;
        }
        let name: String = target.name.chars().filter(|c| !c.is_control()).collect();
        io.prompt(
            displays,
            StringId::UserEditorAccount,
            &[
                Param::Text(&target.id.to_string()),
                Param::Text(&name),
                Param::Text(&target.priv_level.to_string()),
                Param::Text(if target.is_deleted() { "yes" } else { "no" }),
            ],
            b"\r\nAccount #%s: %s (privilege %s, deleted: %s)\r\n",
        )
        .await?;
        let field = ask(displays, io, "Field [profile/terminal/flags/stats/expiry for names; delete/undelete/password; Enter exits]").await?.to_ascii_lowercase();
        if field.is_empty() {
            return Ok(());
        }
        if let Some(fields) = fields(&field) {
            io.prompt(
                displays,
                StringId::SettingPrompt,
                &[Param::Text(fields)],
                b"%s\r\n",
            )
            .await?;
            return Ok(());
        }
        let edit = match field.as_str() {
            "delete" | "undelete" => {
                let confirm = ask(displays, io, "Confirm account change [y/N]").await?;
                if !confirm.eq_ignore_ascii_case("y") {
                    return Ok(());
                }
                if field == "delete" {
                    Edit::Delete
                } else {
                    Edit::Undelete
                }
            }
            "password" => Edit::Password(new_password(displays, io).await?),
            _ => {
                let input = ask(
                    displays,
                    io,
                    "New value (use 1/0 for flags; - clears optional fields)",
                )
                .await?;
                let value = if matches!(field.as_str(), "name" | "alias") {
                    let value = if field == "alias" && input == "-" {
                        String::new()
                    } else {
                        normalize_name(&input)
                    };
                    if !(field == "alias" && value.is_empty() || login.allows_name(&value)) {
                        return rejected(displays, io, "invalid name or alias").await;
                    }
                    value
                } else {
                    input
                };
                Edit::Field(field, value)
            }
        };
        match update(login, actor.id, target.id, level, edit).await {
            Ok(updated) => {
                if actor.id == updated.id {
                    *actor = updated;
                    io.apply_terminal(actor).await?;
                }
                saved(displays, io).await
            }
            Err(Error::Invalid { reason, .. }) => rejected(displays, io, &reason).await,
            Err(Error::Conflict { .. }) => {
                rejected(displays, io, "name or alias is already in use").await
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn select_user<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        actor: &User,
        from_message: bool,
    ) -> Result<Option<User>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let displays = &login.displays;
        let found = if from_message {
            let Some(area) = self.accessible_area(actor) else {
                rejected(displays, io, "message area is unavailable").await?;
                return Ok(None);
            };
            let tag = area.name.clone();
            let uid = self.reader.current(&tag);
            let number = if uid.is_none() {
                let Some(number) = Self::input_number(displays, io).await? else {
                    return Ok(None);
                };
                Some(number)
            } else {
                None
            };
            login
                .database
                .read_async(move |db| {
                    let Some(area) = messages::area_by_tag(db, &tag)? else {
                        return Ok(None);
                    };
                    let message = if let Some(uid) = uid {
                        messages::by_uid(db, area.id, uid)?
                    } else if let Some(number) = number {
                        messages::by_number(db, area.id, number)?
                    } else {
                        None
                    };
                    let Some(message) = message else {
                        return Ok(None);
                    };
                    match message.data.author_id {
                        Some(author) => users::get(db, author),
                        None => users::find_by_login(db, &message.data.from_name),
                    }
                })
                .await?
        } else {
            let lookup = ask(displays, io, "User name, alias, or #number (Enter exits)").await?;
            if lookup.is_empty() {
                return Ok(None);
            }
            login
                .database
                .read_async(move |db| {
                    if let Some(number) = lookup
                        .strip_prefix('#')
                        .and_then(|value| value.parse().ok())
                    {
                        users::get(db, number)
                    } else if let Some(user) = users::find_by_login(db, &lookup)? {
                        Ok(Some(user))
                    } else if let Ok(number) = lookup.parse() {
                        users::get(db, number)
                    } else {
                        Ok(None)
                    }
                })
                .await?
        };
        if found.is_none() {
            let reason = if from_message {
                "no local account for that message author"
            } else {
                "account not found"
            };
            rejected(displays, io, reason).await?;
        }
        Ok(found)
    }
}

async fn update(
    login: &Login,
    actor: i64,
    target: i64,
    sysop: u16,
    edit: Edit,
) -> imp_store::Result<User> {
    login
        .database
        .write_async(move |db| {
            let operator = users::get(db, actor)?
                .filter(|user| authorized(user, sysop))
                .ok_or_else(|| invalid("sysop access is required"))?;
            let mut user = users::get(db, target)?.ok_or(Error::NotFound("BBS account"))?;
            if user.priv_level > operator.priv_level {
                return Err(invalid("account has higher privilege"));
            }
            let now = ZonedDateTime::now().datetime();
            let (action, detail) = match edit {
                Edit::Delete if actor == target => {
                    return Err(invalid("cannot delete your own account"));
                }
                Edit::Delete => {
                    user.deleted_at = Some(now);
                    ("user.delete", String::new())
                }
                Edit::Undelete => {
                    user.deleted_at = None;
                    ("user.undelete", String::new())
                }
                Edit::Password(password) => {
                    user.password = password;
                    user.password_changed_at = Some(now);
                    ("user.password_reset", String::new())
                }
                Edit::Field(field, value) => {
                    if field == "privilege"
                        && (actor == target || parse::<u16>(&value)? > operator.priv_level)
                    {
                        return Err(invalid(
                            "cannot change your own privilege or grant a higher level",
                        ));
                    }
                    if field == "expiry_privilege"
                        && optional::<u16>(&value)?.is_some_and(|level| level > operator.priv_level)
                    {
                        return Err(invalid("cannot grant a higher level through expiry"));
                    }
                    apply_field(&mut user, &field, &value)?;
                    ("user.edit", field)
                }
            };
            users::update(db, &user)?;
            security::audit(
                db,
                &AuditEntry {
                    at: now,
                    actor: operator.name,
                    target: format!("#{target}"),
                    action: action.to_owned(),
                    detail,
                },
            )?;
            Ok(user)
        })
        .await
}

fn authorized(user: &User, sysop: u16) -> bool {
    !user.is_deleted() && user.priv_level >= sysop
}

fn invalid(reason: &str) -> Error {
    Error::Invalid {
        field: "user edit",
        reason: reason.to_owned(),
    }
}

fn parse<T: std::str::FromStr>(value: &str) -> imp_store::Result<T> {
    value.parse().map_err(|_| invalid("invalid field value"))
}

fn optional<T: std::str::FromStr>(value: &str) -> imp_store::Result<Option<T>> {
    if value == "-" {
        Ok(None)
    } else {
        parse(value).map(Some)
    }
}

fn flag(value: &str) -> imp_store::Result<bool> {
    match value {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(invalid("expected 1 or 0")),
    }
}

fn limited(value: &str, range: std::ops::RangeInclusive<u8>) -> imp_store::Result<u8> {
    let n = parse(value)?;
    if range.contains(&n) {
        Ok(n)
    } else {
        Err(invalid("number is out of range"))
    }
}

fn fields(group: &str) -> Option<&'static str> {
    Some(match group {
        "profile" => {
            "name alias city voice_phone data_phone privilege keys lastread_slot sex birth_date first_call last_call new_files_since msg_area file_area permanent"
        }
        "terminal" => {
            "help_level video nulls screen_width screen_height language default_protocol archiver utf8 colour_bits"
        }
        "flags" => {
            "hotkeys chat_unavailable fs_reader nerd hidden raw_tabs rip last_logon_failed ibm_chars line_editor more_prompt configured clear_screen legacy_bits2"
        }
        "stats" => {
            "times_called calls_today minutes_today minutes_added_today msgs_posted msgs_read netmail_credit netmail_debit point_credit point_debit kb_uploaded kb_downloaded kb_downloaded_today files_uploaded files_downloaded files_downloaded_today"
        }
        "expiry" => "expiry_privilege expiry_date expiry_minutes expiry_flags",
        _ => return None,
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "the field map keeps editor coverage explicit"
)]
fn apply_field(user: &mut User, field: &str, value: &str) -> imp_store::Result<()> {
    if value.chars().any(char::is_control) {
        return Err(invalid("control characters are not accepted"));
    }
    let settings = &mut user.settings;
    let flags = &mut user.flags;
    let stats = &mut user.stats;
    let expiry = &mut user.expiry;
    match field {
        "name" => value.clone_into(&mut user.name),
        "alias" => user.alias = (!value.is_empty()).then(|| value.to_owned()),
        "city" => value.clone_into(&mut user.city),
        "voice_phone" => value.clone_into(&mut user.voice_phone),
        "data_phone" => value.clone_into(&mut user.data_phone),
        "privilege" => user.priv_level = parse(value)?,
        "keys" => user.keys = parse(value)?,
        "lastread_slot" => user.lastread_slot = optional(value)?,
        "sex" => user.sex = limited(value, 0..=2)?,
        "birth_date" => {
            let date = optional::<Date>(value)?;
            user.dob_year = date
                .map(|date| u16::try_from(date.year()))
                .transpose()
                .map_err(|_| invalid("invalid birth year"))?;
            user.dob_month = date.map(|date| date.month().unsigned_abs());
            user.dob_day = date.map(|date| date.day().unsigned_abs());
        }
        "first_call" => user.first_call_at = optional(value)?,
        "last_call" => user.last_call_at = optional(value)?,
        "new_files_since" => user.new_files_since = optional(value)?,
        "msg_area" => value.clone_into(&mut user.msg_area),
        "file_area" => value.clone_into(&mut user.file_area),
        "permanent" => user.permanent = flag(value)?,
        "help_level" => {
            settings.help_level = match value {
                "2" => 2,
                "4" => 4,
                "6" => 6,
                _ => return Err(invalid("help level must be 2, 4, or 6")),
            };
        }
        "video" => settings.video = limited(value, 0..=3)?,
        "nulls" => settings.nulls = limited(value, 0..=200)?,
        "screen_width" => settings.screen_width = limited(value, 20..=132)?,
        "screen_height" => settings.screen_height = limited(value, 8..=200)?,
        "language" => settings.language = parse(value)?,
        "default_protocol" => settings.default_protocol = parse(value)?,
        "archiver" => settings.archiver = Some(parse(value)?),
        "utf8" => {
            settings.utf8 = if value == "-" {
                None
            } else {
                Some(flag(value)?)
            }
        }
        "colour_bits" => {
            settings.colour_bits = match value {
                "-" => None,
                "4" => Some(4),
                "8" => Some(8),
                "24" => Some(24),
                _ => return Err(invalid("colour bits must be 4, 8, or 24")),
            }
        }
        "hotkeys" => flags.hotkeys = flag(value)?,
        "chat_unavailable" => flags.chat_unavailable = flag(value)?,
        "fs_reader" => flags.fs_reader = flag(value)?,
        "nerd" => flags.nerd = flag(value)?,
        "hidden" => flags.hidden = flag(value)?,
        "raw_tabs" => flags.raw_tabs = flag(value)?,
        "rip" => flags.rip = flag(value)?,
        "last_logon_failed" => flags.last_logon_failed = flag(value)?,
        "ibm_chars" => flags.ibm_chars = flag(value)?,
        "line_editor" => flags.line_editor = flag(value)?,
        "more_prompt" => flags.more_prompt = flag(value)?,
        "configured" => flags.configured = flag(value)?,
        "clear_screen" => flags.clear_screen = flag(value)?,
        "legacy_bits2" => flags.legacy_bits2 = parse(value)?,
        "times_called" => stats.times_called = parse(value)?,
        "calls_today" => stats.calls_today = parse(value)?,
        "minutes_today" => stats.minutes_today = parse(value)?,
        "minutes_added_today" => stats.minutes_added_today = parse(value)?,
        "msgs_posted" => stats.msgs_posted = parse(value)?,
        "msgs_read" => stats.msgs_read = parse(value)?,
        "netmail_credit" => stats.netmail_credit = parse(value)?,
        "netmail_debit" => stats.netmail_debit = parse(value)?,
        "point_credit" => stats.point_credit = parse(value)?,
        "point_debit" => stats.point_debit = parse(value)?,
        "kb_uploaded" => stats.kb_uploaded = parse(value)?,
        "kb_downloaded" => stats.kb_downloaded = parse(value)?,
        "kb_downloaded_today" => stats.kb_downloaded_today = parse(value)?,
        "files_uploaded" => stats.files_uploaded = parse(value)?,
        "files_downloaded" => stats.files_downloaded = parse(value)?,
        "files_downloaded_today" => stats.files_downloaded_today = parse(value)?,
        "expiry_privilege" => expiry.priv_level = optional(value)?,
        "expiry_date" => expiry.date = optional(value)?,
        "expiry_minutes" => expiry.minutes = parse(value)?,
        "expiry_flags" => expiry.flags = limited(value, 0..=15)?,
        _ => {
            return Err(invalid(
                "unknown field; enter a field group to list its names",
            ));
        }
    }
    Ok(())
}
