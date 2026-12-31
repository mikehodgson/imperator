//! Caller-facing menu presentation and input.

use imp_config::{
    AccessClass, AccessDefinitions, AreaTypes, DisplayLevels, MenuDefinition, MenuHotkey,
    MenuOption, OptionModifier,
};
use imp_core::access::{AccessContext, AccessEvaluator};
use imp_core::charset::{Charset, ControlMode};
use imp_term::{Attribute, Key, OutputCharset, TerminalEncoder, VideoMode};
use std::{collections::VecDeque, sync::Arc};

use anyhow::Result;
use imp_config::{
    AreaDefinitions, AreaEntry, MaxCtlSettings, MenuDefinitions, MenuHeader, MessageArea,
    MessageStyleFlag, SessionKeyword, SystemConfig,
};
use imp_display::language::StringId;
use imp_paths::SysPath;
use imp_store::callers::CallerFlags;
use imp_store::users::User;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::Instant,
};

use crate::login::{Login, LoginIo};

mod change;
pub(crate) mod chat;
mod dispatch;
mod doors;
mod file_desk;
mod main_commands;
mod maxed;
mod message_actions;
mod message_areas;
mod message_browse;
mod message_editor;
mod message_files;
mod message_reader;
mod message_write;
mod mex;
mod sftp;
mod user_editor;

pub(crate) use doors::ProgramEndedCall;
pub(crate) use sftp::run as run_ssh_files;

#[derive(Clone, Copy)]
enum Help {
    Novice,
    Regular,
    Expert,
}

impl From<u8> for Help {
    fn from(value: u8) -> Self {
        match value {
            2 => Self::Expert,
            4 => Self::Regular,
            _ => Self::Novice,
        }
    }
}

#[derive(Default)]
struct Stacked(VecDeque<Key>);

impl Stacked {
    fn append_line(&mut self, line: &str) {
        if line.is_empty() {
            self.0.push_back(Key::Enter);
        } else {
            self.0
                .extend(line.chars().filter(|ch| !ch.is_whitespace()).map(Key::Char));
        }
    }

    fn next(&mut self) -> Option<Key> {
        self.0.pop_front()
    }

    fn poke(&mut self, text: &str) {
        let keys: Vec<_> = text
            .chars()
            .filter(|ch| !ch.is_whitespace() && *ch != '_')
            .take(256)
            .collect();
        for ch in keys.into_iter().rev() {
            self.0
                .push_front(if ch == '|' { Key::Enter } else { Key::Char(ch) });
        }
        self.0.truncate(256);
    }
}

pub(crate) struct Menus {
    definitions: Arc<MenuDefinitions>,
    first: String,
    access: AccessEvaluator,
    access_classes: Vec<AccessClass>,
    paths: SysPath,
    areas: Vec<AreaEntry<MessageArea>>,
    file_areas: Vec<AreaEntry<imp_config::FileArea>>,
    file_dates: file_desk::FileDateStyle,
    file_area_format: Option<String>,
    barricades: message_areas::Barricades,
    preferences: change::Choices,
    main: main_commands::Settings,
    writer: message_write::Settings,
    bbs_name: String,
    sysop_name: String,
    sysop_level: Option<u16>,
    upload_scan_command: Option<String>,
    doors: doors::Settings,
    external_transfers: Arc<tokio::sync::Mutex<()>>,
}

