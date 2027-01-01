//! Synchronous, authorized database services for the Maximus MEX ABI.

use std::collections::BTreeMap;

use imp_config::{
    AccessClass, FileArea, FileAreaFlag, MessageArea, MessageBaseFormat, MessageStyleFlag,
};
use imp_core::{
    access::{AccessContext, AccessEvaluator},
    charset::{Charset, ControlMode},
};
use imp_mex::{HostCall, Intrinsics, Reference, VmError};
use imp_store::{
    Database,
    files::{self, FileFlags, Located},
    password::PasswordHash,
    users::{self, ListOptions, User, UserId},
};

use super::{MessageState, arguments::Arguments, encode, user};

/// Trusted configuration captured before entering the blocking VM worker.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// Ordered, already-authorized areas, including parent and barricade checks.
    pub message_areas: Vec<MessageArea>,
    /// Ordered, already-authorized areas, including parent and barricade checks.
    pub file_areas: Vec<FileArea>,
    /// Access classes, in ascending privilege order.
    pub classes: Vec<AccessClass>,
    /// The configured ACS evaluator.
    pub access: AccessEvaluator,
    /// Explicit capability for user administration; never inferred from script data.
    pub administer_users: bool,
    /// Initial message area name, used for relative selection.
    pub current_message_area: Option<String>,
    /// Initial file area name, used for relative selection.
    pub current_file_area: Option<String>,
    /// Whether message positions use stable UIDs rather than message numbers.
    pub stable_message_ids: bool,
    /// Indexed language filenames.
    pub languages: BTreeMap<u8, String>,
    /// Maximus PRM string numbers mapped to configuration text.
    pub config_strings: BTreeMap<u16, String>,
    /// String numbers from the active language.
    pub language_strings: BTreeMap<u16, String>,
    /// Named language heaps and their string numbers.
    pub language_heaps: BTreeMap<String, BTreeMap<u16, String>>,
}

/// User, area, class, download-queue and language imports.
///
/// Construct and invoke this host on the synchronous VM worker, not a Tokio
/// executor thread. Area authorization must already have been performed by
/// the caller; an empty supplied area list exposes no areas.
pub struct Services {
    database: Database,
    caller: UserId,
    settings: Settings,
    users: Option<(Vec<UserId>, usize)>,
    message_cursor: Option<usize>,
    file_cursor: Option<usize>,
    queue_flags: BTreeMap<i64, u16>,
    /// Successfully selected message area for runtime/global synchronization.
    pub selected_message_area: Option<MessageArea>,
    /// Successfully selected file area for runtime/global synchronization.
    pub selected_file_area: Option<FileArea>,
    /// Message bounds and position after a successful message-area selection.
    pub messages: MessageState,
}

impl Services {
    /// Creates an invocation-local host without opening any additional resources.
    pub fn new(database: Database, caller: UserId, settings: Settings) -> Self {
        Self {
            database,
            caller,
            settings,
            users: None,
            message_cursor: None,
            file_cursor: None,
            queue_flags: BTreeMap::new(),
            selected_message_area: None,
            selected_file_area: None,
            messages: MessageState::default(),
        }
    }

    /// Reloads the caller's persisted selections after a normal menu command.
    ///
    /// Only areas in the supplied, already-authorized lists can be installed.
    ///
    /// # Errors
    ///
    /// Returns host errors on database faults and VM errors for invalid globals.
    pub fn refresh_selection(&mut self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let caller = self.caller()?;
        for (message, name) in [(true, caller.msg_area), (false, caller.file_area)] {
            if name.is_empty() {
                if message {
                    self.selected_message_area = None;
                    self.messages = MessageState::default();
                } else {
                    self.selected_file_area = None;
                }
                self.sync_selection(call, message)?;
            } else {
                self.select_named(call, &name, message)?;
            }
        }
        Ok(())
    }

