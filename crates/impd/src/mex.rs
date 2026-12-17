//! Deadline-bound bridge between blocking MEX workers and the caller's async I/O.

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, PoisonError, mpsc as sync},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use imp_core::charset::{Charset, ControlMode};
use imp_mex::{HostCall, Intrinsics, Limits, Program, Vm, VmError};
use imp_session::mex::{
    SessionGlobals, extensions, files::FileIntrinsics, misc, scalars, services, terminal,
};
use imp_store::users::{self, User};
use imp_term::{Echo, Key, LineOptions, LineOutcome, Terminal, avatar::AvatarTranslator};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
    time::Instant,
};

use crate::{
    login::{Login, LoginIo},
    menu::Session,
};

pub(crate) struct State {
    pub(crate) node: u16,
    pub(crate) authenticated: Option<i64>,
    pub(crate) deadline: Option<Instant>,
    pub(crate) time: Option<crate::call::SharedTime>,
    started: Instant,
    depth: u8,
    budget: Option<Instant>,
    dirty: bool,
    pub(crate) logoff: bool,
}

impl State {
    pub(crate) fn new(node: u16, deadline: Option<Instant>) -> Self {
        Self {
            node,
            authenticated: None,
            deadline,
            time: None,
            started: Instant::now(),
            depth: 0,
            budget: None,
            dirty: false,
            logoff: false,
        }
    }
}

enum Request {
    Terminal(terminal::Request),
    Misc(misc::Request),
}
enum Response {
    Terminal(terminal::Response),
    Misc(misc::Response),
}
struct Envelope {
    request: Request,
    deadline: Instant,
    reply: sync::SyncSender<Result<Response, VmError>>,
}

#[derive(Clone)]
struct Endpoint(mpsc::Sender<Envelope>);

impl Endpoint {
    fn exchange(&self, request: Request, remaining: Duration) -> Result<Response, VmError> {
        let deadline = Instant::now() + remaining;
        let (reply, received) = sync::sync_channel(1);
        self.0
            .try_send(Envelope {
                request,
                deadline,
                reply,
            })
            .map_err(|_| VmError::Host("session endpoint closed or full".into()))?;
        received
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|error| match error {
                sync::RecvTimeoutError::Timeout => VmError::TimeLimit,
                sync::RecvTimeoutError::Disconnected => {
                    VmError::Host("session endpoint closed".into())
                }
            })?
    }
}

impl terminal::Terminal for Endpoint {
    fn request(
        &mut self,
        request: terminal::Request,
        remaining: Duration,
    ) -> Result<terminal::Response, VmError> {
        match self.exchange(Request::Terminal(request), remaining)? {
            Response::Terminal(response) => Ok(response),
            Response::Misc(_) => Err(VmError::Arguments),
        }
    }
}
impl misc::Services for Endpoint {
    fn request(
        &mut self,
        request: misc::Request,
        remaining: Duration,
    ) -> Result<misc::Response, VmError> {
        match self.exchange(Request::Misc(request), remaining)? {
            Response::Misc(response) => Ok(response),
            Response::Terminal(_) => Err(VmError::Arguments),
        }
    }
}

struct Host {
    terminal: terminal::TerminalIntrinsics<Endpoint>,
    misc: misc::MiscIntrinsics<Endpoint>,
    files: FileIntrinsics,
    services: Option<services::Services>,
    caps: imp_term::Capabilities,
    authenticated: bool,
    has_messages: bool,
    time: Option<crate::call::SharedTime>,
}

