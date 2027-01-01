//! Account lookup and the caller-facing login dialogue.

use std::collections::HashSet;
use std::io::{self, Read as _};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use imp_config::{AccessDefinitions, DisplayFileKeyword, MaxCtlSettings, SessionKeyword};
use imp_core::charset::{Charset, ControlMode};
use imp_core::syslog::{Priority, SysLog, SysLogOptions};
use imp_display::language::{Param, StringId};
use imp_net::{Gate, RemoteUser, SshMethod};
use imp_paths::{PathError, SysPath};
use imp_store::Database;
use imp_store::users::{self, User};
use imp_term::{
    Capabilities, ColourDepth, Echo, KeyReader, LineOptions, LineOutcome, OutputCharset, Terminal,
};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;

use crate::{application::Application, call::CallLimits, login_display::LoginDisplays};

const RETRIES: i64 = 5;
const MAX_NAME: usize = 35;
const INPUT_LIMIT: usize = 256;
const NAME_FILE_LIMIT: u64 = 256 * 1024;

pub(crate) struct Login {
    pub(crate) displays: LoginDisplays,
    pub(crate) database: Database,
    pub(crate) time_limit: Duration,
    pub(crate) limits: CallLimits,
    pub(crate) chat: Arc<crate::chat::ChatHub>,
    pub(crate) log_path: Option<std::path::PathBuf>,
    pub(crate) menus: crate::menu::Menus,
    pub(crate) mex_static: imp_session::mex::misc::StaticData,
    log: Option<Arc<SysLog>>,
    pub(crate) journal: crate::journal::Journal,
    names: NamePolicy,
    single: bool,
    pub(crate) aliases: bool,
    auto: AutoLogin,
    application: Application,
}

struct AutoLogin {
    ssh: bool,
}

impl Login {
    pub(crate) fn system_log(&self) -> Option<Arc<SysLog>> {
        self.log.clone()
    }

    pub(crate) async fn new(
        config: &imp_config::SystemConfig,
        settings: &MaxCtlSettings,
        paths: SysPath,
        database: Database,
    ) -> Result<Self> {
        if settings.v4.rlogin_auto_login {
            tracing::warn!(
                "RLogin AutoLogin is ignored because the RLogin server-user field is unauthenticated"
            );
        }
        let access =
            AccessDefinitions::parse(config).map_err(|error| crate::diagnostic_error(&error))?;
        let application = Application::new(settings, &access)?;
        let menus = crate::menu::Menus::load(config, settings, paths.clone(), &access)?;
        menus.flush_echo_toss(&database).await;
        let displays = LoginDisplays::new(config, settings, paths.clone(), &access).await?;
        let mode = settings.system.log_mode.into();
        let log_name = settings.system.log_file.clone();
        let task = settings.system.task;
        let actions = settings.v4.event_actions.clone();
        let (names, log, log_path, limits) = tokio::task::spawn_blocking(move || {
            let names = NamePolicy::load(&paths)?;
            let log_path = log_name
                .map(|name| -> Result<_> { paths.resolve(&name).context("invalid Log File path") })
                .transpose()?;
            let log = log_path
                .as_ref()
                .map(|path| -> Result<_> {
                    Ok(Arc::new(SysLog::open(
                        path,
                        SysLogOptions {
                            mode,
                            ..SysLogOptions::default()
                        },
                    )?))
                })
                .transpose()?;
            let schedule = crate::schedule::Schedule::load(&paths, task, &actions)?;
            let limits = CallLimits::new(access, schedule);
            Ok::<_, anyhow::Error>((names, log, log_path, limits))
        })
        .await??;
        Ok(Self {
            displays,
            database,
            time_limit: Duration::from_secs(u64::from(settings.logon_time_limit_minutes) * 60),
            limits,
            chat: Arc::default(),
            log_path,
            menus,
            mex_static: imp_session::mex::misc::StaticData::default(),
            journal: crate::journal::Journal::start(log.clone()),
            log,
            names,
            single: has_setting(settings, &SessionKeyword::Single, None),
            aliases: has_setting(settings, &SessionKeyword::Alias, Some("system")),
            auto: AutoLogin {
                ssh: settings.v4.ssh_auto_login,
            },
            application,
        })
    }