    /// Handles a service import, returning false without consuming arguments
    /// when the name belongs to another host.
    ///
    /// # Errors
    ///
    /// Returns VM errors for malformed arguments/references and `VmError::Host`
    /// for database faults. Expected lookup/authorization failures return the
    /// legacy false/empty value and emit a tracing warning.
    pub fn dispatch(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
        match name {
            "msg_area" | "file_area" => {
                return Err(VmError::Host(format!(
                    "{name} requires the composite host's interactive area selector"
                )));
            }
            "userfindopen" => self.user_open(call)?,
            "userfindnext" | "userfindprev" => self.user_move(call, name == "userfindnext")?,
            "userfindclose" => {
                self.users = None;
                call.return_word(0);
            }
            "userfindseek" => self.user_seek(call)?,
            "userfilesize" => call.return_dword(
                self.database
                    .read(|conn| users::count(conn, true))
                    .map_err(host_error)?,
            ),
            "userupdate" => self.user_update(call)?,
            "usercreate" => self.user_create(call)?,
            "userremove" => self.user_remove(call)?,
            "privok" => {
                let expression = text(call)?;
                let caller = self.caller()?;
                call.return_word(u16::from(self.allowed(&expression, &caller)));
            }
            "class_info" => self.class_info(call)?,
            "class_abbrev" | "class_name" | "class_loginfile" => {
                let level = call.word()?;
                let value = self.class(level).map(|(_, class)| match name {
                    "class_abbrev" => class.name.as_str(),
                    "class_name" => class.description.as_str(),
                    _ => class.login_file.as_deref().unwrap_or(""),
                });
                return_text(call, value)?;
            }
            "class_to_priv" => {
                let name = text(call)?;
                let level = self.settings.access.resolve_level(&name).map_or_else(
                    |error| {
                        tracing::warn!(%error, "invalid MEX class lookup");
                        u16::MAX
                    },
                    |level| self.class(level).map_or(u16::MAX, |(_, class)| class.level),
                );
                call.return_word(level);
            }
            "tag_queue_file" => self.queue(call)?,
            "tag_dequeue_file" => self.dequeue(call)?,
            "tag_queue_size" => call.return_word(word_len(self.queued_files()?.len())),
            "tag_get_name" => self.queue_name(call)?,
            "language_num_to_name" => {
                let index = call.byte()?;
                let map = &self.settings.languages;
                let value = map.get(&index).or_else(|| {
                    tracing::warn!(name, index, "invalid MEX configured name index");
                    map.get(&0)
                });
                return_text(call, value.map(String::as_str))?;
            }
            "prm_string" | "lstr" => {
                let index = call.word()?;
                let map = if name == "prm_string" {
                    &self.settings.config_strings
                } else {
                    &self.settings.language_strings
                };
                return_text(call, map.get(&index).map(String::as_str))?;
            }
            "hstr" => {
                let heap = text(call)?;
                let index = call.word()?;
                let value = self
                    .settings
                    .language_heaps
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(&heap))
                    .and_then(|(_, strings)| strings.get(&index));
                return_text(call, value.map(String::as_str))?;
            }
            _ => {
                if let Some(operation) = name.strip_prefix("msgarea") {
                    return self.area_dispatch(operation, call, true);
                }
                if let Some(operation) = name.strip_prefix("filearea") {
                    return self.area_dispatch(operation, call, false);
                }
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn caller(&self) -> Result<User, VmError> {
        self.database
            .read(|conn| users::get_active(conn, self.caller))
            .map_err(host_error)
    }

    fn user_seek(&self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let index = call.dword()?;
        let target = call.reference()?;
        let found = self
            .database
            .read(|conn| {
                users::list(
                    conn,
                    ListOptions {
                        offset: index,
                        limit: Some(1),
                        ..all_users()
                    },
                )
            })
            .map_err(host_error)?
            .pop();
        return_user(call, target, found.as_ref())
    }

    fn allowed(&self, expression: &str, caller: &User) -> bool {
        self.settings
            .access
            .evaluate(
                expression,
                &AccessContext {
                    privilege: caller.priv_level,
                    real_privilege: caller.priv_level,
                    keys: caller.keys,
                    name: caller.name.clone(),
                    alias: caller.alias.clone().unwrap_or_default(),
                },
            )
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "invalid MEX access expression");
                false
            })
    }

    fn user_open(&mut self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let name = text(call)?;
        let alias = text(call)?;
        let target = call.reference()?;
        self.users = None;
        if !valid_filter(&name) || !valid_filter(&alias) {
            return failure(call, "invalid user search");
        }
        let found = self
            .database
            .read(|conn| users::list(conn, all_users()))
            .map_err(host_error)?
            .into_iter()
            .filter(|u| matches_user(u, &name, &alias))
            .collect::<Vec<_>>();
        return_user(call, target, found.first())?;
        if !found.is_empty() {
            self.users = Some((found.iter().map(|u| u.id).collect(), 0));
        }
        Ok(())
    }

    fn user_move(&mut self, call: &mut HostCall<'_, '_>, forward: bool) -> Result<(), VmError> {
        let target = call.reference()?;
        let Some((ids, position)) = &mut self.users else {
            return failure(call, "user search is not open");
        };
        let next = if forward {
            position.checked_add(1)
        } else {
            position.checked_sub(1)
        };
        let id = next.and_then(|index| ids.get(index).copied());
        let found = match id {
            Some(id) => self
                .database
                .read(|conn| users::get(conn, id))
                .map_err(host_error)?,
            None => None,
        };
        if let Some(index) = next.filter(|_| found.is_some()) {
            *position = index;
        }
        return_user(call, target, found.as_ref())
    }

    fn user_update(&self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let source = call.reference()?;
        let name = text(call)?;
        let alias = text(call)?;
        if (!valid_filter(&name) || !valid_filter(&alias)) || (name.is_empty() && alias.is_empty())
        {
            return failure(call, "invalid user update lookup");
        }
        self.caller()?;
        let before = self
            .database
            .read(|conn| users::list(conn, all_users()))
            .map_err(host_error)?
            .into_iter()
            .find(|u| matches_user(u, &name, &alias));
        let Some(before) = before
            .filter(|u| !u.is_deleted() && (u.id == self.caller || self.settings.administer_users))
        else {
            return failure(call, "unauthorized or missing user update");
        };
        let Some(edit) = read_user_edit(call, source, &before, self.settings.administer_users)?
        else {
            return failure(call, "invalid or protected user edit");
        };
        let result = self.database.write(|tx| {
            users::get_active(tx, self.caller)?;
            let mut latest = users::get_active(tx, before.id)?;
            edit.apply(&mut latest);
            users::update(tx, &latest)
        });
        return_store(call, result)
    }

    fn user_create(&self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let source = call.reference()?;
        if !self.settings.administer_users {
            return failure(call, "user creation requires administrative authorization");
        }
        self.caller()?;
        let name = decode(call.read_string(source, 0)?)?;
        if !valid_name(&name) {
            return failure(call, "invalid new user name");
        }
        // A random salted PHC string is an unknown enrollment password. Neither
        // this secret nor its hash is returned to the script.
        let secret = PasswordHash::hash("").map_err(host_error)?;
        let password = PasswordHash::hash(&secret.to_stored()).map_err(host_error)?;
        let now = now();
        let mut before = User::new(name, password, now);
        before.password_changed_at = None;
        let Some(edit) = read_user_edit(call, source, &before, true)? else {
            return failure(call, "invalid new user profile");
        };
        let mut created = before;
        edit.apply(&mut created);
        created.password_changed_at = Some(now);
        let result = self.database.write(|tx| {
            users::get_active(tx, self.caller)?;
            let max = users::list(tx, all_users())?
                .iter()
                .filter_map(|u| u.lastread_slot)
                .max();
            created.lastread_slot = match max {
                None => Some(0),
                Some(slot) => {
                    Some(
                        slot.checked_add(1)
                            .ok_or_else(|| imp_store::Error::Invalid {
                                field: "lastread slot",
                                reason: "all legacy slots are allocated".into(),
                            })?,
                    )
                }
            };
            users::insert(tx, &created).map(|_| ())
        });
        return_store(call, result)
    }

    fn user_remove(&self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let source = call.reference()?;
        let name = decode(call.read_string(source, 0)?)?;
        let alias = decode(call.read_string(source, 12)?)?;
        if !self.settings.administer_users || !valid_name(&name) || !valid_filter(&alias) {
            return failure(call, "unauthorized or invalid user removal");
        }
        let result = self
            .database
            .write(|tx| {
                users::get_active(tx, self.caller)?;
                let Some(user) = users::find_by_name(tx, &name)?.filter(|u| {
                    u.id != self.caller && !u.is_deleted() && matches_user(u, &name, &alias)
                }) else {
                    return Ok(false);
                };
                users::soft_delete(tx, user.id, now())?;
                Ok(true)
            })
            .map_err(host_error)?;
        if !result {
            return failure(call, "missing user or attempted self-removal");
        }
        call.return_word(1);
        Ok(())
    }

    fn class(&self, level: u16) -> Option<(usize, &AccessClass)> {
        self.settings
            .classes
            .iter()
            .enumerate()
            .filter(|(_, c)| c.level <= level)
            .max_by_key(|(_, c)| c.level)
            .or_else(|| self.settings.classes.first().map(|c| (0, c)))
    }

    fn class_info(&self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let level = call.word()?;
        let query = call.word()?;
        if query == u16::MAX {
            call.return_dword(u32::from(word_len(self.settings.classes.len())));
            return Ok(());
        }
        let class = if query & 0x8000 != 0 {
            self.settings
                .classes
                .get(usize::from(level))
                .map(|c| (usize::from(level), c))
        } else {
            self.class(level)
        };
        let Some((index, c)) = class else {
            tracing::warn!(level, query, "missing MEX class");
            call.return_dword(0);
            return Ok(());
        };
        let value = match query & 0x7fff {
            0 => u32::from(c.daily_time_minutes),
            1 => u32::from(c.call_time_minutes),
            2 => c.file_limit_kilobytes,
            3 => u32::from(c.file_ratio),
            4 => c.minimum_logon_baud,
            5 => c.minimum_transfer_baud,
            6 => u32::from(c.calls_per_day.unwrap_or(u16::MAX)),
            7 => u32::from(c.free_ratio_kilobytes),
            8 => u32::from(c.upload_reward_percent),
            9 => c.access_flags.bits(),
            10 => c.mail_flags.bits(),
            11 => c.user_flags,
            12 => u32::from(c.level),
            13 => u32::from(c.key),
            14 => u32::from(word_len(index)),
            15 => u32::from(c.old_privilege.unwrap_or(-1).cast_unsigned()),
            _ => {
                tracing::warn!(query, "invalid MEX class query");
                0
            }
        };
        call.return_dword(value);
        Ok(())
    }

    fn areas(&self, message: bool, caller: &User) -> Vec<AreaRecord<'_>> {
        if message {
            self.settings
                .message_areas
                .iter()
                .filter(|a| {
                    !a.style.flags.contains(&MessageStyleFlag::Hidden)
                        && self.allowed(a.access.as_deref().unwrap_or(""), caller)
                })
                .map(AreaRecord::Message)
                .collect()
        } else {
            self.settings
                .file_areas
                .iter()
                .filter(|a| {
                    !a.kind.flags.contains(&FileAreaFlag::Hidden)
                        && self.allowed(a.access.as_deref().unwrap_or(""), caller)
                })
                .map(AreaRecord::File)
                .collect()
        }
    }

    fn area_dispatch(
        &mut self,
        operation: &str,
        call: &mut HostCall<'_, '_>,
        message: bool,
    ) -> Result<bool, VmError> {
        if !matches!(
            operation,
            "findfirst" | "findnext" | "findprev" | "findclose" | "select"
        ) {
            return Ok(false);
        }
        if operation == "findclose" {
            *self.cursor(message) = None;
            call.return_word(0);
            return Ok(true);
        }
        if operation == "select" {
            self.select(call, message)?;
            return Ok(true);
        }
        let target = call.reference()?;
        let previous = *self.cursor(message);
        let first = if operation == "findfirst" {
            *self.cursor(message) = None;
            let name = text(call)?;
            let flags = call.word()?;
            if flags & !1 != 0 || !valid_filter(&name) {
                failure(call, "invalid area search")?;
                return Ok(true);
            }
            Some(name)
        } else {
            None
        };
        let caller = self.caller()?;
        let areas = self.areas(message, &caller);
        let index = if let Some(name) = first {
            areas
                .iter()
                .position(|a| name.is_empty() || a.name().eq_ignore_ascii_case(&name))
        } else if operation == "findnext" {
            previous.and_then(|i| i.checked_add(1))
        } else {
            previous.and_then(|i| i.checked_sub(1))
        };
        let found = index.and_then(|i| areas.get(i));
        if let Some(area) = found {
            area.export(call, target)?;
            call.return_word(1);
        } else {
            failure(call, "area search exhausted or name not accessible")?;
        }
        let next = index.filter(|_| found.is_some());
        *self.cursor(message) = next;
        Ok(true)
    }

    fn cursor(&mut self, message: bool) -> &mut Option<usize> {
        if message {
            &mut self.message_cursor
        } else {
            &mut self.file_cursor
        }
    }

    fn select(&mut self, call: &mut HostCall<'_, '_>, message: bool) -> Result<(), VmError> {
        let name = text(call)?;
        self.select_named(call, &name, message)
    }

    fn select_named(
        &mut self,
        call: &mut HostCall<'_, '_>,
        name: &str,
        message: bool,
    ) -> Result<(), VmError> {
        *self.cursor(message) = None;
        if !valid_name(name) {
            return failure(call, "invalid area selection name");
        }
        let caller = self.caller()?;
        let areas = self.areas(message, &caller);
        let current = if message {
            self.selected_message_area
                .as_ref()
                .map(|a| a.name.as_str())
                .or(self.settings.current_message_area.as_deref())
        } else {
            self.selected_file_area
                .as_ref()
                .map(|a| a.name.as_str())
                .or(self.settings.current_file_area.as_deref())
        };
        let relative = current
            .and_then(|s| s.rsplit_once('.'))
            .map(|(prefix, _)| format!("{prefix}.{name}"));
        let found = areas
            .iter()
            .find(|a| a.name().eq_ignore_ascii_case(name))
            .or_else(|| {
                relative
                    .as_ref()
                    .and_then(|s| areas.iter().find(|a| a.name().eq_ignore_ascii_case(s)))
            });
        match found {
            Some(AreaRecord::Message(area)) => {
                let state = self
                    .database
                    .read(|conn| {
                        let Some(stored) = imp_store::messages::area_by_tag(conn, &area.name)?
                        else {
                            return Ok(None);
                        };
                        let count = imp_store::messages::count(conn, stored.id)?;
                        let highest = imp_store::messages::highest_number(conn, stored.id)?;
                        let high = if self.settings.stable_message_ids {
                            imp_store::messages::by_number(conn, stored.id, highest)?
                                .map_or(0, |m| m.uid)
                        } else {
                            highest
                        };
                        let last = imp_store::messages::last_read(conn, self.caller, stored.id)?;
                        let position = imp_store::messages::at_or_before_uid(
                            conn,
                            stored.id,
                            last.last_read_uid,
                        )?;
                        Ok(Some(MessageState {
                            current: position.map_or(0, |m| {
                                if self.settings.stable_message_ids {
                                    m.uid
                                } else {
                                    m.number
                                }
                            }),
                            high,
                            count,
                            forward: true,
                        }))
                    })
                    .map_err(host_error)?;
                let Some(state) = state else {
                    return failure(call, "message area not in database");
                };
                let selected = (*area).clone();
                self.messages = state;
                self.selected_message_area = Some(selected);
            }
            Some(AreaRecord::File(area)) => {
                let exists = self
                    .database
                    .read(|conn| files::area_by_tag(conn, &area.name))
                    .map_err(host_error)?
                    .is_some();
                if !exists {
                    return failure(call, "file area not in database");
                }
                self.selected_file_area = Some((*area).clone());
            }
            None => return failure(call, "area selection denied or not found"),
        }
        self.sync_selection(call, message)?;
        call.return_word(1);
        Ok(())
    }

    fn sync_selection(&self, call: &mut HostCall<'_, '_>, message: bool) -> Result<(), VmError> {
        let (global, size, area, field) = if message {
            (
                "marea",
                42,
                self.selected_message_area.as_ref().map(AreaRecord::Message),
                120,
            )
        } else {
            (
                "farea",
                40,
                self.selected_file_area.as_ref().map(AreaRecord::File),
                126,
            )
        };
        if let Some(target) = call.global_reference(global, size)? {
            if let Some(area) = &area {
                area.export(call, target)?;
            } else {
                for offset in (0..36).step_by(6) {
                    call.write_string(target, offset, b"")?;
                }
                call.write(target, 36, &[0; 6][..size - 36])?;
            }
        }
        if let Some(target) = call.global_reference("usr", 181)? {
            call.write_string(
                target,
                field,
                &encode(area.as_ref().map_or("", AreaRecord::name)),
            )?;
        }
        if message && let Some(target) = call.global_reference("msg", 14)? {
            for (offset, value) in [
                (0, self.messages.current),
                (4, self.messages.high),
                (8, self.messages.count),
            ] {
                call.write(target, offset, &value.to_le_bytes())?;
            }
            call.write(target, 12, &u16::from(self.messages.forward).to_le_bytes())?;
        }
        Ok(())
    }

    fn file_allowed(&self, located: &Located, caller: &User) -> bool {
        let Some(file) = located.entry.data.as_file() else {
            return false;
        };
        self.areas(false, caller)
            .iter()
            .any(|a| a.name().eq_ignore_ascii_case(&located.area_tag))
            && !file.flags.contains(FileFlags::OFFLINE)
            && !file.flags.contains(FileFlags::DELETED)
            && file.password.as_deref().is_none_or(str::is_empty)
            && self.allowed(file.access.as_deref().unwrap_or(""), caller)
    }

    /// Reads the persistent queue, filtered to files still authorized for this caller.
    ///
    /// # Errors
    ///
    /// Returns `VmError::Host` on a database fault.
    pub fn queued_files(&self) -> Result<Vec<Located>, VmError> {
        let caller = self.caller()?;
        Ok(self
            .database
            .read(|conn| files::queued_downloads(conn, self.caller))
            .map_err(host_error)?
            .into_iter()
            .filter(|f| self.file_allowed(f, &caller))
            .collect())
    }

    fn queue(&mut self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let name = text(call)?;
        let flags = call.word()?;
        if !valid_name(&name) || name.contains(['\\', '/', ':', '*', '?']) {
            return failure(call, "invalid or unconfined queued filename");
        }
        let caller = self.caller()?;
        let found = self
            .database
            .read(|conn| files::locate(conn, &name))
            .map_err(host_error)?
            .into_iter()
            .find(|f| self.file_allowed(f, &caller));
        let Some(found) = found else {
            return failure(call, "queued file not accessible");
        };
        self.database
            .write(|tx| files::queue_download(tx, self.caller, found.entry.id))
            .map_err(host_error)?;
        self.queue_flags.insert(found.entry.id, flags | 0x0041);
        call.return_word(1);
        Ok(())
    }

    fn dequeue(&mut self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let index = usize::from(call.word()?);
        let queue = self.queued_files()?;
        let Some(found) = queue.get(index) else {
            return failure(call, "invalid queue index");
        };
        let removed = self
            .database
            .write(|tx| files::unqueue_download(tx, self.caller, found.entry.id))
            .map_err(host_error)?;
        self.queue_flags.remove(&found.entry.id);
        call.return_word(u16::from(removed));
        Ok(())
    }

    fn queue_name(&self, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        let index = usize::from(call.word()?);
        let flags = call.reference()?;
        let name = call.reference()?;
        let queue = self.queued_files()?;
        let found = queue.get(index);
        let bits = found.map_or(0, |f| *self.queue_flags.get(&f.entry.id).unwrap_or(&0x0041));
        call.write(flags, 0, &bits.to_le_bytes())?;
        let filename = found
            .and_then(|f| f.entry.data.as_file())
            .map_or("", |f| f.name.as_str());
        call.write_string(name, 0, &encode(filename))?;
        if found.is_none() {
            return failure(call, "invalid queue index");
        }
        call.return_word(1);
        Ok(())
    }
}

