use std::time::Duration;

use imp_config::Archiver;
use imp_session::qwk::{self, Conference, packing};
use imp_store::{Database, users::UserId};
use imp_xfer::zmodem;
use jiff::ZonedDateTime;

use super::{
    AsyncRead, AsyncWrite, Login, LoginIo, Match, Message, Param, Result, Scan, Scope, Session,
    StringId, User, matches_name, messages, users,
};
use crate::menu::message_actions::same_access;

pub(in crate::menu) struct Packet {
    pub(in crate::menu) bytes: Vec<u8>,
    caller: UserId,
    count: usize,
    pointers: Vec<(u16, u32)>,
}

impl Packet {
    pub(in crate::menu) async fn delivered(&self, database: &Database) -> Result<()> {
        if self.pointers.is_empty() {
            return Ok(());
        }
        let id = self.caller;
        let pointers = self.pointers.clone();
        database
            .write_async(move |db| {
                users::get_active(db, id)?;
                for (conference, uid) in pointers {
                    if let Some(area) = imp_store::qwk::area_for(db, id, conference)?
                        && uid > messages::last_read(db, id, area)?.last_read_uid
                    {
                        messages::mark_read(db, id, area, uid)?;
                    }
                }
                Ok(())
            })
            .await?;
        Ok(())
    }
}

struct Group {
    index: usize,
    messages: Vec<(Message, bool)>,
}

impl Scan {
    async fn groups(
        &mut self,
        login: &Login,
        user: &User,
        limit: u16,
        budget: usize,
    ) -> Result<Vec<Group>> {
        let limit = if limit == 0 {
            usize::MAX
        } else {
            usize::from(limit)
        };
        let mut groups = Vec::<Group>::new();
        let mut remaining = budget;
        let mut count = 0;
        'scan: while let Some((batch, _)) = self.batch(login).await? {
            for (index, message) in batch {
                let size = 138 + message.data.body.len().div_ceil(128) * 128;
                if count == limit || size > remaining {
                    anyhow::ensure!(
                        count != 0,
                        "the first selected message is too large for an offline packet"
                    );
                    break 'scan;
                }
                let is_personal = matches_name(user, &message.data.to_name);
                if let Some(group) = groups.last_mut().filter(|group| group.index == index) {
                    group.messages.push((message, is_personal));
                } else {
                    if groups.len() == usize::from(qwk::MAX_CONFERENCES) {
                        break 'scan;
                    }
                    groups.push(Group {
                        index,
                        messages: vec![(message, is_personal)],
                    });
                }
                remaining -= size;
                count += 1;
            }
        }
        Ok(groups)
    }
}

