use anyhow::Result;
use imp_config::{
    Archiver, ArchiverDefinitions, MenuCommand, ProtocolDefinitions, ReaderSettings, SystemConfig,
    V3Platform,
};
use imp_display::language::{Param, StringId};
use imp_paths::{PathError, SysPath};
use imp_store::{
    password::Verification,
    ssh_keys,
    users::{self, User},
};
use imp_term::{Echo, VideoMode};
use jiff::ZonedDateTime;
use russh::keys::{HashAlg, PublicKey};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{
    application::new_password,
    login::{Login, LoginIo, normalize_name},
    login_display::LoginDisplays,
};

const PROTOCOLS: &[(&str, i8)] = &[
    ("None", -1),
    ("XMODEM", -2),
    ("YMODEM", -3),
    ("XMODEM-1K", -4),
    ("SEALINK", -5),
    ("ZMODEM", -6),
    ("YMODEM-G", -7),
];

#[derive(Default)]
pub(super) struct Choices {
    pub(super) protocols: Vec<imp_config::ExternalProtocol>,
    pub(super) archivers: Vec<Archiver>,
    pub(super) reader: ReaderSettings,
}

impl Choices {
    pub(super) fn mex_names(
        &self,
    ) -> (
        std::collections::BTreeMap<u8, String>,
        std::collections::BTreeMap<u8, String>,
    ) {
        let mut protocols = std::collections::BTreeMap::new();
        for &(name, number) in PROTOCOLS {
            protocols.insert(number.cast_unsigned(), name.to_owned());
        }
        for (index, protocol) in self.protocols.iter().enumerate() {
            if let Ok(index) = u8::try_from(index) {
                protocols.insert(index, protocol.name.clone());
            }
        }
        let compressors = self
            .archivers
            .iter()
            .enumerate()
            .filter_map(|(index, archiver)| {
                u8::try_from(index)
                    .ok()
                    .map(|index| (index, archiver.name.clone()))
            })
            .collect();
        (protocols, compressors)
    }
    pub(super) fn load(config: &SystemConfig, paths: &SysPath) -> Result<Self> {
        let definitions =
            ProtocolDefinitions::parse(config).map_err(|e| crate::diagnostic_error(&e))?;
        for warning in definitions.diagnostics {
            tracing::warn!(%warning, "external protocol configuration warning");
        }
        let mut reader = ReaderSettings::parse(config).map_err(|e| crate::diagnostic_error(&e))?;
        for warning in &reader.diagnostics {
            tracing::warn!(%warning, "offline reader configuration warning");
        }
        if let Some(id) = &mut reader.packet_name {
            anyhow::ensure!(
                imp_session::qwk::valid_id(id) && imp_xfer::zmodem::safe_name(id),
                "Reader Packet Name must be a portable QWK ID"
            );
            id.make_ascii_uppercase();
        }
        let archivers =
            match paths.resolve_existing(reader.archivers.as_deref().unwrap_or("compress.cfg")) {
                Ok(path) => {
                    let definitions = ArchiverDefinitions::load(&path, V3Platform::Nt)
                        .map_err(|e| crate::diagnostic_error(&e))?;
                    for warning in definitions.diagnostics {
                        tracing::warn!(%warning, "archiver configuration warning");
                    }
                    definitions.archivers
                }
                Err(PathError::NotFound(_)) if reader.archivers.is_none() => Vec::new(),
                Err(error) => return Err(error.into()),
            };
        Ok(Self {
            protocols: definitions.protocols,
            archivers,
            reader,
        })
    }

    pub(super) fn packet_id(&self) -> &str {
        self.reader.packet_name.as_deref().unwrap_or("MAXIMUS")
    }