impl Intrinsics for Services {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        if self.dispatch(name, call)? {
            Ok(())
        } else {
            Err(VmError::Import(name.into()))
        }
    }
}

enum AreaRecord<'a> {
    Message(&'a MessageArea),
    File(&'a FileArea),
}

impl AreaRecord<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Message(a) => &a.name,
            Self::File(a) => &a.name,
        }
    }

    fn export(&self, call: &mut HostCall<'_, '_>, target: Reference) -> Result<(), VmError> {
        let fields = match self {
            Self::Message(a) => {
                let format = match a.style.format {
                    MessageBaseFormat::Sdm => 1u16,
                    MessageBaseFormat::Squish => 2,
                };
                call.write(target, 36, &[0; 6])?;
                call.write(target, 38, &format.to_le_bytes())?;
                call.write(target, 40, &super::message_flags(a).to_le_bytes())?;
                [
                    Some(a.name.as_str()),
                    a.description.as_deref(),
                    a.path.as_deref(),
                    a.tag.as_deref(),
                    a.attach_path.as_deref(),
                    a.barricades.first().map(|b| b.file.as_str()),
                ]
            }
            Self::File(a) => {
                call.write(target, 36, &[0; 4])?;
                call.write(target, 38, &super::file_flags(a).to_le_bytes())?;
                [
                    Some(a.name.as_str()),
                    a.description.as_deref(),
                    a.download.as_deref(),
                    a.upload.as_deref(),
                    a.file_list.as_deref(),
                    a.barricades.first().map(|b| b.file.as_str()),
                ]
            }
        };
        for (offset, field) in (0..36).step_by(6).zip(fields) {
            call.write_string(target, offset, &encode(field.unwrap_or("")))?;
        }
        Ok(())
    }
}

