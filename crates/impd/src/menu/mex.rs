use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use imp_config::{AreaEntry, FileArea, MenuCommand};
use imp_session::mex::services::Settings;
use imp_store::users::User;
use tokio::io::{AsyncRead, AsyncWrite};

use super::{Caller, Menus, Session};
use crate::login::{Login, LoginIo};

impl Menus {
    pub(crate) fn mex_base_settings(&self, login: &Login, language: u8) -> Settings {
        let mut settings = login.displays.mex_settings(language);
        settings.classes.clone_from(&self.access_classes);
        settings.access = self.access.clone();
        settings
    }
    pub(crate) fn mex_paths(&self) -> imp_paths::SysPath {
        self.paths.clone()
    }
    pub(crate) fn mex_names(&self) -> (BTreeMap<u8, String>, BTreeMap<u8, String>) {
        self.preferences.mex_names()
    }
}

impl Session<'_> {
    pub(crate) fn mex_input(&self) -> String {
        self.stacked
            .0
            .iter()
            .filter_map(|key| match key {
                imp_term::Key::Char(ch) => Some(*ch),
                imp_term::Key::Enter => Some('|'),
                _ => None,
            })
            .take(79)
            .collect()
    }

    pub(crate) fn mex_position(&self, tag: &str) -> (Option<u32>, bool) {
        self.reader.mex_state(tag)
    }

    pub(crate) async fn mex_reconcile(
        &mut self,
        login: &Login,
        state: &imp_session::mex::SessionGlobals,
        previous_input: &str,
    ) -> Result<()> {
        if state.input != previous_input {
            self.stacked.0.clear();
            self.stacked.poke(&state.input);
        }
        if let Some(area) = &state.message_area {
            let tag = area.name.clone();
            let current = state.messages.current;
            let uid = login
                .database
                .read_async(move |db| {
                    let Some(area) = imp_store::messages::area_by_tag(db, &tag)? else {
                        return Ok(0);
                    };
                    Ok(imp_store::messages::by_number(db, area.id, current)?
                        .map_or(0, |message| message.uid))
                })
                .await?;
            self.reader
                .mex_select(&area.name, uid, state.messages.forward);
        }
        self.refresh();
        Ok(())
    }

    pub(crate) async fn run_mex<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        invocation: &str,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        if let Err(error) = crate::mex::run(login, io, Some(user), Some(self), invocation).await {
            tracing::warn!(%error, program = invocation, "MEX invocation failed");
            io.prompt(
                &login.displays,
                imp_display::language::StringId::MenuUnavailable,
                &[],
                b"\r\nThis command is not available yet.\r\n",
            )
            .await?;
        }
        Ok(io.mex.logoff)
    }

    pub(crate) fn mex_settings(&self, login: &Login, user: &User) -> Settings {
        let mut settings = self.system.mex_base_settings(login, user.settings.language);
        settings.message_areas = self.admissible_areas(user).into_iter().cloned().collect();
        settings.file_areas = self
            .file_entries(user)
            .into_iter()
            .filter_map(|entry| match entry {
                AreaEntry::Area(area) => Some(area.clone()),
                AreaEntry::Division(_) => None,
            })
            .collect::<Vec<FileArea>>();
        settings.classes.clone_from(&self.system.access_classes);
        settings.access = self.system.access.clone();
        settings.current_message_area = self.accessible_area(user).map(|area| area.name.clone());
        settings.current_file_area = settings
            .file_areas
            .iter()
            .find(|area| area.name.eq_ignore_ascii_case(&user.file_area))
            .or_else(|| {
                user.file_area
                    .is_empty()
                    .then(|| settings.file_areas.first())
                    .flatten()
            })
            .map(|area| area.name.clone());
        settings
    }

    pub(crate) async fn mex_command<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        command: u16,
        arguments: &str,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let context = self.menu_access(user);
        let caller = Caller {
            access: &self.system.access,
            context: &context,
            area: self.section.area(self.system, user),
            local: io.local,
            rip: io.caps.rip.is_some(),
        };
        let mut option = self
            .current
            .options
            .iter()
            .find(|option| {
                option.command.code() == command
                    && caller.allows(option)
                    && (!option.command.takes_argument()
                        || option
                            .argument
                            .as_deref()
                            .unwrap_or_default()
                            .eq_ignore_ascii_case(arguments))
                    && (!option.modifiers.contains(imp_config::OptionModifier::Then)
                        || self.condition == Some(true))
                    && (!option.modifiers.contains(imp_config::OptionModifier::Else)
                        || self.condition == Some(false))
            })
            .cloned()
            .context("MEX menu command is not authorized in this menu")?;
        ensure!(
            super::dispatch::Handler::from(option.command) != super::dispatch::Handler::Unavailable,
            "MEX requested an unavailable command"
        );
        ensure!(
            option.command != MenuCommand::UserEditor && option.command != MenuCommand::MsgEditUser
                || self.sysop(user),
            "MEX user administration denied"
        );
        option.argument = Some(arguments.to_owned());
        let logoff = Box::pin(self.dispatch(login, io, user, &option, &context)).await?;
        self.refresh();
        Ok(logoff)
    }
}