    pub(super) async fn run<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        command: MenuCommand,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let displays = &login.displays;
        if command == MenuCommand::ChgSshKeys {
            return keys(login, io, user.id).await;
        }
        let mut revised = user.clone();
        let terminal = if command == MenuCommand::ChgPassword {
            io.prompt(
                displays,
                StringId::CurrentPassword,
                &[],
                b"Current password: ",
            )
            .await?;
            let secret = io.line(Echo::Mask('.')).await?;
            let hash = user.password.clone();
            if tokio::task::spawn_blocking(move || hash.verify(&secret)).await??
                != Verification::Match
            {
                return rejected(displays, io, "incorrect password").await;
            }
            revised.password = new_password(displays, io).await?;
            revised.password_changed_at = Some(ZonedDateTime::now().datetime());
            false
        } else {
            let value = if let Some(label) = prompt_for(command) {
                let label = self.label(displays, command, label);
                ask(displays, io, &label).await?
            } else {
                String::new()
            };
            match self.apply(
                login,
                command,
                &value,
                &mut revised,
                io.detected.rip.is_some(),
            ) {
                Ok(terminal) => terminal,
                Err(reason) => return rejected(displays, io, reason).await,
            }
        };
        if terminal {
            revised.flags.configured = true;
        }
        let id = user.id;
        let stored = revised.clone();
        match login
            .database
            .write_async(move |db| {
                let mut current = users::get(db, id)?
                    .filter(|account| !account.is_deleted())
                    .ok_or(imp_store::Error::NotFound("active BBS account"))?;
                merge_change(command, &stored, &mut current);
                users::update(db, &current)
            })
            .await
        {
            Ok(()) => {
                *user = revised;
                if terminal {
                    if user.flags.rip {
                        io.caps.rip.clone_from(&io.detected.rip);
                    }
                    io.apply_terminal(user).await?;
                }
                if command == MenuCommand::ChgLanguage {
                    io.language = user.settings.language;
                }
                confirm_change(displays, io, user, command).await
            }
            Err(imp_store::Error::Conflict { .. }) => {
                rejected(displays, io, "name or alias is already in use").await
            }
            Err(error) => Err(error.into()),
        }
    }

    fn label(&self, displays: &LoginDisplays, command: MenuCommand, label: &str) -> String {
        let choices = match command {
            MenuCommand::ChgLanguage => displays
                .available_languages()
                .map(|(_, name)| name)
                .collect(),
            MenuCommand::ChgProtocol => PROTOCOLS
                .iter()
                .map(|&(name, _)| name)
                .chain(self.protocols.iter().map(|protocol| protocol.name.as_str()))
                .collect(),
            MenuCommand::ChgArchiver => self
                .archivers
                .iter()
                .map(|entry| entry.name.as_str())
                .collect(),
            _ => Vec::new(),
        };
        if choices.is_empty() {
            label.to_owned()
        } else {
            format!("{label} [{}]", choices.join("/"))
        }
    }
}

async fn confirm_change<R, W>(
    displays: &LoginDisplays,
    io: &mut LoginIo<R, W>,
    user: &User,
    command: MenuCommand,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let (id, fallback): (_, &[u8]) = match command {
        MenuCommand::ChgHotkeys if user.flags.hotkeys => (
            StringId::SettingHotkeysOn,
            b"\r\nHotkeys on. Menu choices no longer need Enter.\r\n",
        ),
        MenuCommand::ChgHotkeys => (
            StringId::SettingHotkeysOff,
            b"\r\nHotkeys off. Press Enter after a menu choice.\r\n",
        ),
        MenuCommand::ChgEditor if user.flags.line_editor => (
            StringId::SettingEditorLine,
            b"\r\nMessage editor: line editor.\r\n",
        ),
        MenuCommand::ChgEditor if io.caps.video_mode() == VideoMode::Tty => (
            StringId::SettingEditorTty,
            b"\r\nFull-screen editor preference saved. TTY mode uses the line editor; choose ANSI or AVATAR under Display mode to use the full-screen editor.\r\n",
        ),
        MenuCommand::ChgEditor => (
            StringId::SettingEditorFull,
            b"\r\nMessage editor: full-screen editor.\r\n",
        ),
        _ => return saved(displays, io).await,
    };
    io.prompt(displays, id, &[], fallback).await
}

fn prompt_for(command: MenuCommand) -> Option<&'static str> {
    use MenuCommand as C;
    Some(match command {
        C::ChgCity => "City",
        C::ChgHelp => "Help level [novice/regular/expert]",
        C::ChgNulls => "NUL padding [0-200; stored only]",
        C::ChgWidth => "Screen width [20-132]",
        C::ChgLength => "Screen length [8-200]",
        C::ChgVideo => "Video [TTY/ANSI/AVATAR]",
        C::ChgPhone => "Voice phone",
        C::ChgRealName => "Alias (empty clears it)",
        C::ChgLanguage => "Language",
        C::ChgProtocol => "Protocol",
        C::ChgArchiver => "Archiver",
        C::ChgCharset => "Charset [CP437/UTF-8/auto]",
        C::ChgColour => "Colours [16/256/24-bit/auto]",
        _ => return None,
    })
}