impl Intrinsics for Host {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        self.has_messages |= call.global_reference("msg", 14)?.is_some();
        if matches!(name, "msg_area" | "file_area") {
            let command = if name == "msg_area" {
                imp_config::MenuCommand::MsgArea
            } else {
                imp_config::MenuCommand::FileArea
            };
            let remaining = call.remaining_time().ok_or(VmError::TimeLimit)?;
            match self.terminal.terminal.exchange(
                Request::Terminal(terminal::Request::Menu {
                    command: command.code(),
                    arguments: Vec::new(),
                }),
                remaining,
            )? {
                Response::Terminal(terminal::Response::Done) => {}
                _ => return Err(VmError::Arguments),
            }
            self.services
                .as_mut()
                .ok_or_else(|| VmError::Host("area selection requires authentication".into()))?
                .refresh_selection(call)?;
            return Ok(());
        }
        if self.terminal.dispatch(name, call)? {
            if name == "menu_cmd"
                && let Some(services) = &mut self.services
            {
                services.refresh_selection(call)?;
            }
            return Ok(());
        }
        if extensions::invoke(name, call, &self.caps, &mut self.terminal)?
            || scalars::invoke(name, call)?
            || self.files.dispatch(name, call)?
            || self
                .services
                .as_mut()
                .filter(|_| {
                    self.authenticated
                        || matches!(
                            name,
                            "prm_string" | "lstr" | "hstr" | "language_num_to_name"
                        )
                })
                .map(|services| services.dispatch(name, call))
                .transpose()?
                .unwrap_or(false)
        {
            return Ok(());
        }
        if !self.misc.dispatch(name, call)? {
            return Err(VmError::Import(name.into()));
        }
        if name == "timeadjustsoft"
            && let Some(time) = &self.time
            && let Some((minutes, expiry)) = time
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .user_minutes
            && let Some(user) = call.global_reference("usr", 181)?
        {
            let minutes = u16::try_from(minutes).unwrap_or(u16::MAX);
            call.write(user, 163, &minutes.to_le_bytes())?;
            call.write(user, 85, &expiry.to_le_bytes())?;
        }
        Ok(())
    }
}

pub(crate) async fn reload<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    user: &mut User,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if std::mem::take(&mut io.mex.dirty) {
        let id = user.id;
        *user = login
            .database
            .read_async(move |db| users::get_active(db, id))
            .await?;
        io.apply_terminal(user).await?;
    }
    Ok(())
}

pub(crate) fn display<'a, R, W>(
    login: &'a Login,
    io: &'a mut LoginIo<R, W>,
    user: Option<&'a User>,
    invocation: &'a str,
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>
where
    R: AsyncRead + Unpin + Send + 'a,
    W: AsyncWrite + Unpin + Send + 'a,
{
    Box::pin(async move {
        let mut user = user
            .filter(|user| io.mex.authenticated == Some(user.id))
            .cloned();
        let mut menu = user.as_ref().and_then(|user| login.menus.session(user));
        if let Some(menu) = &mut menu {
            menu.set_node(io.mex.node);
        }
        let result = run(login, io, user.as_mut(), menu.as_mut(), invocation).await;
        io.mex.dirty |= user.is_some();
        result
    })
}

pub(crate) fn display_command<'a, R, W>(
    login: &'a Login,
    io: &'a mut LoginIo<R, W>,
    user: Option<&'a User>,
    command: u16,
    arguments: &'a [u8],
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>
where
    R: AsyncRead + Unpin + Send + 'a,
    W: AsyncWrite + Unpin + Send + 'a,
{
    Box::pin(async move {
        let mut user = user
            .filter(|user| io.mex.authenticated == Some(user.id))
            .cloned()
            .context("menu operation requires authentication")?;
        let mut menu = login
            .menus
            .session(&user)
            .context("menus are not configured")?;
        menu.set_node(io.mex.node);
        io.mex.logoff |=
            Box::pin(menu.mex_command(login, io, &mut user, command, &text(arguments)?)).await?;
        io.mex.dirty = true;
        Ok(())
    })
}