impl Menus {
    pub(crate) fn load(
        config: &SystemConfig,
        settings: &MaxCtlSettings,
        paths: SysPath,
        access: &AccessDefinitions,
    ) -> Result<Self> {
        let definitions = parse(config)?;
        let first = settings
            .session
            .iter()
            .rev()
            .find(|entry| {
                entry.keyword == SessionKeyword::First
                    && entry
                        .arguments
                        .first()
                        .is_some_and(|token| token.is_keyword("menu"))
            })
            .and_then(|entry| entry.arguments.get(1))
            .map_or("MAIN", |token| token.text.as_str())
            .to_owned();
        if !definitions.menus.is_empty() && definitions.find(&first).is_none() {
            anyhow::bail!("first menu {first:?} is not defined");
        }
        let AreaDefinitions {
            message: areas,
            file: file_areas,
            ..
        } = if definitions.menus.is_empty()
            && !settings
                .v4
                .event_actions
                .iter()
                .any(|action| matches!(action.kind, imp_config::EventActionKind::Maintenance))
        {
            AreaDefinitions::default()
        } else {
            AreaDefinitions::parse(config).map_err(|error| crate::diagnostic_error(&error))?
        };
        let sysop_level = access
            .classes
            .iter()
            .find(|class| {
                class.name.eq_ignore_ascii_case("sysop")
                    || class
                        .alias
                        .as_ref()
                        .is_some_and(|alias| alias.eq_ignore_ascii_case("sysop"))
            })
            .map(|class| class.level);
        let upload_scan_command = settings
            .session
            .iter()
            .rev()
            .find(|entry| entry.keyword == SessionKeyword::Upload)
            .filter(|entry| {
                entry
                    .arguments
                    .first()
                    .is_some_and(|argument| argument.is_keyword("check"))
                    && entry
                        .arguments
                        .get(1)
                        .is_some_and(|argument| argument.is_keyword("virus"))
            })
            .map(|entry| {
                entry.arguments[2..]
                    .iter()
                    .map(|argument| argument.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|command| !command.trim().is_empty());
        let barricades = message_areas::Barricades::load(&paths, &areas, &file_areas);
        let evaluator = access.evaluator();
        Ok(Self {
            preferences: if definitions.menus.is_empty() {
                change::Choices::default()
            } else {
                change::Choices::load(config, &paths)?
            },
            definitions: Arc::new(definitions),
            first,
            writer: message_write::Settings::load(settings, access, &evaluator),
            bbs_name: settings
                .system
                .name
                .clone()
                .unwrap_or_else(|| "Imperator".into()),
            sysop_name: settings.system.sysop.clone().unwrap_or_default(),
            access: evaluator,
            access_classes: access.classes.clone(),
            main: main_commands::Settings::new(settings),
            sysop_level,
            upload_scan_command,
            doors: doors::Settings::load(settings)?,
            external_transfers: Arc::default(),
            paths,
            areas,
            file_areas,
            file_dates: file_desk::FileDateStyle::load(settings),
            file_area_format: file_desk::area_format(settings),
            barricades,
        })
    }

    pub(crate) fn message_retention(&self) -> Vec<(String, imp_config::MessageRenum)> {
        let mut plans = Vec::new();
        message_areas::visit(&self.areas, &mut |area| {
            plans.push((area.name.clone(), area.renum.clone()));
        });
        plans
    }

    pub(crate) fn is_enabled(&self) -> bool {
        !self.definitions.menus.is_empty()
    }

    pub(crate) fn session(&self, user: &User) -> Option<Session<'_>> {
        Some(Session {
            system: self,
            definitions: Arc::clone(&self.definitions),
            current: self.definitions.find(&self.first)?.clone(),
            parents: Vec::new(),
            stacked: Stacked::default(),
            help: user.settings.help_level.into(),
            line: String::new(),
            redraw: true,
            menu_lines: 0,
            condition: None,
            node: 0,
            section: Section::Other,
            admitted_area: None,
            admitted_file_area: None,
            reader: message_reader::Reader::default(),
            browse_since: None,
            downloads: Vec::new(),
            call_activity: None,
            yells: 0,
            operator_level: None,
        })
    }
}

fn parse(config: &SystemConfig) -> Result<MenuDefinitions> {
    let definitions =
        MenuDefinitions::parse(config).map_err(|error| crate::diagnostic_error(&error))?;
    for diagnostic in &definitions.diagnostics {
        tracing::warn!(error = %diagnostic, "menu configuration warning");
    }
    Ok(definitions)
}

#[derive(Clone, Copy)]
enum Section {
    Message,
    File,
    Other,
}

impl Section {
    fn area(self, menus: &Menus, user: &User) -> AreaTypes {
        if matches!(self, Self::Message)
            && let Some(area) = find_area(&menus.areas, &user.msg_area)
        {
            let flags = &area.style.flags;
            if flags.contains(&MessageStyleFlag::Netmail) {
                return AreaTypes::MATRIX;
            }
            if flags.contains(&MessageStyleFlag::EchoMail) {
                return AreaTypes::ECHO;
            }
            if flags.contains(&MessageStyleFlag::Conference) {
                return AreaTypes::CONF;
            }
        }
        AreaTypes::LOCAL
    }
}

fn find_area<'a>(entries: &'a [AreaEntry<MessageArea>], name: &str) -> Option<&'a MessageArea> {
    entries.iter().find_map(|entry| match entry {
        AreaEntry::Area(area) if area.name.eq_ignore_ascii_case(name) => Some(area),
        AreaEntry::Division(division) => find_area(&division.children, name),
        AreaEntry::Area(_) => None,
    })
}

