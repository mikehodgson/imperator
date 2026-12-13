//! New-user enrolment using the same display and line-input layers as login.

use anyhow::{Context, Result};
use jiff::ZonedDateTime;
use max_config::{AccessDefinitions, DisplayFileKeyword, MaxCtlSettings, SessionKeyword};
use max_display::language::{Param, StringId};
use max_store::password::PasswordHash;
use max_store::users::{self, User};
use max_term::{ColourDepth, Echo, OutputCharset, VideoMode};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo, has_setting, normalize_name};

pub(crate) struct Application {
    level: Option<u16>,
    ask_alias: bool,
    ask_real: bool,
    ask_phone: bool,
}

impl Application {
    pub(crate) fn new(settings: &MaxCtlSettings, access: &AccessDefinitions) -> Result<Self> {
        let level = if has_setting(settings, &SessionKeyword::Logon, Some("preregistered")) {
            None
        } else {
            let entry = settings.session.iter().rev().find(|entry| {
                entry.keyword == SessionKeyword::Logon
                    && entry
                        .arguments
                        .first()
                        .is_some_and(|word| word.is_keyword("level"))
            });
            Some(if let Some(entry) = entry {
                let name = &entry
                    .arguments
                    .get(1)
                    .context("Logon Level requires a class")?
                    .text;
                let class = access.classes.iter().find(|class| {
                    class.name.eq_ignore_ascii_case(name)
                        || class
                            .alias
                            .as_ref()
                            .is_some_and(|alias| alias.eq_ignore_ascii_case(name))
                });
                class
                    .map(|class| class.level)
                    .or_else(|| name.parse().ok())
                    .with_context(|| format!("unknown Logon Level `{name}`"))?
            } else {
                0
            })
        };
        Ok(Self {
            level,
            ask_alias: has_setting(settings, &SessionKeyword::Ask, Some("alias")),
            ask_real: has_setting(settings, &SessionKeyword::Ask, Some("real")),
            ask_phone: has_setting(settings, &SessionKeyword::Ask, Some("phone")),
        })
    }

    pub(crate) async fn apply<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        name: String,
    ) -> Result<Option<User>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let displays = &login.displays;
        let Some(level) = self.level else {
            if !io
                .show(displays, DisplayFileKeyword::Application, None)
                .await
            {
                io.prompt(
                    displays,
                    StringId::PrivateSystem,
                    &[],
                    b"Registration is closed.\r\n",
                )
                .await?;
            }
            return Ok(None);
        };
        io.prompt(
            displays,
            StringId::ConfirmApplication,
            &[Param::Text(&name)],
            b"Apply for an account as %s? [y/N] ",
        )
        .await?;
        if !matches!(
            io.line(Echo::Normal)
                .await?
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "y" | "yes"
        ) {
            return Ok(None);
        }
        login
            .log(StringId::LogApplication, &[], b":New caller application")
            .await?;
        io.show(displays, DisplayFileKeyword::Application, None)
            .await;

        let (name, alias) = if login.aliases && self.ask_real {
            io.prompt(displays, StringId::RealName, &[], b"Real name: ")
                .await?;
            let real = normalize_name(&io.line(Echo::Normal).await?);
            (real, Some(name))
        } else if self.ask_alias {
            io.prompt(displays, StringId::Handle, &[], b"Alias (optional): ")
                .await?;
            let alias = normalize_name(&io.line(Echo::Normal).await?);
            (name, (!alias.is_empty()).then_some(alias))
        } else {
            (name, None)
        };
        if !login.allows_name(&name) || alias.as_ref().is_some_and(|name| !login.allows_name(name))
        {
            io.prompt(
                displays,
                StringId::InvalidName,
                &[],
                b"That name is not allowed.\r\n",
            )
            .await?;
            return Ok(None);
        }

        io.prompt(displays, StringId::City, &[], b"City or location: ")
            .await?;
        let city = io.line(Echo::Normal).await?.trim().to_owned();
        let (voice, data) = self.phones(login, io).await?;
        io.show(displays, DisplayFileKeyword::NewUser1, None).await;
        let hashed = new_password(&login.displays, io).await?;
        let mut user = User::new(name, hashed, ZonedDateTime::now().datetime());
        user.alias = alias;
        user.city = city;
        user.voice_phone = voice;
        user.data_phone = data;
        user.priv_level = level;
        choose_terminal(login, io, &mut user).await?;
        let stored = user.clone();
        match login
            .database
            .write_async(move |db| users::insert(db, &stored))
            .await
        {
            Ok(id) => user.id = id,
            Err(max_store::Error::Conflict { .. }) => {
                io.prompt(
                    displays,
                    StringId::NameTaken,
                    &[],
                    b"The name or alias is already in use.\r\n",
                )
                .await?;
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        }
        io.show(displays, DisplayFileKeyword::NewUser2, Some(&user))
            .await;
        Ok(Some(user))
    }

    async fn phones<R, W>(&self, login: &Login, io: &mut LoginIo<R, W>) -> Result<(String, String)>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        if !self.ask_phone {
            return Ok((String::new(), String::new()));
        }
        let displays = &login.displays;
        io.prompt(displays, StringId::Phone, &[], b"Voice phone (optional): ")
            .await?;
        let voice = io.line(Echo::Normal).await?.trim().to_owned();
        io.prompt(
            displays,
            StringId::DataPhone,
            &[],
            b"Data phone (optional): ",
        )
        .await?;
        Ok((voice, io.line(Echo::Normal).await?.trim().to_owned()))
    }
}