pub(crate) fn run<'a, 'system: 'a, R, W>(
    login: &'a Login,
    io: &'a mut LoginIo<R, W>,
    mut user: Option<&'a mut User>,
    mut menu: Option<&'a mut Session<'system>>,
    invocation: &'a str,
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>
where
    R: AsyncRead + Unpin + Send + 'a,
    W: AsyncWrite + Unpin + Send + 'a,
{
    Box::pin(async move {
        ensure!(io.mex.depth < 8, "MEX invocation nesting exceeded");
        let previous_deadline = io.mex.budget;
        let deadline = previous_deadline
            .or(io.mex.deadline)
            .unwrap_or_else(|| Instant::now() + Limits::default().wall_time)
            .min(Instant::now() + Limits::default().wall_time);
        ensure!(deadline > Instant::now(), "MEX deadline expired");
        io.mex.budget = Some(deadline);
        io.mex.depth += 1;
        let result = tokio::time::timeout_at(
            deadline,
            execute(
                login,
                io,
                user.as_deref_mut(),
                menu.as_deref_mut(),
                invocation,
                deadline,
            ),
        )
        .await
        .context("MEX deadline expired")
        .and_then(std::convert::identity);
        io.mex.depth -= 1;
        io.mex.budget = previous_deadline;
        if let Some(user) = user {
            io.mex.dirty = true;
            reload(login, io, user).await?;
        }
        result
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "single owner of the bounded worker and request receiver"
)]
async fn execute<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    mut user: Option<&mut User>,
    mut menu: Option<&mut Session<'_>>,
    invocation: &str,
    deadline: Instant,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let (name, argv) = invocation
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((invocation.trim(), ""));
    ensure!(!name.is_empty(), "empty MEX program name");
    let paths = login.menus.mex_paths();
    let resolver = paths.clone();
    let name = name.to_owned();
    let program = tokio::task::spawn_blocking(move || -> Result<_> {
        let path = resolver
            .resolve_with_extensions(&name, &[".vm"])?
            .context("MEX image not found")?;
        let bytes = std::fs::read(path)?;
        Ok(Arc::new(Program::parse(&bytes)?))
    })
    .await??;
    let (sender, mut requests) = mpsc::channel(1);
    let endpoint = Endpoint(sender);
    let settings = user.as_deref().zip(menu.as_deref()).map_or_else(
        || login.menus.mex_base_settings(login, io.language),
        |(user, menu)| menu.mex_settings(login, user),
    );
    let mut globals = SessionGlobals::default();
    globals.instance.node = io.mex.node;
    globals.instance.local = io.local;
    globals.instance.alias_system = login.aliases;
    globals.input = menu.as_deref().map_or_else(String::new, Session::mex_input);
    let initial_input = globals.input.clone();
    {
        globals.message_area = settings
            .message_areas
            .iter()
            .find(|area| settings.current_message_area.as_deref() == Some(&area.name))
            .cloned();
        globals.file_area = settings
            .file_areas
            .iter()
            .find(|area| settings.current_file_area.as_deref() == Some(&area.name))
            .cloned();
    }
    if let Some(area) = &globals.message_area {
        let tag = area.name.clone();
        let id = user
            .as_ref()
            .map(|user| user.id)
            .context("message state requires authentication")?;
        let (position, forward) = menu
            .as_deref()
            .map_or((None, true), |menu| menu.mex_position(&tag));
        globals.messages = login
            .database
            .read_async(move |db| {
                let Some(area) = imp_store::messages::area_by_tag(db, &tag)? else {
                    return Ok(imp_session::mex::MessageState::default());
                };
                let uid = position
                    .unwrap_or(imp_store::messages::last_read(db, id, area.id)?.last_read_uid);
                Ok(imp_session::mex::MessageState {
                    current: imp_store::messages::by_uid(db, area.id, uid)?
                        .map_or(0, |message| message.number),
                    high: imp_store::messages::highest_number(db, area.id)?,
                    count: imp_store::messages::count(db, area.id)?,
                    forward,
                })
            })
            .await?;
    }
    let database = login.database.clone();
    let id = user.as_ref().map(|user| user.id);
    let mut host = Host {
        terminal: terminal::TerminalIntrinsics::new(endpoint.clone()),
        misc: misc::MiscIntrinsics::new(endpoint, login.mex_static.clone()),
        files: FileIntrinsics::new(paths),
        services: Some(services::Services::new(
            database.clone(),
            id.unwrap_or(0),
            settings,
        )),
        caps: io.caps.clone(),
        authenticated: id.is_some(),
        has_messages: false,
        time: io.mex.time.clone(),
    };
    let argv = legacy(argv)?;
    let limits = Limits {
        wall_time: deadline.saturating_duration_since(Instant::now()),
        ..Limits::default()
    };
    let worker = async move {
        let (_, host) = if let Some(id) = id {
            globals
                .run_with_host_state(&database, id, program, &argv, host, limits, |host| {
                    host.services.as_ref().and_then(|services| {
                        services
                            .selected_message_area
                            .as_ref()
                            .map(|_| services.messages)
                    })
                })
                .await?
        } else {
            let instance = globals.instance;
            tokio::task::spawn_blocking(move || -> Result<_> {
                let mut vm = Vm::new(&program)?;
                for (name, size) in [
                    ("usr", 181),
                    ("marea", 42),
                    ("farea", 40),
                    ("msg", 14),
                    ("id", 18),
                    ("sys", 6),
                    ("input", 6),
                ] {
                    if let Ok(bytes) = vm.global(name) {
                        ensure!(
                            bytes.len() == size,
                            "wrong-sized anonymous MEX global {name}"
                        );
                        vm.set_global(name, &vec![0; size])?;
                    }
                }
                if vm.global("id").is_ok() {
                    let mut identity = [0; 18];
                    identity[2..4].copy_from_slice(&instance.node.to_le_bytes());
                    identity[4..6].copy_from_slice(&u16::from(instance.local).to_le_bytes());
                    identity[12..14]
                        .copy_from_slice(&u16::from(instance.alias_system).to_le_bytes());
                    vm.set_global("id", &identity)?;
                }
                let exit = vm.run(&argv, &mut host, limits)?;
                Ok((exit, host))
            })
            .await??
        };
        Ok::<_, anyhow::Error>((host, globals))
    };
    tokio::pin!(worker);
    let mut output = AvatarTranslator::new(
        imp_term::TerminalEncoder::new(io.caps.video_mode(), io.charset)
            .with_colour(io.caps.colour_depth, false),
    );
    let (host, mut globals) = loop {
        tokio::select! {
            result = &mut worker => break result?,
            request = requests.recv() => {
                let Some(request) = request else { break worker.await?; };
                if request.deadline <= Instant::now() {
                    let _ = request.reply.send(Err(VmError::TimeLimit));
                    continue;
                }
                let result = tokio::time::timeout_at(request.deadline.min(deadline), async {
                    match request.request {
                        Request::Terminal(request) => terminal_request(login, io, user.as_deref_mut(), menu.as_deref_mut(), &mut output, request)
                            .await.map(Response::Terminal),
                        Request::Misc(request) => misc_request(login, io, user.as_deref_mut(), menu.as_deref_mut(), request)
                            .await.map(Response::Misc),
                    }
                }).await.map_err(|_| VmError::TimeLimit)
                    .and_then(|result| result.map_err(|error| VmError::Host(error.to_string())));
                let _ = request.reply.send(result);
            }
        }
    };
    if let (Some(services), Some(id)) = (host.services, id) {
        if let Some(area) = &services.selected_message_area {
            globals.message_area = Some(area.clone());
            if !host.has_messages {
                globals.messages = services.messages;
            }
        }
        let message = services.selected_message_area.map(|area| area.name);
        let file = services.selected_file_area.map(|area| area.name);
        if message.is_some() || file.is_some() {
            login
                .database
                .write_async(move |db| {
                    let mut latest = users::get_active(db, id)?;
                    if let Some(name) = message {
                        latest.msg_area = name;
                    }
                    if let Some(name) = file {
                        latest.file_area = name;
                    }
                    users::update(db, &latest)
                })
                .await?;
        }
    }
    if let Some(menu) = menu {
        menu.mex_reconcile(login, &globals, &initial_input).await?;
    }
    io.writer.flush().await?;
    Ok(())
}