    pub(crate) async fn authenticate<R, W>(
        &self,
        io: &mut LoginIo<R, W>,
        peer: IpAddr,
        gate: &Gate,
        remote_user: Option<&RemoteUser>,
    ) -> Result<Option<User>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        if let Some(user) = self.transport_account(remote_user).await? {
            return Ok(Some(user));
        }
        let initial = match remote_user {
            Some(RemoteUser::RLogin { server_user, .. }) if valid_login_input(server_user) => {
                normalize_name(server_user)
            }
            _ => String::new(),
        };
        self.interactive(io, peer, gate, initial).await
    }

    async fn transport_account(&self, remote_user: Option<&RemoteUser>) -> Result<Option<User>> {
        match remote_user {
            Some(RemoteUser::Ssh {
                user,
                method: SshMethod::Password { account } | SshMethod::PublicKey { account, .. },
            }) if self.auto.ssh => {
                let active = self.lookup(user).await?.filter(|user| user.id == *account);
                active
                    .map(Some)
                    .context("authenticated SSH account is no longer available")
            }
            _ => Ok(None),
        }
    }

    async fn interactive<R, W>(
        &self,
        io: &mut LoginIo<R, W>,
        peer: IpAddr,
        gate: &Gate,
        initial: String,
    ) -> Result<Option<User>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let suffix = if self.aliases {
            String::from_utf8_lossy(&self.displays.text(
                StringId::AliasSuffix,
                &[],
                b" or alias",
                &Capabilities::default(),
                OutputCharset::Utf8,
            )?)
            .into_owned()
        } else {
            String::new()
        };
        let parameters = [Param::Text(&suffix)];
        io.prompt(
            &self.displays,
            StringId::FirstName,
            &parameters,
            b"Name%s: ",
        )
        .await?;
        let mut name = normalize_name(&io.line_with_initial(Echo::Normal, initial).await?);
        if name.is_empty() {
            return Ok(None);
        }
        let mut user = self.lookup(&name).await?;
        if user.is_none() && !self.single && !name.contains(' ') && valid_name(&name) {
            io.prompt(
                &self.displays,
                StringId::LastName,
                &parameters,
                b"Last name%s: ",
            )
            .await?;
            let last = normalize_name(&io.line(Echo::Normal).await?);
            if !last.is_empty() {
                name.push(' ');
                name.push_str(&last);
                user = self.lookup(&name).await?;
            }
        }

        if let Some(user) = user {
            self.log_attempt(
                io,
                StringId::LogCalling,
                &[Param::Text(&name)],
                b"+Login requested by %s",
            )
            .await?;
            return self.password(io, user, peer, gate).await;
        }
        if !self.allows_name(&name) {
            self.log_attempt(io, StringId::LogBadName, &[], b"!Rejected caller name")
                .await?;
            io.prompt(
                &self.displays,
                StringId::InvalidName,
                &[],
                b"That name is not allowed.\r\n",
            )
            .await?;
            return Ok(None);
        }

        self.log_attempt(
            io,
            StringId::LogUnknownName,
            &[Param::Text(&name)],
            b"!No account for %s",
        )
        .await?;
        io.show(self, DisplayFileKeyword::NotFound, None).await;
        io.prompt(
            &self.displays,
            StringId::NoAccount,
            &[],
            b"No account with that name.\r\n",
        )
        .await?;
        self.application.apply(self, io, name).await
    }

    pub(crate) fn allows_name(&self, name: &str) -> bool {
        valid_name(name) && self.names.allowed(name)
    }

    pub(crate) async fn lookup(&self, name: &str) -> Result<Option<User>> {
        if !valid_login_input(name) {
            return Ok(None);
        }
        let name = name.to_owned();
        Ok(self
            .database
            .read_async(move |db| users::find_by_login(db, &name))
            .await?
            .filter(|user| !user.is_deleted()))
    }

    async fn password<R, W>(
        &self,
        io: &mut LoginIo<R, W>,
        user: User,
        peer: IpAddr,
        gate: &Gate,
    ) -> Result<Option<User>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        for attempt in 1..=RETRIES {
            io.prompt(&self.displays, StringId::Password, &[], b"Password: ")
                .await?;
            let secret = io.line(Echo::Mask('.')).await?;
            let db = self.database.clone();
            let name = user.name.clone();
            let result =
                tokio::task::spawn_blocking(move || users::authenticate(&db, &name, &secret))
                    .await??;
            if let Some(user) = result
                .filter(|verified| verified.id == user.id && verified.created_at == user.created_at)
            {
                gate.record_success(peer);
                return Ok(Some(user));
            }
            // Queued before the failure is counted, so it precedes any ban.
            self.journal.log(
                Priority::Critical,
                format!(
                    "Incorrect password for {} (attempt {attempt}) [{}]",
                    user.name,
                    attempt_context(io.mex.node, io.transport, io.peer)
                ),
            );
            if gate.record_failure(peer, Instant::now()).is_some() || attempt == RETRIES {
                break;
            }
            io.prompt(
                &self.displays,
                StringId::WrongPassword,
                &[Param::Int(attempt)],
                b"Incorrect password (attempt %d).\r\n",
            )
            .await?;
        }
        // Logged first: a ban cancels this session at its next await.
        self.log_attempt(
            io,
            StringId::LogInvalidPassword,
            &[],
            b"!Password retry limit reached",
        )
        .await?;
        let id = user.id;
        self.database
            .write_async(move |db| users::mark_failed_login(db, id))
            .await?;
        io.prompt(
            &self.displays,
            StringId::InvalidPassword,
            &[],
            b"Password retry limit reached.\r\n",
        )
        .await?;
        io.show(self, DisplayFileKeyword::BadLogon, Some(&user))
            .await;
        Ok(None)
    }

    pub(crate) async fn log(
        &self,
        id: StringId,
        params: &[Param<'_>],
        fallback: &[u8],
    ) -> Result<()> {
        self.log_with_context(id, params, fallback, None).await
    }

    async fn log_attempt<R, W>(
        &self,
        io: &LoginIo<R, W>,
        id: StringId,
        params: &[Param<'_>],
        fallback: &[u8],
    ) -> Result<()> {
        let context = attempt_context(io.mex.node, io.transport, io.peer);
        self.log_with_context(id, params, fallback, Some(&context))
            .await
    }

    async fn log_with_context(
        &self,
        id: StringId,
        params: &[Param<'_>],
        fallback: &[u8],
        context: Option<&str>,
    ) -> Result<()> {
        let Some(log) = self.log.clone() else {
            return Ok(());
        };
        let bytes = self.displays.text(
            id,
            params,
            fallback,
            &Capabilities::default(),
            OutputCharset::Utf8,
        )?;
        let text = std::str::from_utf8(&bytes)?.trim_start_matches('>');
        let (priority, text) = text
            .chars()
            .next()
            .and_then(Priority::from_char)
            .map_or((Priority::Important, text), |priority| {
                (priority, &text[1..])
            });
        let mut line: String = text.chars().filter(|ch| !ch.is_control()).collect();
        if let Some(context) = context {
            line.push_str(" [");
            line.push_str(context);
            line.push(']');
        }
        tokio::task::spawn_blocking(move || log.log(priority, line.trim_start())).await??;
        Ok(())
    }
}

pub(crate) fn attempt_context(node: u16, transport: imp_config::Transport, peer: IpAddr) -> String {
    format!("node {node}, {}, {peer}", crate::transport_name(transport))
}

pub(crate) fn has_setting(
    settings: &MaxCtlSettings,
    kind: &SessionKeyword,
    first: Option<&str>,
) -> bool {
    settings.session.iter().any(|entry| {
        &entry.keyword == kind
            && first.is_none_or(|word| {
                entry
                    .arguments
                    .first()
                    .is_some_and(|argument| argument.is_keyword(word))
            })
    })
}

pub(crate) struct LoginIo<R, W> {
    pub(crate) mex: crate::mex::State,
    pub(crate) local: bool,
    pub(crate) transport: imp_config::Transport,
    pub(crate) peer: IpAddr,
    pub(crate) idle_timeout: Duration,
    pub(crate) keys: KeyReader<R>,
    pub(crate) writer: W,
    pub(crate) rip_assets_sent: HashSet<String>,
    pub(crate) caps: Capabilities,
    pub(crate) detected: Capabilities,
    pub(crate) charset: OutputCharset,
    pub(crate) language: u8,
    pub(crate) control: Option<imp_net::Control>,
    pub(crate) broadcasts: tokio::sync::mpsc::Receiver<String>,
    pub(crate) snoop: Arc<crate::snoop::Tap>,
}

impl<R, W> LoginIo<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    pub(crate) async fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writer.write_all(bytes).await?;
        self.writer.flush().await
    }

    pub(crate) async fn prompt(
        &mut self,
        displays: &LoginDisplays,
        id: StringId,
        params: &[Param<'_>],
        fallback: &[u8],
    ) -> Result<()> {
        let bytes = displays.text_selected(
            id,
            params,
            fallback,
            &self.caps,
            self.charset,
            self.language,
        )?;
        Ok(self.write(&bytes).await?)
    }

    pub(crate) async fn line(&mut self, echo: Echo) -> Result<String> {
        self.line_with_initial(echo, String::new()).await
    }

    async fn line_with_initial(&mut self, echo: Echo, initial: String) -> Result<String> {
        self.read_line(echo, initial, INPUT_LIMIT).await
    }

    pub(crate) async fn long_line(&mut self, echo: Echo, limit: usize) -> Result<String> {
        self.read_line(echo, String::new(), limit).await
    }

    async fn read_line(&mut self, echo: Echo, initial: String, limit: usize) -> Result<String> {
        let mut options = LineOptions::new(limit);
        options.echo = echo;
        options.initial = initial;
        let mut terminal = Terminal::new(&mut self.writer, self.caps.video_mode(), self.charset);
        match imp_term::read_line(&mut self.keys, &mut terminal, options).await? {
            LineOutcome::Done(line) if line.chars().count() < limit => Ok(line),
            LineOutcome::Done(_) => anyhow::bail!("session input exceeds the line limit"),
            _ => anyhow::bail!("unexpected line editor outcome"),
        }
    }

    pub(crate) async fn apply_terminal(&mut self, user: &User) -> io::Result<()> {
        self.language = user.settings.language;
        if self.local || !user.flags.configured {
            return Ok(());
        }
        if user.settings.video != 3 && self.caps.rip.take().is_some() {
            self.write(imp_term::rip::RIP_RESET.as_bytes()).await?;
        }
        self.caps.avatar = user.settings.video == 2;
        if user.settings.video < 3 {
            self.caps.ansi = user.settings.video == 1;
        }
        if let Some(utf8) = user.settings.utf8 {
            self.charset = if utf8 {
                OutputCharset::Utf8
            } else {
                OutputCharset::Cp437
            };
            self.keys.set_charset(self.charset);
        } else {
            self.charset = if self.detected.utf8 == Some(true) {
                OutputCharset::Utf8
            } else {
                OutputCharset::Cp437
            };
            self.keys.set_charset(self.charset);
        }
        self.caps.colour_depth = match user.settings.colour_bits {
            Some(4) => ColourDepth::Classic16,
            Some(8) => ColourDepth::Indexed256,
            Some(24) => ColourDepth::TrueColor,
            _ => self.detected.colour_depth,
        };
        self.snoop.format(self.charset, self.caps.video_mode());
        Ok(())
    }

    pub(crate) async fn show(
        &mut self,
        login: &Login,
        kind: DisplayFileKeyword,
        user: Option<&User>,
    ) -> bool {
        match login.displays.show(login, kind, self, user).await {
            Ok(shown) => shown,
            Err(error) => {
                tracing::warn!(?kind, %error, "could not show session display");
                false
            }
        }
    }
}

pub(crate) fn normalize_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn valid_login_input(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= MAX_NAME && !name.chars().any(char::is_control)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME
        && name.chars().any(char::is_alphanumeric)
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '\'' | '-' | '.'))
}

