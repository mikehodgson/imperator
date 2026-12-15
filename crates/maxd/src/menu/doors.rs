use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use max_config::doors::{DoorDrop, DoorMode, DoorProfile, DoorShare, DosboxDoor};
use max_config::{
    DisplayFileKeyword, EventAction, EventActionKind, MaxCtlSettings, MenuCommand, SystemPath,
    Transport,
};
use max_display::language::StringId;
use max_door::dosbox;
use max_door::dropfile::{self, DoorIo, DropFile, Encoding, Format};
use max_door::runner::{self, Console, Limits, Outcome, Socket};
use max_store::users::{self, User};
use max_term::{ColourDepth, OutputCharset, VideoMode};
use max_xfer::{CommandValues, expand_door};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;

use crate::login::{Login, LoginIo};

use super::{Session, message_reader::screen_settings};

pub(super) struct Settings {
    profiles: Vec<DoorProfile>,
    actions: Vec<EventAction>,
    leaving: Option<String>,
    returning: Option<String>,
    temp: String,
    task: u8,
    nodes: Option<u16>,
}

impl Settings {
    pub(super) fn load(settings: &MaxCtlSettings) -> Result<Self> {
        let mut result = Self {
            profiles: settings.v4.doors.clone(),
            actions: settings.v4.event_actions.clone(),
            leaving: None,
            returning: None,
            temp: settings
                .system
                .paths
                .iter()
                .rev()
                .find_map(|(kind, path)| (*kind == SystemPath::Temp).then_some(path.as_str()))
                .unwrap_or("Temp")
                .to_owned(),
            task: settings.system.task,
            nodes: u16::try_from(settings.v4.nodes).ok(),
        };
        for (kind, target) in settings.session.iter().filter_map(max_config::doors::hook) {
            result.profile(target)?;
            match kind {
                DisplayFileKeyword::Leaving => result.leaving = Some(target.to_owned()),
                DisplayFileKeyword::Returning => result.returning = Some(target.to_owned()),
                _ => unreachable!("not a native door hook"),
            }
        }
        Ok(result)
    }

    fn profile(&self, arg: &str) -> Result<&DoorProfile> {
        let name = arg
            .strip_prefix('@')
            .context("door profile must start with @")?;
        self.profiles
            .iter()
            .find(|profile| profile.name.eq_ignore_ascii_case(name))
            .with_context(|| format!("unknown door profile {name:?}"))
    }

    fn command(&self, kind: MenuCommand, arg: &str) -> Result<DoorProfile> {
        if kind == MenuCommand::XternErlvl {
            let level = arg.parse::<u16>().ok();
            let action = self
                .actions
                .iter()
                .find(|action| {
                    level.map_or_else(
                        || action.name.eq_ignore_ascii_case(arg),
                        |level| level == action.errorlevel,
                    )
                })
                .with_context(|| format!("no event action maps to {arg:?}"))?;
            ensure!(
                !action.exclusive,
                "an active caller cannot run an exclusive event action"
            );
            let EventActionKind::Command { program, args } = &action.kind else {
                bail!("Xtern_Erlvl requires a shared command action");
            };
            return Ok(inline(action.name.clone(), program.clone(), args.clone()));
        }
        if arg.starts_with('@') {
            return self.profile(arg).cloned();
        }
        let mut text = b"\xef\xbb\xbf".to_vec();
        text.extend(arg.replace('_', " ").as_bytes());
        let mut tokens = max_config::lex(Path::new("Xtern"), &text)?
            .into_iter()
            .flatten();
        let program = tokens.next().context("missing door command")?.text;
        Ok(inline(
            String::new(),
            program,
            tokens.map(|token| token.text).collect(),
        ))
    }
}

