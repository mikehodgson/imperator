use std::sync::Arc;

use anyhow::Result;
use max_config::{MenuCommand, MenuOption, OptionModifier, SystemConfig};
use max_core::access::AccessContext;
use max_display::language::StringId;
use max_store::users::User;
use max_term::Key;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{login::LoginIo, login_display::LoginDisplays};

use super::{Section, Session, encoder, parse, show_file};

const MAX_LINKS: usize = 7;

impl Session<'_> {
    pub(super) async fn dispatch<R, W>(
        &mut self,
        displays: &LoginDisplays,
        io: &mut LoginIo<R, W>,
        user: &User,
        option: &MenuOption,
        caller: &AccessContext,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let arg = option.argument.as_deref().unwrap_or_default();
        match option.command {
            MenuCommand::DisplayMenu | MenuCommand::LinkMenu => {
                if self.enter(arg, option.command == MenuCommand::LinkMenu)
                    && !option.modifiers.contains(OptionModifier::NoCls)
                {
                    io.write(&encoder(io).clear_screen()).await?;
                }
            }
            MenuCommand::Return => return Ok(self.return_to_parent()),
            MenuCommand::DisplayFile => {
                show_file(displays, io, user, arg).await?;
            }
            MenuCommand::Message => self.change_section(Section::Message, "MESSAGE"),
            MenuCommand::File => self.change_section(Section::File, "FILE"),
            MenuCommand::Other => self.change_section(Section::Other, &self.system.first),
            MenuCommand::PressEnter => {
                io.prompt(
                    displays,
                    StringId::PressEnterContinue,
                    &[],
                    b"\r\nPress Enter to continue.",
                )
                .await?;
                loop {
                    let key = match self.stacked.next() {
                        Some(key) => key,
                        None => io.keys.read_key().await?,
                    };
                    if key == Key::Enter {
                        break;
                    }
                }
            }
            MenuCommand::KeyPoke => self.stacked.poke(arg),
            MenuCommand::ClearStacked => self.stacked.0.clear(),
            MenuCommand::If => {
                self.condition = match self.system.access.evaluate(arg, caller) {
                    Ok(result) => Some(result),
                    Err(error) => {
                        tracing::warn!(%error, "invalid menu If expression");
                        None
                    }
                };
            }
            MenuCommand::MenuPath => {
                if let Err(error) = self.change_path(arg).await {
                    tracing::warn!(%error, path = %arg, "could not set menu path");
                    io.prompt(
                        displays,
                        StringId::MenuInvalid,
                        &[],
                        b"\r\nThat option is not available.\r\n",
                    )
                    .await?;
                }
            }
            MenuCommand::Cls => io.write(&encoder(io).clear_screen()).await?,
            command => {
                tracing::info!(
                    command = command.keyword(),
                    "menu command not yet implemented"
                );
                io.prompt(
                    displays,
                    StringId::MenuUnavailable,
                    &[],
                    b"\r\nThis command is not available yet.\r\n",
                )
                .await?;
            }
        }
        Ok(false)
    }

    pub(super) fn enter(&mut self, name: &str, link: bool) -> bool {
        if link && self.parents.len() >= MAX_LINKS {
            tracing::warn!(menu = %name, "maximum menu link depth exceeded");
            return false;
        }
        let Some(menu) = self.definitions.find(name) else {
            tracing::warn!(menu = %name, "menu not found");
            return false;
        };
        let parent = std::mem::replace(&mut self.current, menu.clone());
        if link {
            self.parents.push((parent, self.section));
        }
        true
    }

    fn change_section(&mut self, section: Section, name: &str) {
        if self.enter(name, false) {
            self.section = section;
        }
    }

    pub(super) fn return_to_parent(&mut self) -> bool {
        if let Some((parent, section)) = self.parents.pop() {
            self.current = parent;
            self.section = section;
            false
        } else {
            true
        }
    }

    async fn change_path(&mut self, directory: &str) -> Result<()> {
        if directory.is_empty() || directory == "." {
            self.definitions = Arc::clone(&self.system.definitions);
            return Ok(());
        }
        let paths = self.system.paths.clone();
        let file = format!("{}\\menus.ctl", directory.trim_end_matches(['\\', '/']));
        let definitions = tokio::task::spawn_blocking(move || {
            let path = paths.resolve_existing(&file)?;
            let (config, warnings) = SystemConfig::load_with_resolver(path, &paths)
                .map_err(|error| crate::diagnostic_error(&error))?;
            for warning in warnings {
                tracing::warn!(%warning, "alternate menu configuration warning");
            }
            let definitions = parse(&config)?;
            anyhow::ensure!(
                !definitions.menus.is_empty(),
                "alternate menu file defines no menus"
            );
            Ok::<_, anyhow::Error>(Arc::new(definitions))
        })
        .await??;
        self.definitions = definitions;
        Ok(())
    }
}