#[derive(Default)]
struct NamePolicy {
    bad_words: Vec<String>,
    shorthands: Vec<String>,
}

impl NamePolicy {
    fn load(paths: &SysPath) -> Result<Self> {
        let bad = optional_text(paths, "baduser.bbs")?;
        let names = optional_text(paths, "names.max")?;
        Ok(Self {
            bad_words: bad
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with(';'))
                .map(str::to_lowercase)
                .collect(),
            shorthands: names
                .lines()
                .map(str::trim)
                .filter(|line| !line.starts_with(';'))
                .filter_map(|line| {
                    let first = line.trim_start_matches('*').split(',').next()?.trim();
                    (!first.is_empty()).then(|| first.to_lowercase())
                })
                .take_while(|word| word != "end")
                .collect(),
        })
    }

    fn allowed(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        !self.shorthands.contains(&name)
            && !self.bad_words.iter().any(|entry| {
                if let Some(substring) = entry.strip_prefix('~') {
                    !substring.is_empty() && name.contains(substring)
                } else {
                    *entry == name || name.split_whitespace().any(|word| word == entry)
                }
            })
    }
}

fn optional_text(paths: &SysPath, name: &str) -> Result<String> {
    let path = match paths.resolve_existing(name) {
        Ok(path) => path,
        Err(PathError::NotFound(_)) => return Ok(String::new()),
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(path.metadata()?.is_file(), "{name} must be a regular file");
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(NAME_FILE_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= NAME_FILE_LIMIT,
        "{name} exceeds {NAME_FILE_LIMIT} bytes"
    );
    let end = bytes
        .iter()
        .position(|byte| *byte == 0x1a)
        .unwrap_or(bytes.len());
    Ok(Charset::Cp437.decode(&bytes[..end], ControlMode::Text)?)
}
