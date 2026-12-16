use anyhow::Result;
use max_config::MessageArea;
use max_display::language::{Param, StringId};
use max_session::qwk::{self, Reply};
use max_store::{Database, rusqlite::Transaction, users::Stats};

use super::{
    AsyncRead, AsyncWrite, Attributes, Draft, Login, LoginIo, MessageData, Notice, Purpose,
    Session, Settings, Style, User, append_post, callers, can_copy, debit, default_sender,
    messages, parse_destination, same_access, style, users, visible,
};
use crate::menu::{
    message_actions::original_msgid, message_editor::text_lines, message_files::receive,
};

pub(in crate::menu) struct ReplyReport {
    pub(in crate::menu) posted: usize,
    pub(in crate::menu) rejected: usize,
    stats: Stats,
}

impl Session<'_> {
    pub(in crate::menu) async fn upload_rep<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(file) = receive(login, io, qwk::MAX_PACKET_BYTES).await? else {
            return Ok(());
        };
        let expected = format!("{}.REP", self.system.preferences.packet_id());
        if file.name.eq_ignore_ascii_case(&expected)
            && let Some(report) = self
                .import_rep(&login.database, user, login.aliases, file.bytes)
                .await?
        {
            user.stats = report.stats;
            return io
                .prompt(
                    &login.displays,
                    StringId::QwkRepResult,
                    &[
                        Param::Text(&report.posted.to_string()),
                        Param::Text(&report.rejected.to_string()),
                    ],
                    b"\r\nOffline replies: %s posted, %s rejected.\r\n",
                )
                .await;
        }
        io.prompt(
            &login.displays,
            StringId::QwkRepInvalid,
            &[],
            b"\r\nThis is not a valid reply packet for this BBS.\r\n",
        )
        .await
    }

    pub(in crate::menu) async fn import_rep(
        &self,
        database: &Database,
        caller: &User,
        aliases: bool,
        bytes: Vec<u8>,
    ) -> Result<Option<ReplyReport>> {
        let id = self.system.preferences.packet_id().to_owned();
        let replies = match tokio::task::spawn_blocking(move || qwk::replies(&bytes, &id)).await? {
            Ok(replies) => replies,
            Err(error) => {
                tracing::warn!(user = caller.id, %error, "REP archive rejected");
                return Ok(None);
            }
        };
        let areas: Vec<_> = self.admissible_areas(caller).into_iter().cloned().collect();
        let settings = self.system.writer.clone();
        let caller = caller.clone();
        let moderator = self.moderate(&caller);
        let change_any = self.change_any(&caller);
        let node = self.node;
        let report = database
            .write_async(move |db| {
                let mut current = users::get_active(db, caller.id)?;
                if !same_access(&current, &caller) {
                    tracing::warn!(user = caller.id, "account changed during REP import");
                    return Ok(None);
                }
                let mut posted = 0;
                let mut rejected = 0;
                for (index, result) in replies.into_iter().enumerate() {
                    let reply = match result {
                        Ok(reply) => reply,
                        Err(error) => {
                            if rejected < 8 {
                                tracing::warn!(user = caller.id, record = index + 1, %error, "REP record rejected");
                            }
                            rejected += 1;
                            continue;
                        }
                    };
                    let Some(area) = max_store::qwk::area_for(db, caller.id, reply.conference)?
                        .map(|area| messages::area(db, area))
                        .transpose()?
                        .flatten()
                    else {
                        if rejected < 8 {
                            tracing::warn!(user = caller.id, record = index + 1, conference = reply.conference, "unknown REP conference");
                        }
                        rejected += 1;
                        continue;
                    };
                    let Some(config) = areas.iter().find(|entry| entry.name.eq_ignore_ascii_case(&area.tag)) else {
                        rejected += 1;
                        continue;
                    };
                    let policy = PostPolicy { settings: &settings, config, area: area.id, aliases, moderator, change_any };
                    match policy.post(db, &mut current, reply)? {
                        Ok(()) => posted += 1,
                        Err(reason) => {
                            if rejected < 8 {
                                tracing::warn!(user = caller.id, record = index + 1, ?reason, "REP post refused");
                            }
                            rejected += 1;
                        }
                    }
                }
                if posted > 0 {
                    let count = u32::try_from(posted).map_err(|_| max_store::Error::Invalid {
                        field: "REP message count",
                        reason: "too many posted records".into(),
                    })?;
                    current.stats.msgs_posted = current.stats.msgs_posted.saturating_add(count);
                    if node != 0 {
                        callers::add_activity(db, node, count, 0, 0)?;
                    }
                    users::update(db, &current)?;
                }
                Ok(Some(ReplyReport { posted, rejected, stats: current.stats }))
            })
            .await?;
        if report.as_ref().is_some_and(|report| report.posted > 0) {
            self.system.flush_echo_toss(database).await;
        }
        Ok(report)
    }
}