pub(crate) struct Session<'a> {
    system: &'a Menus,
    definitions: Arc<MenuDefinitions>,
    current: MenuDefinition,
    parents: Vec<(MenuDefinition, Section)>,
    stacked: Stacked,
    help: Help,
    line: String,
    redraw: bool,
    menu_lines: u16,
    condition: Option<bool>,
    node: u16,
    section: Section,
    admitted_area: Option<(String, String)>,
    admitted_file_area: Option<(String, String)>,
    reader: message_reader::Reader,
    browse_since: Option<jiff::civil::Date>,
    downloads: Vec<file_desk::DownloadTag>,
    call_activity: Option<Arc<crate::call::CallActivity>>,
    yells: u32,
    operator_level: Option<u16>,
}

fn access_context(user: &User) -> AccessContext {
    AccessContext {
        privilege: user.priv_level,
        real_privilege: user.priv_level,
        keys: user.keys,
        name: user.name.clone(),
        alias: user.alias.clone().unwrap_or_default(),
    }
}

fn encoder<R, W>(io: &LoginIo<R, W>) -> TerminalEncoder {
    TerminalEncoder::new(io.caps.video_mode(), io.charset).with_colour(io.caps.colour_depth, false)
}

fn cp437_text(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_ascii()
                || Charset::Cp437
                    .encode(ch.encode_utf8(&mut [0; 4]), ControlMode::Text)
                    .is_ok()
            {
                ch
            } else {
                '?'
            }
        })
        .collect()
}

async fn write_terminal_text<R, W>(io: &mut LoginIo<R, W>, text: &str) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let encoder = encoder(io);
    let bytes = if io.charset == OutputCharset::Cp437 {
        encoder.encode_text(&cp437_text(text))?
    } else {
        encoder.encode_text(text)?
    };
    Ok(io.write(&bytes).await?)
}

pub(crate) async fn show_broadcast<R, W>(io: &mut LoginIo<R, W>, message: &str) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let message = message
        .lines()
        .map(message_reader::safe_line)
        .collect::<Vec<_>>()
        .join("\r\n");
    write_terminal_text(io, &format!("\r\n{message}\r\n")).await
}

async fn echo_input<R, W>(io: &mut LoginIo<R, W>, text: &str) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    if !text.is_empty() {
        let encoder = encoder(io);
        let bytes = if io.caps.rip.is_some() {
            encoder.encode_text(&text.replace('|', " "))?
        } else {
            encoder.encode_text(text)?
        };
        io.write(&bytes).await?;
    }
    Ok(())
}