fn text(bytes: &[u8]) -> Result<String> {
    Ok(Charset::Cp437.decode(bytes, ControlMode::Text)?)
}
fn legacy(text: &str) -> Result<Vec<u8>> {
    Ok(Charset::Cp437.encode(text, ControlMode::Text)?)
}

async fn key<R, W>(io: &mut LoginIo<R, W>) -> Result<u16>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    loop {
        let value = match io.keys.read_key().await? {
            Key::Enter => 13,
            Key::Escape => 27,
            Key::Backspace => 8,
            Key::Tab => 9,
            Key::Char(ch) => legacy(&ch.to_string())?
                .first()
                .copied()
                .map(u16::from)
                .context("empty key")?,
            _ => continue,
        };
        return Ok(value);
    }
}

#[expect(clippy::too_many_lines, reason = "typed terminal request protocol")]
async fn terminal_request<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    user: Option<&mut User>,
    menu: Option<&mut Session<'_>>,
    output: &mut AvatarTranslator,
    request: terminal::Request,
) -> Result<terminal::Response>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    use terminal::{Request as Q, Response as A};
    match request {
        Q::Output(bytes) => io.write(&output.translate(&bytes)).await?,
        Q::Flush => io.writer.flush().await?,
        Q::Line {
            initial,
            flags,
            character,
            maximum,
            prompt,
        } => {
            io.write(&output.translate(&prompt)).await?;
            let mut options = LineOptions::new(usize::from(maximum));
            if flags & 0x1000 != 0 {
                options.initial = text(&initial)?;
            }
            if flags & 0x10 != 0 && character >= 32 {
                options.initial.push(char::from(character));
            }
            options.echo = if flags & 0x2000 != 0 {
                Echo::Silent
            } else if flags & 8 != 0 {
                Echo::Mask(char::from(character))
            } else {
                Echo::Normal
            };
            options.newline = flags & 0x100 == 0;
            options.word_wrap = flags & 0x400 != 0;
            let mut terminal = Terminal::new(&mut io.writer, io.caps.video_mode(), io.charset);
            let (LineOutcome::Done(line) | LineOutcome::Wrapped { line, .. }) =
                imp_term::read_line(&mut io.keys, &mut terminal, options).await?
            else {
                bail!("unexpected MEX line input outcome")
            };
            return Ok(A::Bytes(legacy(&line)?));
        }
        Q::GetCharacter => return Ok(A::Number(key(io).await?)),
        Q::KeyAvailable => {
            let available =
                match tokio::time::timeout(Duration::from_millis(1), io.keys.read_key()).await {
                    Ok(result) => {
                        io.keys.push_front([result?]);
                        true
                    }
                    Err(_) => false,
                };
            return Ok(A::Number(u16::from(available)));
        }
        Q::Character { flags, options } => {
            if flags & 4 != 0 {
                io.write(&output.translate(&options)).await?;
            }
            loop {
                let mut ch = key(io).await?;
                if flags & 0x2000 == 0
                    && let Ok(byte) = u8::try_from(ch)
                {
                    ch = u16::from(byte.to_ascii_uppercase());
                }
                if flags & 2 != 0
                    && !options
                        .iter()
                        .any(|byte| u16::from(byte.to_ascii_uppercase()) == ch)
                {
                    continue;
                }
                if flags & 1 != 0 {
                    io.write(&output.translate(&[u8::try_from(ch)?])).await?;
                }
                if flags & 0x100 == 0 {
                    io.write(b"\r\n").await?;
                }
                return Ok(A::Number(ch));
            }
        }
        Q::Selection {
            choices,
            flags,
            help,
            invalid,
            prompt,
        } => loop {
            io.write(&output.translate(&prompt)).await?;
            let ch = u8::try_from(key(io).await?)?;
            if ch == b'?' && !help.is_empty() {
                Box::pin(
                    login
                        .displays
                        .show_named(login, &text(&help)?, io, user.as_deref()),
                )
                .await?;
            } else if flags & 0x8000 != 0
                || choices.iter().any(|byte| byte.eq_ignore_ascii_case(&ch))
                || ch == 13 && flags & 0x400 != 0
            {
                return Ok(A::Number(u16::from(if flags & 0x2000 == 0 {
                    ch.to_ascii_uppercase()
                } else {
                    ch
                })));
            } else {
                io.write(&output.translate(&invalid)).await?;
            }
        },
        Q::Display { name, nonstop } => {
            let proceed = Box::pin(login.displays.show_named(
                login,
                &text(&name)?,
                io,
                user.as_deref(),
            ))
            .await?;
            return Ok(A::Paging { proceed, nonstop });
        }
        Q::Menu { command, arguments } => {
            let user = user.context("MEX menu command requires authentication")?;
            let menu = menu.context("MEX menu command requires active menus")?;
            let logoff =
                Box::pin(menu.mex_command(login, io, user, command, &text(&arguments)?)).await?;
            io.mex.logoff |= logoff;
        }
        Q::ResetMore => {}
        Q::More { nonstop, colour } => {
            if nonstop != 0 && nonstop != 255 {
                return Ok(A::Paging {
                    proceed: true,
                    nonstop,
                });
            }
            io.write(&output.translate(&colour)).await?;
            io.prompt(
                &login.displays,
                imp_display::language::StringId::PressEnterContinue,
                &[],
                b"\r\nPress Enter to continue.",
            )
            .await?;
            let proceed = !matches!(key(io).await?, 27 | 110 | 78 | 113 | 81);
            return Ok(A::Paging {
                proceed,
                nonstop: 0,
            });
        }
    }
    Ok(A::Done)
}