impl Choices {
    #[expect(
        clippy::too_many_lines,
        reason = "keeps preference constraints together"
    )]
    fn apply(
        &self,
        login: &Login,
        command: MenuCommand,
        value: &str,
        user: &mut User,
        rip_capable: bool,
    ) -> Result<bool, &'static str> {
        use MenuCommand as C;
        const INVALID: &str = "invalid setting";
        let settings = &mut user.settings;
        let flags = &mut user.flags;
        let lower = value.to_ascii_lowercase();
        let terminal = match command {
            C::ChgCity => {
                user.city = bounded(value, 35)?;
                false
            }
            C::ChgPhone => {
                user.voice_phone = bounded(value, 19)?;
                false
            }
            C::ChgRealName => {
                let alias = normalize_name(value);
                if !alias.is_empty() && !login.allows_name(&alias) {
                    return Err("invalid alias");
                }
                user.alias =
                    (!alias.is_empty() && !alias.eq_ignore_ascii_case(&user.name)).then_some(alias);
                false
            }
            C::ChgHelp => {
                settings.help_level = match lower.as_str() {
                    "novice" | "n" => 6,
                    "regular" | "r" => 4,
                    "expert" | "e" => 2,
                    _ => return Err(INVALID),
                };
                false
            }
            C::ChgNulls => {
                settings.nulls = number(value, 0, 200)?;
                false
            }
            C::ChgWidth => {
                settings.screen_width = number(value, 20, 132)?;
                false
            }
            C::ChgLength => {
                settings.screen_height = number(value, 8, 200)?;
                false
            }
            C::ChgTabs => {
                flags.raw_tabs = !flags.raw_tabs;
                false
            }
            C::ChgMore => {
                flags.more_prompt = !flags.more_prompt;
                if !flags.more_prompt && flags.rip {
                    return Err("RIP requires More prompting");
                }
                if !flags.more_prompt {
                    flags.fs_reader = false;
                }
                false
            }
            C::ChgVideo => {
                settings.video = match lower.as_str() {
                    "tty" => 0,
                    "ansi" => 1,
                    "avatar" => 2,
                    _ => return Err(INVALID),
                };
                flags.rip = false;
                if settings.video == 0 {
                    flags.fs_reader = false;
                }
                true
            }
            C::ChgEditor => {
                flags.line_editor = !flags.line_editor;
                false
            }
            C::ChgClear => {
                if flags.rip {
                    return Err("RIP requires screen clearing");
                }
                flags.clear_screen = !flags.clear_screen;
                false
            }
            C::ChgIbm => {
                flags.ibm_chars = !flags.ibm_chars;
                settings.utf8 = Some(!flags.ibm_chars);
                true
            }
            C::ChgHotkeys => {
                if flags.rip {
                    return Err("RIP requires hotkeys");
                }
                flags.hotkeys = !flags.hotkeys;
                false
            }
            C::ChgLanguage => {
                settings.language = login
                    .displays
                    .available_languages()
                    .find(|&(_, name)| name.eq_ignore_ascii_case(value))
                    .and_then(|(index, _)| u8::try_from(index).ok())
                    .ok_or("language is not available")?;
                false
            }
            C::ChgUserlist => {
                flags.hidden = !flags.hidden;
                false
            }
            C::ChgProtocol => {
                settings.default_protocol = PROTOCOLS
                    .iter()
                    .find(|&&(name, _)| name.eq_ignore_ascii_case(value))
                    .map(|&(_, id)| id)
                    .or_else(|| {
                        self.protocols
                            .iter()
                            .position(|protocol| protocol.name.eq_ignore_ascii_case(value))
                            .and_then(|index| i8::try_from(index).ok())
                    })
                    .ok_or("protocol is not available")?;
                false
            }
            C::ChgFsr => {
                if flags.rip {
                    return Err("RIP requires the full-screen reader");
                }
                if !flags.fs_reader && settings.video == 0 {
                    return Err("full-screen reader requires graphics");
                }
                flags.fs_reader = !flags.fs_reader;
                if flags.fs_reader {
                    flags.more_prompt = true;
                }
                false
            }
            C::ChgArchiver => {
                settings.archiver = Some(
                    self.archivers
                        .iter()
                        .position(|entry| entry.name.eq_ignore_ascii_case(value))
                        .and_then(|index| u8::try_from(index).ok())
                        .ok_or("archiver is not available")?,
                );
                false
            }
            C::ChgRip => {
                if !flags.rip && !rip_capable {
                    return Err("RIP was not detected");
                }
                flags.rip = !flags.rip;
                settings.video = if flags.rip { 3 } else { 1 };
                if flags.rip {
                    flags.hotkeys = true;
                    flags.fs_reader = true;
                    flags.clear_screen = true;
                    flags.more_prompt = true;
                }
                true
            }
            C::ChgCharset => {
                settings.utf8 = match lower.as_str() {
                    "cp437" => Some(false),
                    "utf-8" | "utf8" => Some(true),
                    "auto" => None,
                    _ => return Err(INVALID),
                };
                true
            }
            C::ChgColour => {
                settings.colour_bits = match lower.as_str() {
                    "16" => Some(4),
                    "256" => Some(8),
                    "24" | "24-bit" | "truecolor" => Some(24),
                    "auto" => None,
                    _ => return Err(INVALID),
                };
                true
            }
            _ => return Err("not a setting command"),
        };
        Ok(terminal)
    }
}