impl Session<'_> {
    pub(in crate::menu) async fn tagged_qwk(
        &self,
        login: &Login,
        caller: &User,
    ) -> Result<Option<Packet>> {
        let Some(mut scan) = self.scan(login, caller, Scope::Tagged, Match::New).await? else {
            return Ok(None);
        };
        self.prepare_qwk(login, caller, &mut scan).await
    }

    async fn prepare_qwk(
        &self,
        login: &Login,
        caller: &User,
        scan: &mut Scan,
    ) -> Result<Option<Packet>> {
        let preferences = &self.system.preferences;
        let work = preferences.reader.work_directory.clone();
        let extras = if let Some(work) = work.clone() {
            let paths = self.system.paths.clone();
            tokio::task::spawn_blocking(move || packing::display_files(&paths, &work)).await??
        } else {
            qwk::Files::new()
        };
        let limit = preferences.reader.max_messages.unwrap_or_default();
        let budget =
            (qwk::MAX_PACKET_BYTES - 32 * 1024).saturating_sub(extras.values().map(Vec::len).sum());
        let groups = scan.groups(login, caller, limit, budget).await?;
        if groups.is_empty() {
            return Ok(None);
        }
        let areas: Vec<_> = groups
            .iter()
            .map(|group| scan.areas[group.index].id)
            .collect();
        let user = caller.clone();
        let numbers = login
            .database
            .write_async(move |db| {
                let active = users::get_active(db, user.id)?;
                if !same_access(&active, &user) {
                    return Err(imp_store::Error::NotFound(
                        "unchanged offline caller access",
                    ));
                }
                areas
                    .into_iter()
                    .map(|area| imp_store::qwk::conference_for(db, user.id, area))
                    .collect::<imp_store::Result<Vec<_>>>()
            })
            .await?;
        let conferences: Vec<_> = groups
            .iter()
            .zip(numbers)
            .map(|(group, number)| Conference {
                number,
                name: &scan.areas[group.index].tag,
                messages: &group.messages,
            })
            .collect();
        let count = conferences.iter().map(|area| area.messages.len()).sum();
        let pointers = if scan.since.is_none() && matches!(scan.criteria, Match::All | Match::New) {
            conferences
                .iter()
                .filter_map(|area| {
                    area.messages
                        .iter()
                        .map(|(msg, _)| msg.uid)
                        .max()
                        .map(|uid| (area.number, uid))
                })
                .collect()
        } else {
            Vec::new()
        };
        let control = qwk::Control {
            id: preferences.packet_id(),
            bbs: &self.system.bbs_name,
            city: "",
            phone: preferences
                .reader
                .phone_number
                .as_deref()
                .unwrap_or_default(),
            sysop: &self.system.sysop_name,
            caller: &caller.name,
            created: ZonedDateTime::now().datetime(),
        };
        let files = qwk::build(&control, &conferences, extras, limit)?;
        let bytes = packing::pack(
            files,
            Self::selected_archiver(&preferences.archivers, caller),
            self.system.paths.clone(),
            work,
        )
        .await?;
        let id = caller.id;
        let active = login
            .database
            .read_async(move |db| users::get_active(db, id))
            .await?;
        anyhow::ensure!(
            same_access(&active, caller),
            "account access changed during QWK packing"
        );
        Ok(Some(Packet {
            bytes,
            caller: id,
            count,
            pointers,
        }))
    }

    pub(super) async fn download_qwk<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        caller: &User,
        scan: &mut Scan,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let packet = match self.prepare_qwk(login, caller, scan).await {
            Ok(Some(packet)) => packet,
            Ok(None) => {
                return io
                    .prompt(
                        &login.displays,
                        StringId::MessageNotFound,
                        &[],
                        b"\r\nNo matching message.\r\n",
                    )
                    .await;
            }
            Err(error) => {
                tracing::warn!(user = caller.id, %error, "could not build QWK packet");
                return io
                    .prompt(
                        &login.displays,
                        StringId::QwkPackError,
                        &[],
                        b"\r\nCould not build the offline packet.\r\n",
                    )
                    .await;
            }
        };
        let name = format!("{}.QWK", self.system.preferences.packet_id());
        let result = {
            let mut transfer = io
                .begin_transfer(
                    &login.displays,
                    "zmodem",
                    StringId::QwkSend,
                    &[Param::Text(&name), Param::Text(&packet.count.to_string())],
                    b"\r\nStart a Zmodem download for %s (%s message(s)) now.\r\n",
                )
                .await?;
            let result = zmodem::send_bytes_with_receipt(
                &mut transfer.input,
                &mut transfer.output,
                &name,
                &packet.bytes,
                Duration::from_mins(2),
            )
            .await;
            transfer.finish(result)
        };
        match result {
            Ok(true) => {
                packet.delivered(&login.database).await?;
                if !packet.pointers.is_empty() {
                    self.reader.clear_selection();
                }
                Ok(())
            }
            Ok(false) => {
                io.prompt(
                    &login.displays,
                    StringId::QwkNotDelivered,
                    &[],
                    b"\r\nNo complete offline packet was received; pointers were not changed.\r\n",
                )
                .await
            }
            Err(error) => super::super::message_files::transfer_error(login, io, &error).await,
        }
    }

    fn selected_archiver(archivers: &[Archiver], caller: &User) -> Option<Archiver> {
        let index = caller.settings.archiver?;
        let entry = archivers.get(usize::from(index));
        if entry.is_none() && !archivers.is_empty() {
            tracing::warn!(
                user = caller.id,
                archiver = index,
                "unknown offline archiver; using ZIP"
            );
        }
        entry.cloned()
    }
}