fn inline(name: String, program: String, args: Vec<String>) -> DoorProfile {
    DoorProfile {
        name,
        program,
        args,
        mode: DoorMode::Stdio,
        drop: DoorDrop::None,
        share: Vec::new(),
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ProgramEndedCall {
    #[error("caller became idle while running an external program")]
    Idle,
    #[error("caller hung up while running an external program")]
    Hangup,
}

impl Session<'_> {
    pub(super) async fn run_door<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        kind: MenuCommand,
        arg: &str,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let result = async {
            let settings = &self.system.doors;
            let profile = settings.command(kind, arg)?;
            self.door_hook(
                login,
                io,
                user,
                DisplayFileKeyword::Leaving,
                settings.leaving.as_deref(),
            )
            .await?;
            let result = self.launch_door(login, io, user, &profile).await;
            if result
                .as_ref()
                .is_err_and(anyhow::Error::is::<ProgramEndedCall>)
            {
                return result;
            }
            if io
                .mex
                .deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                return result;
            }
            if result.is_ok() && kind == MenuCommand::XternChain {
                return result;
            }
            self.door_hook(
                login,
                io,
                user,
                DisplayFileKeyword::Returning,
                settings.returning.as_deref(),
            )
            .await?;
            result
        }
        .await;
        match result {
            Ok(()) => Ok(kind == MenuCommand::XternChain
                && io
                    .mex
                    .deadline
                    .is_none_or(|deadline| Instant::now() < deadline)),
            Err(error) if error.is::<ProgramEndedCall>() => Err(error),
            Err(error) => {
                tracing::warn!(command = kind.keyword(), error = %format_args!("{error:#}"), "external door failed");
                io.prompt(
                    &login.displays,
                    StringId::DoorFailed,
                    &[],
                    b"\r\nThe external program could not complete.\r\n",
                )
                .await?;
                Ok(false)
            }
        }
    }

    async fn door_hook<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        kind: DisplayFileKeyword,
        hook: Option<&str>,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        io.show(login, kind, Some(user)).await;
        if let Some(hook) = hook {
            let profile = self.system.doors.profile(hook)?;
            Box::pin(self.launch_door(login, io, user, profile)).await?;
        }
        Ok(())
    }

    async fn launch_door<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        profile: &DoorProfile,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        match &profile.mode {
            DoorMode::Dosbox(guest) => self
                .launch_dosbox(login, io, user, profile, guest)
                .await
                .with_context(|| format!("DOSBox-X profile {}", profile.name)),
            _ => self.launch_native(login, io, user, profile).await,
        }
    }

    async fn launch_native<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        profile: &DoorProfile,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let deadline = io
            .mex
            .deadline
            .context("missing authenticated call deadline")?;
        let limits = Limits {
            deadline,
            idle: Some(io.idle_timeout),
        };
        let transport = door_transport(io.transport);
        if profile.mode == DoorMode::Telnet
            && matches!(drop_format(profile.drop), Some(Format::Ini { .. }))
        {
            ensure!(
                transport.is_none_or(|link| link == dropfile::Transport::Telnet),
                "DOORDROP.INI Telnet mode requires a Telnet caller"
            );
        }
        let socket = if transport.is_some() && profile.mode != DoorMode::Stdio {
            Some(Socket::prepare(profile.mode == DoorMode::Telnet).await?)
        } else {
            None
        };
        let mode = socket.as_ref().map_or(
            if transport.is_none() {
                DoorIo::Local
            } else {
                DoorIo::Stdio
            },
            Socket::mode,
        );
        let paths = self.system.paths.clone();
        let program = profile.program.clone();
        let program =
            tokio::task::spawn_blocking(move || paths.resolve_existing(&program)).await??;
        #[cfg(windows)]
        ensure!(
            program
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")),
            "native door {} must be an .exe",
            program.display()
        );

        let remaining = deadline.saturating_duration_since(Instant::now());
        let mut values = self.command_values(login, user, remaining);
        if profile.share.contains(&DoorShare::RealName) {
            values.other.insert('r', user.name.clone());
        }
        if let DoorIo::Socket { handle, .. } = mode {
            values.handle = handle.to_string();
        }
        let mut command = Command::new(&program);
        if let Some(parent) = program.parent() {
            command.current_dir(parent);
        }
        command.env_remove("BBSDEV_DRP").env_remove("DOORDROP_INI");

        let term = terminal(io, user, socket.is_none());
        let size = term.size;
        let caller_encoding = term.caller_encoding.unwrap_or(term.encoding);
        let dropfile = self.drop_file(login, io, user, profile, mode).await?;
        if let Some(file) = &dropfile {
            file.configure(&mut command);
            if let Some(parent) = file.path().parent() {
                command.current_dir(parent);
            }
        }
        let path = dropfile
            .as_ref()
            .map(|file| file.path().to_str().context("drop path is not UTF-8"))
            .transpose()?;
        command.args(
            profile
                .args
                .iter()
                .map(|arg| expand_door(arg, &values, path)),
        );
        tracing::info!(door = %profile.name, program = %program.display(), "running native door");
        let _binary = io.control.as_ref().map(max_net::Control::binary_mode);
        let input = io.keys.raw_input();
        let outcome = if let Some(socket) = socket {
            Box::pin(socket.run(command, input, &mut io.writer, limits)).await?
        } else {
            let host = std::env::current_exe()?;
            Box::pin(runner::terminal(
                command,
                Console {
                    size,
                    windows_host: &host,
                    caller_encoding,
                },
                input,
                &mut io.writer,
                limits,
            ))
            .await?
        };
        door_outcome(&outcome, &program)
    }

    async fn launch_dosbox<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        profile: &DoorProfile,
        guest: &DosboxDoor,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        ensure!(
            io.transport != Transport::Local,
            "DOSBox-X doors require a remote caller"
        );
        let deadline = io
            .mex
            .deadline
            .context("missing authenticated call deadline")?;
        let mode = DoorIo::LegacyCom {
            port: guest.port,
            rate: dosbox::RATE,
            fossil: guest.fossil.is_some(),
        };
        let drop = self
            .drop_file(login, io, user, profile, mode)
            .await?
            .context("DOSBox-X requires a legacy drop file")?;
        let path = dosbox::guest_drop(&drop)?;
        let mut values = self.command_values(
            login,
            user,
            deadline.saturating_duration_since(Instant::now()),
        );
        values.speed = dosbox::RATE.get();
        if profile.share.contains(&DoorShare::RealName) {
            values.other.insert('r', user.name.clone());
        }
        let args = profile
            .args
            .iter()
            .map(|arg| expand_door(arg, &values, Some(&path)))
            .collect::<Vec<_>>();
        let paths = self.system.paths.clone();
        let temp = self.system.doors.temp.clone();
        let emulator = profile.program.clone();
        let guest = guest.clone();
        let (_drop, launch, emulator) = tokio::task::spawn_blocking(move || {
            let emulator = paths
                .resolve_existing(&emulator)
                .context("locate the configured DOSBox-X executable")?;
            let game = paths
                .resolve_existing(&guest.directory)
                .context("locate the DOS door's persistent data directory")?;
            let temp = paths.resolve_existing(&temp)?;
            ensure!(
                !game.starts_with(&temp) && !temp.starts_with(&game),
                "DOS door data must not overlap the node temporary directory"
            );
            let directory = max_paths::SysPath::new(&game)?;
            let program = directory
                .resolve_existing(&guest.program)
                .context("locate the configured DOS guest program")?;
            ensure!(program.is_file(), "the DOS guest program is not a file");
            let fossil = guest
                .fossil
                .as_deref()
                .map(|path| paths.resolve_existing(path))
                .transpose()
                .context("locate the configured guest WWIVFOSS executable")?;
            let launch = dosbox::Launch::prepare(
                dosbox::Guest {
                    emulator: &emulator,
                    game: &game,
                    fossil: fossil.as_deref(),
                    port: guest.port,
                    program: &guest.program,
                    args: &args,
                },
                &drop,
            )?;
            Ok::<_, anyhow::Error>((drop, launch, emulator))
        })
        .await??;
        tracing::info!(door = %profile.name, program = %emulator.display(), "running DOSBox-X door");
        let limits = Limits {
            deadline,
            idle: Some(io.idle_timeout),
        };
        let _binary = io.control.as_ref().map(max_net::Control::binary_mode);
        let outcome = launch
            .run(io.keys.raw_input(), &mut io.writer, limits)
            .await?;
        door_outcome(&outcome, &emulator)
    }

    async fn drop_file<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        profile: &DoorProfile,
        mode: DoorIo,
    ) -> Result<Option<DropFile>> {
        let Some(format) = drop_format(profile.drop) else {
            return Ok(None);
        };
        let user_id = user.id;
        let key = if matches!(format, Format::Bbsdev | Format::Ini { .. }) {
            login
                .database
                .read_async(move |db| users::door_key(db, user_id))
                .await?
        } else {
            String::new()
        };
        let now = Timestamp::now();
        let remaining = io
            .mex
            .deadline
            .context("missing authenticated call deadline")?
            .saturating_duration_since(Instant::now());
        let data = dropfile::Session {
            board: dropfile::Board {
                software: concat!("Maximus ", env!("CARGO_PKG_VERSION")),
                name: &self.system.bbs_name,
                sysop: &self.system.sysop_name,
                nodes: self.system.doors.nodes,
                qwk_id: Some(self.system.preferences.packet_id()),
                door_code: (!profile.name.is_empty()).then_some(&profile.name),
                door_name: None,
            },
            caller: self.door_caller(login, user, &key, io, profile)?,
            terminal: terminal(io, user, matches!(mode, DoorIo::Local | DoorIo::Stdio)),
            node: self.node,
            transport: door_transport(io.transport),
            now,
            zone: TimeZone::system(),
            deadline: Some(now.checked_add(SignedDuration::try_from(remaining)?)?),
            idle_limit: u32::try_from(io.idle_timeout.as_secs()).ok(),
            local_display: false,
        };
        let prepared = dropfile::Prepared::new(format, mode, &data)?;
        let paths = self.system.paths.clone();
        let temp = self.system.doors.temp.clone();
        let node = self.node;
        let file = tokio::task::spawn_blocking(move || {
            let path = paths.resolve(&temp)?.join(format!("node-{node}"));
            Ok::<_, anyhow::Error>(prepared.write(&path)?)
        })
        .await??;
        Ok(Some(file))
    }

    pub(super) fn command_values(
        &self,
        login: &Login,
        user: &User,
        remaining: Duration,
    ) -> CommandValues {
        let seconds = u32::try_from(remaining.as_secs()).unwrap_or(u32::MAX);
        let mut values = CommandValues {
            task: self.system.doors.task,
            // A network call has no serial baud rate; legacy templates receive zero.
            speed: 0,
            time_left: seconds / 60,
            ..CommandValues::default()
        };
        if let Some(area) = self.current_file_area(user) {
            values.download_path = legacy_dir(area.download.as_deref());
            values.upload_path = legacy_dir(area.upload.as_deref());
        }
        if let Some(file) = self.downloads.first() {
            values.first_file.clone_from(&file.name);
        }
        let messages = legacy_dir(
            self.accessible_area(user)
                .and_then(|area| area.path.as_deref()),
        );
        let short = if messages.chars().count() > 3 {
            messages.trim_end_matches(['\\', '/']).to_owned()
        } else {
            messages.clone()
        };
        values.other.extend([
            ('T', seconds.to_string()),
            ('n', display_name(login, user).to_owned()),
            ('N', self.system.bbs_name.clone()),
            ('S', self.system.sysop_name.clone()),
            (
                's',
                self.system
                    .sysop_name
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .into(),
            ),
            ('o', user.priv_level.to_string()),
            ('u', user.id.to_string()),
            ('M', messages),
            ('q', short),
        ]);
        values
    }

    fn door_caller<'a, R, W>(
        &self,
        login: &'a Login,
        user: &'a User,
        key: &'a str,
        io: &LoginIo<R, W>,
        profile: &DoorProfile,
    ) -> Result<dropfile::Caller<'a>> {
        let share = |field| profile.share.contains(&field);
        let birth_date = if share(DoorShare::BirthDate) {
            user.dob_year
                .zip(user.dob_month)
                .zip(user.dob_day)
                .and_then(|((y, m), d)| {
                    Date::new(y.try_into().ok()?, m.try_into().ok()?, d.try_into().ok()?).ok()
                })
        } else {
            None
        };
        Ok(dropfile::Caller {
            alias: display_name(login, user),
            number: user.id.try_into().context("negative caller record ID")?,
            key,
            access: user.priv_level,
            role: if self
                .system
                .sysop_level
                .is_some_and(|level| user.priv_level >= level)
            {
                dropfile::Role::Sysop
            } else {
                dropfile::Role::User
            },
            language: login.displays.language_tag(io.language),
            calls: user.stats.times_called,
            last_call: user.last_call_at.map(jiff::civil::DateTime::date),
            expires: user.expiry.date.map(jiff::civil::DateTime::date),
            disclosure: dropfile::Disclosure {
                real_name: share(DoorShare::RealName).then_some(&user.name),
                location: share(DoorShare::Location).then_some(&user.city),
                birth_date,
                gender: match (share(DoorShare::Gender), user.sex) {
                    (true, 1) => Some("M"),
                    (true, 2) => Some("F"),
                    _ => None,
                },
                ip: (share(DoorShare::Ip) && !io.local).then_some(io.peer),
            },
            preferences: dropfile::Preferences {
                pause: Some(user.flags.more_prompt),
                expert: Some(user.settings.help_level == 2),
                pageable: Some(!user.flags.chat_unavailable),
                quiet: Some(user.flags.hidden),
            },
        })
    }
}