pub(crate) async fn new_password<R, W>(
    displays: &crate::login_display::LoginDisplays,
    io: &mut LoginIo<R, W>,
) -> Result<PasswordHash>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    loop {
        io.prompt(
            displays,
            StringId::CreatePassword,
            &[],
            b"Choose a password: ",
        )
        .await?;
        let password = io.line(Echo::Mask('.')).await?;
        if !(8..=128).contains(&password.chars().count()) {
            io.prompt(
                displays,
                StringId::WeakPassword,
                &[],
                b"Use 8 to 128 characters.\r\n",
            )
            .await?;
            continue;
        }
        io.prompt(
            displays,
            StringId::RepeatPassword,
            &[],
            b"Repeat the password: ",
        )
        .await?;
        if password == io.line(Echo::Mask('.')).await? {
            return Ok(tokio::task::spawn_blocking(move || PasswordHash::hash(&password)).await??);
        }
        io.prompt(
            displays,
            StringId::PasswordMismatch,
            &[],
            b"The passwords did not match.\r\n",
        )
        .await?;
    }
}

async fn choose_terminal<R, W>(login: &Login, io: &mut LoginIo<R, W>, user: &mut User) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let displays = &login.displays;
    let detected = if io.caps.rip.is_some() {
        (3, "RIP")
    } else {
        match io.caps.video_mode() {
            VideoMode::Tty => (0, "TTY"),
            VideoMode::Ansi => (1, "ANSI"),
            VideoMode::Avatar => (2, "AVATAR"),
        }
    };
    user.settings.video = loop {
        io.prompt(
            displays,
            StringId::ChooseVideo,
            &[Param::Text(detected.1)],
            b"Video [TTY/ANSI/AVATAR, Enter for %s]: ",
        )
        .await?;
        match io
            .line(Echo::Normal)
            .await?
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "" => break detected.0,
            "tty" => break 0,
            "ansi" => break 1,
            "avatar" => break 2,
            "rip" if detected.0 == 3 => break 3,
            _ => invalid_choice(login, io).await?,
        }
    };
    let detected = if io.charset == OutputCharset::Utf8 {
        "UTF-8"
    } else {
        "CP437"
    };
    user.settings.utf8 = loop {
        io.prompt(
            displays,
            StringId::ChooseCharset,
            &[Param::Text(detected)],
            b"Charset [CP437/UTF-8, Enter for %s]: ",
        )
        .await?;
        match io
            .line(Echo::Normal)
            .await?
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "" => break None,
            "cp437" => break Some(false),
            "utf8" | "utf-8" => break Some(true),
            _ => invalid_choice(login, io).await?,
        }
    };
    if matches!(user.settings.video, 1 | 3) {
        let detected = match io.caps.colour_depth {
            ColourDepth::Classic16 => "16",
            ColourDepth::Indexed256 => "256",
            ColourDepth::TrueColor => "24-bit",
        };
        user.settings.colour_bits = loop {
            io.prompt(
                displays,
                StringId::ChooseColour,
                &[Param::Text(detected)],
                b"Colours [16/256/24-bit, Enter for %s]: ",
            )
            .await?;
            match io
                .line(Echo::Normal)
                .await?
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "" => break None,
                "16" => break Some(4),
                "256" => break Some(8),
                "24" | "24-bit" | "truecolor" => break Some(24),
                _ => invalid_choice(login, io).await?,
            }
        };
    }
    if let Some((rows, columns)) = io.caps.screen_size {
        user.settings.screen_height = u8::try_from(rows).unwrap_or(u8::MAX);
        user.settings.screen_width = u8::try_from(columns).unwrap_or(u8::MAX);
    }
    user.flags.configured = true;
    user.flags.rip = user.settings.video == 3;
    user.flags.ibm_chars = true;
    io.apply_terminal(user).await?;
    Ok(())
}

async fn invalid_choice<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        StringId::InvalidChoice,
        &[],
        b"Choose one of the listed options.\r\n",
    )
    .await
}