fn merge_change(command: MenuCommand, stored: &User, target: &mut User) {
    use MenuCommand as C;
    macro_rules! copy {
        ($($($field:ident).+),+ $(,)?) => {{
            $(target.$($field).+.clone_from(&stored.$($field).+);)+
        }};
    }
    match command {
        C::ChgCity => copy!(city),
        C::ChgPhone => copy!(voice_phone),
        C::ChgRealName => copy!(alias),
        C::ChgPassword => copy!(password, password_changed_at),
        C::ChgHelp => copy!(settings.help_level),
        C::ChgNulls => copy!(settings.nulls),
        C::ChgWidth => copy!(settings.screen_width),
        C::ChgLength => copy!(settings.screen_height),
        C::ChgTabs => copy!(flags.raw_tabs),
        C::ChgMore => copy!(flags.more_prompt, flags.fs_reader),
        C::ChgVideo => copy!(settings.video, flags.rip, flags.fs_reader, flags.configured),
        C::ChgEditor => copy!(flags.line_editor),
        C::ChgClear => copy!(flags.clear_screen),
        C::ChgIbm => copy!(flags.ibm_chars, settings.utf8, flags.configured),
        C::ChgHotkeys => copy!(flags.hotkeys),
        C::ChgLanguage => copy!(settings.language),
        C::ChgUserlist => copy!(flags.hidden),
        C::ChgProtocol => copy!(settings.default_protocol),
        C::ChgFsr => copy!(flags.fs_reader, flags.more_prompt),
        C::ChgArchiver => copy!(settings.archiver),
        C::ChgRip => copy!(
            settings.video,
            flags.rip,
            flags.hotkeys,
            flags.fs_reader,
            flags.clear_screen,
            flags.more_prompt,
            flags.configured
        ),
        C::ChgCharset => copy!(settings.utf8, flags.configured),
        C::ChgColour => copy!(settings.colour_bits, flags.configured),
        _ => unreachable!("dispatcher only sends change commands"),
    }
}

fn number(value: &str, min: u8, max: u8) -> Result<u8, &'static str> {
    value
        .parse()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or("number is out of range")
}

fn bounded(value: &str, max: usize) -> Result<String, &'static str> {
    if value.chars().count() > max || value.chars().any(char::is_control) {
        return Err("invalid text");
    }
    Ok(value.to_owned())
}

pub(super) async fn ask<R, W>(
    displays: &LoginDisplays,
    io: &mut LoginIo<R, W>,
    label: &str,
) -> Result<String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        displays,
        StringId::SettingPrompt,
        &[Param::Text(label)],
        b"%s: ",
    )
    .await?;
    Ok(io.line(Echo::Normal).await?.trim().to_owned())
}

pub(super) async fn rejected<R, W>(
    displays: &LoginDisplays,
    io: &mut LoginIo<R, W>,
    reason: &str,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        displays,
        StringId::SettingRejected,
        &[Param::Text(reason)],
        b"\r\nChange rejected: %s\r\n",
    )
    .await
}

pub(super) async fn saved<R, W>(displays: &LoginDisplays, io: &mut LoginIo<R, W>) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(displays, StringId::SettingSaved, &[], b"\r\nSaved.\r\n")
        .await
}

async fn keys<R, W>(login: &Login, io: &mut LoginIo<R, W>, id: i64) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let displays = &login.displays;
    for fingerprint in login
        .database
        .read_async(move |db| ssh_keys::list(db, id))
        .await?
    {
        io.write(format!("{fingerprint}\r\n").as_bytes()).await?;
    }
    match ask(displays, io, "SSH keys [add/remove/Enter to exit]")
        .await?
        .to_ascii_lowercase()
        .as_str()
    {
        "" => return Ok(()),
        "add" => {
            io.prompt(
                displays,
                StringId::SettingPrompt,
                &[Param::Text("OpenSSH public key")],
                b"%s: ",
            )
            .await?;
            let line = io.long_line(Echo::Normal, 8192).await?;
            let Ok(key) = PublicKey::from_openssh(line.trim()) else {
                return rejected(displays, io, "invalid OpenSSH public key").await;
            };
            let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
            if !login
                .database
                .write_async(move |db| ssh_keys::add(db, id, &fingerprint))
                .await?
            {
                return rejected(displays, io, "key is already registered").await;
            }
        }
        "remove" => {
            let fingerprint = ask(displays, io, "SHA256 fingerprint").await?;
            if !login
                .database
                .write_async(move |db| ssh_keys::remove(db, id, &fingerprint))
                .await?
            {
                return rejected(displays, io, "key is not registered").await;
            }
        }
        _ => return rejected(displays, io, "unknown SSH key action").await,
    }
    saved(displays, io).await
}