fn display_name<'a>(login: &Login, user: &'a User) -> &'a str {
    if login.aliases {
        user.alias.as_deref().unwrap_or(&user.name)
    } else {
        &user.name
    }
}

fn legacy_dir(path: Option<&str>) -> String {
    let Some(path) = path.filter(|path| !path.is_empty()) else {
        return String::new();
    };
    if path.ends_with(['\\', '/', ':']) {
        path.to_owned()
    } else {
        format!("{path}{}", std::path::MAIN_SEPARATOR)
    }
}

fn drop_format(drop: DoorDrop) -> Option<Format> {
    Some(match drop {
        DoorDrop::None => return None,
        DoorDrop::DoorSys => Format::DoorSys,
        DoorDrop::Dorinfo => Format::Dorinfo,
        DoorDrop::Chain => Format::Chain,
        DoorDrop::Door32 => Format::Door32,
        DoorDrop::Bbsdev => Format::Bbsdev,
        DoorDrop::Ini | DoorDrop::IniUtf8 => Format::Ini {
            utf8: drop == DoorDrop::IniUtf8,
        },
    })
}

fn door_transport(transport: Transport) -> Option<dropfile::Transport> {
    match transport {
        Transport::Local => None,
        Transport::Telnet => Some(dropfile::Transport::Telnet),
        Transport::RLogin => Some(dropfile::Transport::Rlogin),
        Transport::Ssh => Some(dropfile::Transport::Ssh),
    }
}

