use std::sync::Arc;

use anyhow::Result;
use imp_config::{MenuCommand, MenuOption, OptionModifier, SystemConfig};
use imp_core::access::AccessContext;
use imp_display::language::StringId;
use imp_store::users::User;
use imp_term::Key;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{Section, Session, encoder, parse, show_file};

const MAX_LINKS: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Handler {
    DisplayMenu,
    LinkMenu,
    Return,
    DisplayFile,
    Message,
    File,
    Other,
    PressEnter,
    KeyPoke,
    ClearStacked,
    If,
    MenuPath,
    Cls,
    Mex,
    Door(MenuCommand),
    Change(MenuCommand),
    Main(MenuCommand),
    WhoIsOn,
    Chat(MenuCommand),
    UserEditor,
    MessageUserEditor,
    MessageArea,
    FileDesk(MenuCommand),
    ReadMessage(MenuCommand),
    BrowseMessages(MenuCommand),
    TagAreas,
    RestrictBrowse,
    EnterMessage,
    UploadReply,
    MessageFile(MenuCommand),
    MessageAction(MenuCommand),
    EditCommand,
    Unavailable,
}

impl From<MenuCommand> for Handler {
    #[expect(
        clippy::too_many_lines,
        reason = "one exhaustive mapping makes new commands explicit"
    )]
    fn from(command: MenuCommand) -> Self {
        use MenuCommand as C;
        match command {
            C::DisplayMenu => Self::DisplayMenu,
            C::LinkMenu => Self::LinkMenu,
            C::Return => Self::Return,
            C::DisplayFile => Self::DisplayFile,
            C::Message => Self::Message,
            C::File => Self::File,
            C::Other => Self::Other,
            C::PressEnter => Self::PressEnter,
            C::KeyPoke => Self::KeyPoke,
            C::ClearStacked => Self::ClearStacked,
            C::If => Self::If,
            C::MenuPath => Self::MenuPath,
            C::Cls => Self::Cls,
            C::Mex => Self::Mex,
            C::XternErlvl | C::XternDos | C::XternRun | C::XternChain => Self::Door(command),
            C::XternConcur | C::Climax | C::MsgTrack => Self::Unavailable,
            C::ChatPage | C::ChatToggle | C::ChatPvt | C::ChatCb => Self::Chat(command),
            C::WhoIsOn => Self::WhoIsOn,
            C::MsgUploadQwk => Self::UploadReply,
            C::ChgCity
            | C::ChgPassword
            | C::ChgHelp
            | C::ChgNulls
            | C::ChgWidth
            | C::ChgLength
            | C::ChgTabs
            | C::ChgMore
            | C::ChgVideo
            | C::ChgEditor
            | C::ChgClear
            | C::ChgIbm
            | C::ChgPhone
            | C::ChgRealName
            | C::ChgHotkeys
            | C::ChgLanguage
            | C::ChgUserlist
            | C::ChgProtocol
            | C::ChgFsr
            | C::ChgArchiver
            | C::ChgRip
            | C::ChgCharset
            | C::ChgColour
            | C::ChgSshKeys => Self::Change(command),
            C::Goodbye | C::Statistics | C::Yell | C::Userlist | C::Version | C::LeaveComment => {
                Self::Main(command)
            }
            C::UserEditor => Self::UserEditor,
            C::MsgEditUser => Self::MessageUserEditor,
            C::MsgArea => Self::MessageArea,
            C::FileArea
            | C::FileTitles
            | C::FileRaw
            | C::FileNewFiles
            | C::FileContents
            | C::FileLocate
            | C::FileTag
            | C::FileKill
            | C::FileHurl
            | C::FileOverride
            | C::FileView
            | C::FileUpload
            | C::FileDownload => Self::FileDesk(command),
            C::SameDirection
            | C::ReadNext
            | C::ReadPrevious
            | C::ReadNonstop
            | C::ReadOriginal
            | C::ReadReply
            | C::ReadIndividual
            | C::MsgCurrent
            | C::MsgKludges => Self::ReadMessage(command),
            C::MsgList | C::MsgScan | C::MsgInquire | C::MsgCheckmail | C::MsgBrowse => {
                Self::BrowseMessages(command)
            }
            C::MsgTag => Self::TagAreas,
            C::MsgRestrict => Self::RestrictBrowse,
            C::MsgEnter => Self::EnterMessage,
            C::MsgUpload | C::MsgXport | C::MsgDownloadAttach => Self::MessageFile(command),
            C::MsgReply
            | C::MsgReplyArea
            | C::MsgForward
            | C::MsgChange
            | C::MsgKill
            | C::MsgHurl
            | C::MsgUnreceive => Self::MessageAction(command),
            C::EditSave
            | C::EditAbort
            | C::EditList
            | C::EditEdit
            | C::EditInsert
            | C::EditDelete
            | C::EditContinue
            | C::EditTo
            | C::EditFrom
            | C::EditSubj
            | C::EditHandling
            | C::ReadDiskFile
            | C::EditQuote => Self::EditCommand,
        }
    }
}