impl Session<'_> {
    fn effective_menu(&self, user: &User) -> MenuDefinition {
        let Some(area) = (matches!(self.section, Section::File))
            .then(|| self.current_file_area(user))
            .flatten()
        else {
            return self.current.clone();
        };
        let mut menu = area
            .menu_names
            .iter()
            .find(|replacement| {
                self.current
                    .names
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&replacement.original))
            })
            .and_then(|replacement| self.definitions.find(&replacement.replacement))
            .unwrap_or(&self.current)
            .clone();
        for option in &mut menu.options {
            if let Some(rule) = area.overrides.iter().find(|rule| {
                menu.names.iter().any(|name| name.eq_ignore_ascii_case(&rule.menu))
                    && (option.keyword.eq_ignore_ascii_case(&rule.command)
                        || option.command.keyword().eq_ignore_ascii_case(&rule.command))
                    && rule.hotkey.as_ref().is_none_or(|key| {
                        key.chars().next().is_some_and(|key| {
                            matches!(option.hotkey(), Some(MenuHotkey::Char(actual)) if actual.eq_ignore_ascii_case(&key))
                        })
                    })
            }) {
                option.access.clone_from(&rule.access);
            }
        }
        menu
    }

    pub(crate) const fn chat_activity(&self) -> crate::chat::Activity {
        match self.section {
            Section::Message => crate::chat::Activity::Messages,
            Section::File => crate::chat::Activity::Files,
            Section::Other => crate::chat::Activity::Menu,
        }
    }

    pub(crate) fn set_node(&mut self, node: u16) {
        self.node = node;
    }
    pub(crate) fn set_call_activity(&mut self, activity: Arc<crate::call::CallActivity>) {
        self.call_activity = Some(activity);
    }

    pub(crate) fn record_caller_flag(&self, flag: CallerFlags) {
        if let Some(activity) = &self.call_activity {
            activity.flag(flag);
        }
    }
    pub(crate) fn reset_yell_quota(&mut self) {
        self.yells = 0;
    }
    pub(crate) fn queued(&self) -> Option<Key> {
        self.stacked.0.front().copied()
    }

    pub(crate) fn refresh(&mut self) {
        self.redraw = true;
    }

    pub(crate) fn set_operator_level(&mut self, level: Option<u16>) {
        self.operator_level = level;
        self.refresh();
    }

    pub(crate) async fn show<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        deadline: Instant,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let displays = &login.displays;
        if !self.redraw || self.queued().is_some() {
            return Ok(());
        }
        self.redraw = false;
        let rip = io.caps.rip.is_some();
        let effective = self.effective_menu(user);
        let menu = &effective;
        if let Some(header) = &menu.header_file
            && applies(header.levels, self.help, rip)
        {
            show_file(login, io, user, &header.path).await?;
        }
        if !menu.silent_header {
            let heading = match menu.header {
                MenuHeader::None => None,
                MenuHeader::Message => {
                    Some((StringId::MenuMessage, b"\r\nMessage areas\r\n".as_slice()))
                }
                MenuHeader::File => Some((StringId::MenuFile, b"\r\nFile areas\r\n".as_slice())),
                MenuHeader::Change => {
                    Some((StringId::MenuChange, b"\r\nAccount settings\r\n".as_slice()))
                }
                MenuHeader::Chat => Some((StringId::MenuChat, b"\r\nChat\r\n".as_slice())),
            };
            if let Some((id, fallback)) = heading {
                io.prompt(displays, id, &[], fallback).await?;
            }
        }
        let title = menu.title.as_deref().unwrap_or(&menu.names[0]).replace(
            "%t",
            &deadline
                .saturating_duration_since(Instant::now())
                .as_secs()
                .div_ceil(60)
                .to_string(),
        );
        let columns = if user.flags.configured {
            u16::from(user.settings.screen_width)
        } else {
            io.caps
                .screen_size
                .map_or(u16::from(user.settings.screen_width), |(_, columns)| {
                    columns
                })
        }
        .max(1);
        if let Some(custom) = &menu.menu_file
            && applies(custom.levels, self.help, rip)
            && show_file(login, io, user, &custom.path).await?
        {
            self.menu_lines = menu.menu_length;
            if let Some(colour) = menu.menu_colour {
                io.write(&encoder(io).set_attribute(Attribute::from_dos(colour)))
                    .await?;
            }
            return echo_input(io, &self.line).await;
        }
        let caller = Caller {
            access: &self.system.access,
            context: &self.menu_access(user),
            area: self.section.area(self.system, user),
            local: io.local,
            rip,
        };
        let body = generated(menu, &title, &caller, self.help, columns, encoder(io))?;
        self.menu_lines =
            u16::try_from(body.split(|&byte| byte == b'\n').count()).unwrap_or(u16::MAX);
        io.write(&body).await?;
        if matches!(self.help, Help::Novice) {
            io.prompt(displays, StringId::MenuSelect, &[], b"Select an option: ")
                .await?;
        }
        echo_input(io, &self.line).await
    }

    pub(crate) async fn accept<R, W>(
        &mut self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        key: Key,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let displays = &login.displays;
        let Some(key) = self.input(io, user, key).await? else {
            return Ok(false);
        };
        if key == Key::Char('.') {
            self.help = Help::Novice;
            self.redraw = true;
            return Ok(false);
        }
        let context = self.menu_access(user);
        let caller = Caller {
            access: &self.system.access,
            context: &context,
            area: self.section.area(self.system, user),
            local: io.local,
            rip: io.caps.rip.is_some(),
        };
        let effective = self.effective_menu(user);
        let options: Vec<_> = effective
            .options
            .iter()
            .filter(|option| matches_key(option, key) && caller.allows(option))
            .cloned()
            .collect();
        if !options.is_empty() && effective.reset && io.caps.rip.is_some() {
            io.write(imp_term::rip::RIP_RESET.as_bytes()).await?;
        }
        if options.is_empty() {
            if matches!(key, Key::Char(_)) {
                self.stacked.0.clear();
                self.help = match self.help {
                    Help::Expert => Help::Regular,
                    _ => Help::Novice,
                };
                io.prompt(
                    displays,
                    StringId::MenuInvalid,
                    &[],
                    b"\r\nThat option is not available.\r\n",
                )
                .await?;
            }
        } else {
            self.help = user.settings.help_level.into();
        }
        let previous_help = user.settings.help_level;
        self.redraw = true;
        for option in options {
            if option.modifiers.contains(OptionModifier::Then) && self.condition != Some(true)
                || option.modifiers.contains(OptionModifier::Else) && self.condition != Some(false)
            {
                continue;
            }
            if let Some(text) = &option.key_poke {
                self.stacked.poke(text);
            }
            if self.dispatch(login, io, user, &option, &context).await? {
                return Ok(true);
            }
            crate::mex::reload(login, io, user).await?;
        }
        if previous_help != user.settings.help_level {
            self.help = user.settings.help_level.into();
        }
        Ok(false)
    }

    async fn input<R, W>(
        &mut self,
        io: &mut LoginIo<R, W>,
        user: &User,
        key: Key,
    ) -> Result<Option<Key>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        if let Some(key) = self.stacked.next() {
            return Ok(Some(key));
        }
        if user.flags.hotkeys
            || matches!(hotkey(key), Some(MenuHotkey::Scan(_))) && self.line.is_empty()
        {
            if let Some(MenuHotkey::Char(ch)) = hotkey(key) {
                let echo = if ch == '|' {
                    " ".to_owned()
                } else {
                    ch.to_string()
                };
                if io.caps.rip.is_none()
                    || !self
                        .effective_menu(user)
                        .menu_file
                        .as_ref()
                        .is_some_and(|file| applies(file.levels, self.help, true))
                {
                    io.write(&encoder(io).encode_text(&echo)?).await?;
                }
                io.write(b"\r\n").await?;
            }
            return Ok(hotkey(key).map(|_| key));
        }
        match key {
            Key::Enter => {
                io.write(b"\r\n").await?;
                self.stacked.append_line(&std::mem::take(&mut self.line));
                Ok(self.stacked.next())
            }
            Key::Backspace if self.line.pop().is_some() => {
                io.write(b"\x08 \x08").await?;
                Ok(None)
            }
            Key::Escape if !self.line.is_empty() => {
                let erase = b"\x08 \x08".repeat(self.line.chars().count());
                self.line.clear();
                io.write(&erase).await?;
                Ok(None)
            }
            Key::Char(ch) if self.line.len() < 256 => {
                echo_input(io, ch.encode_utf8(&mut [0; 4])).await?;
                self.line.push(ch);
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}

async fn show_file<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    user: &User,
    path: &str,
) -> Result<bool>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    match login.displays.show_named(login, path, io, Some(user)).await {
        Ok(shown) => {
            io.write(b"").await?;
            Ok(shown)
        }
        Err(error) => {
            tracing::warn!(%path, %error, "could not show menu display");
            Ok(false)
        }
    }
}