#[expect(
    clippy::too_many_lines,
    reason = "exhaustive typed session service protocol"
)]
async fn misc_request<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    user: Option<&mut User>,
    menu: Option<&mut Session<'_>>,
    request: misc::Request,
) -> Result<misc::Response>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    use misc::{Request as Q, Response as A};
    let number = match request {
        Q::Carrier => 1,
        Q::Width => u32::from(io.caps.screen_size.map_or(80, |(_, width)| width)),
        Q::Height => u32::from(io.caps.screen_size.map_or(25, |(height, _)| height)),
        Q::Ansi => u32::from(io.caps.ansi),
        Q::Rip => u32::from(io.caps.rip.is_some()),
        Q::Size(width, height) => {
            ensure!(
                (10..=255).contains(&width) && (5..=255).contains(&height),
                "invalid MEX screen size"
            );
            io.caps.screen_size = Some((height, width));
            1
        }
        Q::TimeOn => u32::try_from(io.mex.started.elapsed().as_secs() / 60).unwrap_or(u32::MAX),
        Q::TimeLeft => io
            .mex
            .deadline
            .filter(|deadline| *deadline > Instant::now())
            .map_or(u32::MAX, |deadline| {
                u32::try_from(deadline.saturating_duration_since(Instant::now()).as_secs() / 60 + 1)
                    .unwrap_or(u32::MAX)
            }),
        Q::ChatStatus(node) => {
            return Ok(A::Node(
                login
                    .chat
                    .visible()
                    .into_iter()
                    .find(|caller| caller.node == node)
                    .map(|caller| misc::Node {
                        name: caller.name,
                        status: match caller.activity {
                            crate::chat::Activity::Menu => "Menu",
                            crate::chat::Activity::Messages => "Messages",
                            crate::chat::Activity::Files => "Files",
                            crate::chat::Activity::Transfer => "Transfer",
                            crate::chat::Activity::Chat => "Chat",
                        }
                        .into(),
                        available: caller.available,
                    }),
            ));
        }
        Q::ChatStart => {
            let user = user.context("chat requires authentication")?;
            let menu = menu.context("chat requires menus")?;
            io.mex.logoff |= Box::pin(menu.mex_command(
                login,
                io,
                user,
                imp_config::MenuCommand::ChatPvt.code(),
                "",
            ))
            .await?;
            return Ok(A::Done);
        }
        Q::CallCount => {
            return Ok(A::Number(
                login
                    .database
                    .read_async(|db| {
                        Ok(db.query_row("SELECT count(*) FROM callers", [], |row| {
                            row.get::<_, u32>(0)
                        })?)
                    })
                    .await?,
            ));
        }
        Q::CallRead(index) => {
            return Ok(A::Caller(
                login
                    .database
                    .read_async(move |db| {
                        let count: u32 =
                            db.query_row("SELECT count(*) FROM callers", [], |row| row.get(0))?;
                        if index >= count {
                            return Ok(None);
                        }
                        Ok(imp_store::callers::recent(db, None, count - index)?
                            .pop()
                            .map(|caller| Box::new(caller.data)))
                    })
                    .await?,
            ));
        }
        Q::Log(bytes) => {
            login
                .log(
                    imp_display::language::StringId::LogCalling,
                    &[imp_display::language::Param::Text(&text(&bytes)?)],
                    b"+%s",
                )
                .await?;
            return Ok(A::Done);
        }
        Q::Protocol(index) => {
            return Ok(A::Text(
                login
                    .menus
                    .mex_names()
                    .0
                    .get(&index)
                    .map_or_else(Vec::new, |s| legacy(s).unwrap_or_default()),
            ));
        }
        Q::Compressor(index) => {
            return Ok(A::Text(
                login
                    .menus
                    .mex_names()
                    .1
                    .get(&index)
                    .map_or_else(Vec::new, |s| legacy(s).unwrap_or_default()),
            ));
        }
        Q::RipSend(name, display) => {
            ensure!(io.caps.rip.is_some(), "RIP is not negotiated");
            if display {
                Box::pin(
                    login
                        .displays
                        .show_named(login, &text(&name)?, io, user.as_deref()),
                )
                .await?;
            } else {
                login.displays.send_asset(login, io, &text(&name)?).await?;
            }
            1
        }
        Q::RipHasFile(name) => {
            return Ok(A::FileSize(
                login.displays.cached_asset(io, &text(&name)?).await?,
            ));
        }
        Q::AdjustTime(seconds, soft) => {
            let user = user.context("time adjustment requires authentication")?;
            ensure!(
                io.mex.authenticated == Some(user.id),
                "time adjustment requires authentication"
            );
            let time = io.mex.time.as_ref().context("call time is unavailable")?;
            let mut next = time.lock().unwrap_or_else(PoisonError::into_inner).clone();
            let (unix, applied) = next.adjust(seconds);
            if soft {
                let id = user.id;
                let minutes = applied / 60;
                let (latest, before) = login
                    .database
                    .write_async(move |db| {
                        let mut latest = users::get_active(db, id)?;
                        let before = latest.stats.minutes_added_today;
                        latest.stats.minutes_added_today = before.saturating_add_signed(minutes);
                        if latest.expiry.flags & 2 != 0 {
                            latest.expiry.minutes =
                                latest.expiry.minutes.saturating_add_signed(minutes);
                        }
                        users::update(db, &latest)?;
                        Ok((latest, before))
                    })
                    .await?;
                next.credit(
                    before,
                    latest.stats.minutes_added_today,
                    latest.expiry.minutes,
                    minutes,
                );
                *user = latest;
                io.mex.dirty = true;
            }
            io.mex.deadline = Some(next.boundary().0);
            *time.lock().unwrap_or_else(PoisonError::into_inner) = next;
            if soft { applied.cast_unsigned() } else { unix }
        }
        Q::TransferTime(protocol, bytes) => {
            ensure!(bytes.cast_signed() >= 0, "negative transfer size");
            let percentage = match protocol.cast_signed() {
                -2 => 138,
                -3 | -4 => 110,
                -5 => 107,
                -1 | -6 | -7 => 104,
                _ => 111,
            };
            (bytes / 3840) * percentage / 100
        }
    };
    Ok(A::Number(number))
}