fn scalar_ranges() -> impl Iterator<Item = std::ops::Range<usize>> {
    let mut start = 0;
    user::STRINGS
        .into_iter()
        .chain([181])
        .filter_map(move |offset| {
            let range = start..offset;
            start = offset + 6;
            (!range.is_empty()).then_some(range)
        })
}

fn return_user(
    call: &mut HostCall<'_, '_>,
    target: Reference,
    found: Option<&User>,
) -> Result<(), VmError> {
    let Some(found) = found else {
        return failure(call, "user record not found");
    };
    user::export(call, target, found)?;
    call.return_word(1);
    Ok(())
}

struct UserEdit {
    patch: Option<user::Patch>,
    name: Option<String>,
    alias: Option<String>,
}

impl UserEdit {
    fn apply(self, target: &mut User) {
        if let Some(patch) = self.patch {
            patch.apply(target);
        }
        if let Some(name) = self.name {
            target.name = name;
        }
        if let Some(alias) = self.alias {
            target.alias = (!alias.is_empty()).then_some(alias);
        }
    }
}

fn read_user_edit(
    call: &HostCall<'_, '_>,
    source: Reference,
    before: &User,
    admin: bool,
) -> Result<Option<UserEdit>, VmError> {
    let original = user::scalars(before);
    let packed = call.read(source, 0, 181)?;
    for range in scalar_ranges() {
        for i in range {
            if !matches!(i, 34..=39 | 42 | 44 | 46..=48 | 50 | 71..=72 | 93)
                && packed[i] != original[i]
            {
                return Ok(None);
            }
        }
    }
    let keys = user::keys(before.keys);
    for (index, original) in [
        (0, before.name.as_str()),
        (12, before.alias.as_deref().unwrap_or("")),
        (26, ""),
        (100, &keys),
        (120, &before.msg_area),
        (126, &before.file_area),
    ] {
        if !(admin && matches!(index, 0 | 12))
            && call.read_string(source, index)? != encode(original)
        {
            return Ok(None);
        }
    }
    let name = decode(call.read_string(source, 0)?)?;
    let alias = decode(call.read_string(source, 12)?)?;
    if !valid_name(&name)
        || encode(&name).len() > 35
        || !valid_filter(&alias)
        || encode(&alias).len() > 35
    {
        return Ok(None);
    }
    match user::referenced_changes(call, source, before.clone()) {
        Ok(patch) => Ok(Some(UserEdit {
            patch,
            name: (encode(&name) != encode(&before.name)).then_some(name),
            alias: (encode(&alias) != encode(before.alias.as_deref().unwrap_or("")))
                .then_some(alias),
        })),
        Err(super::Error::InvalidField(field)) => {
            tracing::warn!(field, "invalid MEX user profile field");
            Ok(None)
        }
        Err(super::Error::Vm(error)) => Err(error),
        Err(error) => Err(host_error(error)),
    }
}