struct PostPolicy<'a> {
    settings: &'a Settings,
    config: &'a MessageArea,
    area: messages::AreaId,
    aliases: bool,
    moderator: bool,
    change_any: bool,
}

impl PostPolicy<'_> {
    fn post(
        &self,
        db: &Transaction<'_>,
        user: &mut User,
        reply: Reply,
    ) -> max_store::Result<Result<(), Notice>> {
        if !self.settings.may_write(user, self.config) {
            return Ok(Err(Notice::Denied));
        }
        let data = match self.prepare(user, reply) {
            Ok(Ok(data)) => data,
            Ok(Err(notice)) => return Ok(Err(notice)),
            Err(error) => {
                tracing::warn!(area = self.config.name, %error, "cannot prepare offline message");
                return Ok(Err(Notice::NoOrigin));
            }
        };
        let (mut data, cost) = data;
        if let Some(uid) = data.reply_to_uid {
            let Some(original) = messages::by_uid(db, self.area, uid)?
                .filter(|message| visible(user, self.moderator, message))
                .filter(|message| can_copy(user, self.change_any, message, Purpose::Reply, &data))
            else {
                return Ok(Err(Notice::Denied));
            };
            if data.orig.is_some()
                && let Some(id) = original_msgid(&original)
            {
                data.kludges.push(format!("REPLY: {id}"));
            }
        }
        if !debit(user, cost) {
            return Ok(Err(Notice::NoCredit));
        }
        let export = self.settings.export_target(self.config, &data);
        append_post(db, self.area, &mut data, None, export)?;
        Ok(Ok(()))
    }

    fn prepare(&self, user: &User, reply: Reply) -> Result<Result<(MessageData, u32), Notice>> {
        let mut data = MessageData {
            from_name: default_sender(user, self.config, self.aliases),
            to_name: reply.to,
            subject: reply.subject,
            author_id: Some(user.id),
            reply_to_uid: reply.parent,
            attributes: if reply.private {
                Attributes::PRIVATE
            } else {
                Attributes::NONE
            },
            ..MessageData::default()
        };
        let mut body = reply.body.as_str();
        if style(self.config, Style::Netmail) {
            let Some((address, text)) = body
                .split_once('\r')
                .and_then(|(first, text)| {
                    first
                        .split_once(':')
                        .map(|(label, address)| (label, address, text))
                })
                .filter(|(label, ..)| label.eq_ignore_ascii_case("to"))
                .map(|(_, address, text)| (address.trim(), text.trim_start_matches('\r')))
            else {
                return Ok(Err(Notice::Invalid));
            };
            let Some(orig) = self
                .settings
                .address(self.config.origin.as_ref().map(|origin| &origin.primary))?
            else {
                return Ok(Err(Notice::NoOrigin));
            };
            data.dest = parse_destination(address, orig);
            body = text;
        }
        let mut draft = Draft::default();
        if body.len() > self.settings.upload_limit || !draft.append(text_lines(body)) {
            return Ok(Err(Notice::TooLong));
        }
        if draft.lines.iter().all(|line| line.trim().is_empty()) {
            return Ok(Err(Notice::Empty));
        }
        data.body = draft.lines.join("\r");
        let Some(cost) = self.settings.finish_header(user, self.config, &mut data) else {
            return Ok(Err(Notice::Denied));
        };
        if !self.settings.decorate(self.config, &mut data)? {
            return Ok(Err(Notice::NoOrigin));
        }
        Ok(Ok((data, cost)))
    }
}