struct Caller<'a> {
    access: &'a AccessEvaluator,
    context: &'a AccessContext,
    area: AreaTypes,
    local: bool,
    rip: bool,
}

impl Caller<'_> {
    fn allows(&self, option: &MenuOption) -> bool {
        let flags = option.modifiers;
        if !option.area_types.contains(self.area)
            || flags.contains(if self.local {
                OptionModifier::UserRemote
            } else {
                OptionModifier::UserLocal
            })
            || flags.contains(if self.rip {
                OptionModifier::NoRip
            } else {
                OptionModifier::Rip
            })
        {
            return false;
        }
        match self.access.evaluate(&option.access, self.context) {
            Ok(allowed) => allowed,
            Err(error) => {
                tracing::warn!(%error, command = %option.keyword, "invalid menu option access");
                false
            }
        }
    }
}

fn applies(levels: DisplayLevels, help: Help, rip: bool) -> bool {
    (rip && levels.rip)
        || match help {
            Help::Novice => levels.novice,
            Help::Regular => levels.regular,
            Help::Expert => levels.expert,
        }
}

fn hotkey(key: Key) -> Option<MenuHotkey> {
    let scan = match key {
        Key::Char(ch) => return Some(MenuHotkey::Char(ch.to_ascii_uppercase())),
        Key::Enter => return Some(MenuHotkey::Char('|')),
        Key::Home => 71,
        Key::Up => 72,
        Key::PageUp => 73,
        Key::Left => 75,
        Key::Right => 77,
        Key::End => 79,
        Key::Down => 80,
        Key::PageDown => 81,
        Key::Insert => 82,
        Key::Delete => 83,
        Key::Function(n @ 1..=10) => 58 + n,
        Key::Function(n @ 11..=12) => 122 + n,
        _ => return None,
    };
    Some(MenuHotkey::Scan(scan))
}