async fn unavailable<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    command: MenuCommand,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let (id, fallback) = if command == MenuCommand::MsgTrack {
        (
            StringId::MessageTrackUnsupported,
            b"\r\nLegacy message tracking is not supported.\r\n".as_slice(),
        )
    } else {
        (
            StringId::MenuUnavailable,
            b"\r\nThis command is not available yet.\r\n".as_slice(),
        )
    };
    tracing::info!(command = command.keyword(), "menu command unavailable");
    io.prompt(&login.displays, id, &[], fallback).await
}

impl Session<'_> {
    #[expect(clippy::too_many_lines, reason = "exhaustive menu dispatcher")]
    pub(super) async fn dispatch<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        option: &MenuOption,
        caller: &AccessContext,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let displays = &login.displays;
        let arg = option.argument.as_deref().unwrap_or_default();
        let handler = Handler::from(option.command);
        match handler {
            Handler::WhoIsOn => super::chat::who_is_on(login, io).await?,
            Handler::Chat(command) => self.chat(login, io, user, command).await?,
            Handler::DisplayMenu | Handler::LinkMenu => {
                if self.enter(arg, handler == Handler::LinkMenu)
                    && !option.modifiers.contains(OptionModifier::NoCls)
                {
                    io.write(&encoder(io).clear_screen()).await?;
                }
            }
            Handler::Return => return Ok(self.return_to_parent()),
            Handler::DisplayFile => {
                show_file(login, io, user, arg).await?;
            }
            Handler::Mex => return Box::pin(self.run_mex(login, io, user, arg)).await,
            Handler::Door(command) => {
                return Box::pin(self.run_door(login, io, user, command, arg)).await;
            }
            Handler::Message => self.change_section(Section::Message, "MESSAGE"),
            Handler::File => self.change_section(Section::File, "FILE"),
            Handler::Other => self.change_section(Section::Other, &self.system.first),
            Handler::PressEnter => {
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
            Handler::KeyPoke => self.stacked.poke(arg),
            Handler::ClearStacked => self.stacked.0.clear(),
            Handler::If => {
                self.condition = match self.system.access.evaluate(arg, caller) {
                    Ok(result) => Some(result),
                    Err(error) => {
                        tracing::warn!(%error, "invalid menu If expression");
                        None
                    }
                };
            }
            Handler::MenuPath => {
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
            Handler::Cls => io.write(&encoder(io).clear_screen()).await?,
            Handler::Change(command) => {
                self.system
                    .preferences
                    .run(login, io, user, command)
                    .await?;
            }
            Handler::Main(command) => return self.main_command(login, io, user, command).await,
            Handler::UserEditor | Handler::MessageUserEditor => {
                self.edit_user(login, io, user, handler == Handler::MessageUserEditor)
                    .await?;
            }
            Handler::MessageArea => {
                self.select_message_area(login, io, user, option.hotkey())
                    .await?;
            }
            Handler::FileDesk(command) => {
                self.file_desk(login, io, user, command, option.hotkey(), arg)
                    .await?;
            }
            Handler::ReadMessage(command) => self.read_message(login, io, user, command).await?,
            Handler::BrowseMessages(command) => {
                self.browse_messages(login, io, user, command).await?;
            }
            Handler::TagAreas => self.tag_message_areas(login, io, user).await?,
            Handler::RestrictBrowse => self.restrict_browse(login, io, user).await?,
            Handler::EnterMessage => self.enter_message(login, io, user).await?,
            Handler::UploadReply => self.upload_rep(login, io, user).await?,
            Handler::MessageFile(command) => self.message_file(login, io, user, command).await?,
            Handler::MessageAction(command) => {
                self.message_action(login, io, user, command, arg).await?;
            }
            Handler::EditCommand => super::message_write::Notice::Denied.show(login, io).await?,
            Handler::Unavailable => unavailable(login, io, option.command).await?,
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