fn word_len(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}
fn valid_filter(value: &str) -> bool {
    !value.chars().any(char::is_control)
}
fn valid_name(value: &str) -> bool {
    !value.trim().is_empty() && valid_filter(value)
}
fn matches_user(user: &User, name: &str, alias: &str) -> bool {
    (name.is_empty() || user.name.eq_ignore_ascii_case(name))
        && (alias.is_empty()
            || user
                .alias
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(alias)))
}
fn all_users() -> ListOptions {
    ListOptions {
        include_deleted: true,
        ..ListOptions::default()
    }
}
fn host_error(error: impl std::fmt::Display) -> VmError {
    VmError::Host(error.to_string())
}
fn now() -> jiff::civil::DateTime {
    jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .datetime()
}
fn text(call: &mut HostCall<'_, '_>) -> Result<String, VmError> {
    decode(&call.bytes()?)
}
fn decode(bytes: &[u8]) -> Result<String, VmError> {
    Charset::Cp437
        .decode(bytes, ControlMode::Text)
        .map_err(host_error)
}
#[expect(
    clippy::unnecessary_wraps,
    reason = "shared early-return path for fallible handlers"
)]
fn failure(call: &mut HostCall<'_, '_>, reason: &str) -> Result<(), VmError> {
    tracing::warn!(reason, "MEX service operation failed");
    call.return_word(0);
    Ok(())
}
fn return_text(call: &mut HostCall<'_, '_>, value: Option<&str>) -> Result<(), VmError> {
    if value.is_none() {
        tracing::warn!("MEX service string not found");
    }
    call.return_string(&encode(value.unwrap_or("")))
}
fn return_store(call: &mut HostCall<'_, '_>, result: imp_store::Result<()>) -> Result<(), VmError> {
    match result {
        Ok(()) => {
            call.return_word(1);
            Ok(())
        }
        Err(
            error @ (imp_store::Error::Invalid { .. }
            | imp_store::Error::Conflict { .. }
            | imp_store::Error::NotFound(_)),
        ) => failure(call, &error.to_string()),
        Err(error) => Err(host_error(error)),
    }
}