fn matches_key(option: &MenuOption, key: Key) -> bool {
    match (option.hotkey(), hotkey(key)) {
        (Some(MenuHotkey::Char(a)), Some(MenuHotkey::Char(b))) => a.eq_ignore_ascii_case(&b),
        (Some(MenuHotkey::Scan(a)), Some(MenuHotkey::Scan(b))) => a == b,
        _ => false,
    }
}

fn generated(
    menu: &MenuDefinition,
    title: &str,
    caller: &Caller<'_>,
    help: Help,
    columns: u16,
    mut encoder: TerminalEncoder,
) -> Result<Vec<u8>, imp_term::TerminalError> {
    let mut output = encoder.set_attribute(Attribute::from_dos(11));
    output.extend(encoder.encode_text(title)?);
    output.push(b':');
    if !matches!(help, Help::Novice) {
        output.push(b' ');
    }
    output.extend(encoder.set_attribute(Attribute::default()));
    if matches!(help, Help::Expert) {
        return Ok(output);
    }
    let options = menu.options.iter().filter(|option| {
        !option.modifiers.contains(OptionModifier::NoDisplay)
            && matches!(option.hotkey(), Some(MenuHotkey::Char(_)))
            && caller.allows(option)
    });
    if matches!(help, Help::Regular) {
        let keys = options
            .filter_map(|option| option.description.chars().next())
            .collect::<Vec<_>>();
        output.extend(
            encoder.encode_text(
                &keys
                    .iter()
                    .map(char::to_string)
                    .collect::<Vec<_>>()
                    .join(" "),
            )?,
        );
        output.extend(b" > ");
        return Ok(output);
    }
    output.extend(b"\r\n");
    let width = menu.option_width.min(columns.max(1));
    let per_row = usize::from((columns.saturating_add(1) / width).max(1));
    let tty = encoder.mode() == VideoMode::Tty;
    let mut count = 0;
    for (index, option) in options.enumerate() {
        let mut chars = option.description.chars();
        if let Some(key) = chars.next() {
            output.extend(encoder.set_attribute(Attribute::from_dos(15)));
            output.extend(encoder.encode_text(&key.to_string())?);
        }
        output.extend(encoder.set_attribute(Attribute::default()));
        let suffix = if tty && width > 1 { ")" } else { "" };
        output.extend(suffix.as_bytes());
        let remaining = usize::from(width).saturating_sub(2 + suffix.len());
        let label: String = chars.take(remaining).collect();
        output.extend(encoder.encode_text(&label)?);
        count = index + 1;
        if count % per_row == 0 {
            output.extend(b"\r\n");
        } else {
            output.extend(std::iter::repeat_n(
                b' ',
                remaining - label.chars().count() + 1,
            ));
        }
    }
    if count % per_row != 0 {
        output.extend(b"\r\n");
    }
    Ok(output)
}

#[cfg(test)]
mod tests;