fn door_outcome(outcome: &Outcome, program: &Path) -> Result<()> {
    match outcome {
        Outcome::Exit(status) if status.success() => Ok(()),
        Outcome::Exit(status) => bail!("{} exited with {status}", program.display()),
        Outcome::Idle => Err(ProgramEndedCall::Idle.into()),
        Outcome::Hangup => Err(ProgramEndedCall::Hangup.into()),
        Outcome::Deadline => Ok(()),
    }
}

fn terminal<'a, R, W>(io: &'a LoginIo<R, W>, user: &User, console: bool) -> dropfile::Terminal<'a> {
    let screen = screen_settings(user, io.caps.screen_size);
    let caller = match io.charset {
        OutputCharset::Cp437 => Encoding::Cp437,
        OutputCharset::Utf8 => Encoding::Utf8,
    };
    let encoding = if cfg!(windows) && console {
        Encoding::Utf8
    } else {
        caller
    };
    dropfile::Terminal {
        size: (screen.width, screen.length),
        video: if io.caps.rip.is_some() {
            dropfile::Video::Rip
        } else {
            match io.caps.video_mode() {
                VideoMode::Tty => dropfile::Video::Tty,
                VideoMode::Ansi => dropfile::Video::Ansi,
                VideoMode::Avatar => dropfile::Video::Avatar,
            }
        },
        encoding,
        caller_encoding: (caller != encoding).then_some(caller),
        name: io.caps.name.as_deref(),
        cterm: None,
        rip: io.caps.rip.as_deref(),
        colors: io.caps.ansi.then_some(match io.caps.colour_depth {
            ColourDepth::Classic16 => 16,
            ColourDepth::Indexed256 => 256,
            ColourDepth::TrueColor => 1 << 24,
        }),
        bright_bg: io.caps.ice_colour,
        font_select: io.caps.font_selection,
    }
}
