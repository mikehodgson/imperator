use std::{io::Read, path::Path};

use anyhow::Result;
use max_config::{
    AreaTypes, DisplayFileKeyword, MailFlag, MenuCommand, MessageArea, MessageStyleFlag as Style,
};
use max_core::charset::ControlMode;
use max_display::language::{Param, StringId};
use max_paths::SysPath;
use max_store::users::{self, User};
use max_term::{
    Echo, Key, LineOptions, LineOutcome, Terminal, VideoMode,
    pager::{Flow, PagedOutput},
    read_line,
};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    Caller, Help, Session, encoder, generated, matches_key,
    maxed::{self, Exit},
    message_actions::content_lines,
    message_reader::{safe_line, screen_settings},
    message_write::{Draft, Notice, field, prompt, style},
    show_file,
};

use MenuCommand as C;

const DEFAULT_KEYS: &[(char, C)] = &[
    ('s', C::EditSave),
    ('a', C::EditAbort),
    ('l', C::EditList),
    ('e', C::EditEdit),
    ('i', C::EditInsert),
    ('d', C::EditDelete),
    ('c', C::EditContinue),
    ('t', C::EditTo),
    ('j', C::EditSubj),
    ('f', C::EditFrom),
    ('h', C::EditHandling),
    ('q', C::EditQuote),
    ('r', C::ReadDiskFile),
];

pub(super) fn edit_command(command: C) -> bool {
    DEFAULT_KEYS.iter().any(|(_, cmd)| *cmd == command)
}

impl Session<'_> {
    pub(super) async fn edit_draft<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &mut User,
        area: &MessageArea,
        mut draft: Draft,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let mut resume = true;
        loop {
            let id = user.id;
            let actor = login
                .database
                .read_async(move |db| users::get_active(db, id))
                .await?;
            if resume {
                resume = false;
                if !actor.flags.line_editor && io.caps.video_mode() != VideoMode::Tty {
                    let original = self.current_quote(login, &actor, area, &draft).await?;
                    match maxed::edit(&login.displays, io, &actor, &mut draft, original.as_ref())
                        .await?
                    {
                        Exit::Abort => return Ok(()),
                        Exit::Save if self.save_draft(login, io, user, area, &draft).await? => {
                            return Ok(());
                        }
                        Exit::Menu | Exit::Save => {}
                    }
                } else {
                    append_lines(login, io, &actor, &mut draft).await?;
                }
            }
            let Some(command) = self.edit_menu(login, io, &actor, area).await? else {
                continue;
            };
            match command {
                C::EditSave if self.save_draft(login, io, user, area, &draft).await? => {
                    return Ok(());
                }
                C::EditSave => {}
                C::EditAbort => return Ok(()),
                C::EditContinue => resume = true,
                C::EditList => list(login, io, user, &draft).await?,
                C::EditEdit | C::EditInsert | C::EditDelete => {
                    edit_line(login, io, &mut draft, command).await?;
                }
                _ => {
                    self.edit_header_or_import(login, io, &actor, area, &mut draft, command)
                        .await?;
                }
            }
        }
    }

    async fn edit_menu<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        area: &MessageArea,
    ) -> Result<Option<C>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let menu = self.definitions.find(&self.system.writer.editor_menu);
        let caller = Caller {
            access: &self.system.access,
            context: &self.menu_access(user),
            area: if style(area, Style::Netmail) {
                AreaTypes::MATRIX
            } else if style(area, Style::EchoMail) {
                AreaTypes::ECHO
            } else {
                AreaTypes::LOCAL
            },
            local: false,
            rip: io.caps.rip.is_some(),
        };
        if let Some(menu) = menu {
            let title = menu.title.as_deref().unwrap_or(&menu.names[0]);
            let columns = screen_settings(user, io.caps.screen_size).width;
            io.write(&generated(
                menu,
                title,
                &caller,
                Help::Novice,
                columns,
                encoder(io),
            )?)
            .await?;
        } else {
            io.prompt(&login.displays, StringId::WriteMenu, &[],
                b"\r\n[S]ave [A]bort [L]ist [E]dit [I]nsert [D]elete [C]ontinue\r\n[T]o [J]Subject [F]rom [H]andling [Q]uote [R]ead text file [?] Help\r\n").await?;
        }
        io.prompt(
            &login.displays,
            StringId::WriteAction,
            &[],
            b"Edit command: ",
        )
        .await?;
        let key = if user.flags.hotkeys {
            io.keys.read_key().await?
        } else {
            io.line(Echo::Normal)
                .await?
                .trim()
                .chars()
                .next()
                .map_or(Key::Enter, Key::Char)
        };
        if let Some(menu) = menu {
            for option in menu
                .options
                .iter()
                .filter(|option| caller.allows(option) && matches_key(option, key))
            {
                if edit_command(option.command) {
                    return Ok(Some(option.command));
                }
                if option.command == C::DisplayFile
                    && let Some(path) = &option.argument
                {
                    show_file(&login.displays, io, user, path).await?;
                    return Ok(None);
                }
            }
        }
        if key == Key::Char('?') {
            if !editor_help(&login.displays, io, user, DisplayFileKeyword::BoredHelp).await? {
                io.prompt(&login.displays, StringId::BoredHelp, &[],
                    b"\r\nUse Enter on an empty line to stop typing. Edit searches one line; Delete takes a range.\r\n").await?;
            }
            return Ok(None);
        }
        if menu.is_none()
            && let Key::Char(ch) = key
            && let Some((_, cmd)) = DEFAULT_KEYS
                .iter()
                .find(|(key, _)| ch.eq_ignore_ascii_case(key))
        {
            return Ok(Some(*cmd));
        }
        Notice::Invalid.show(login, io).await?;
        Ok(None)
    }

    async fn edit_header_or_import<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        area: &MessageArea,
        draft: &mut Draft,
        command: C,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        match command {
            C::EditTo => {
                self.recipient(login, io, area, &mut draft.data).await?;
            }
            C::EditFrom => {
                let any = self
                    .system
                    .writer
                    .mail_flags(user)
                    .contains(MailFlag::MessageAttributeAny);
                if (!style(area, Style::Anonymous) && !any)
                    || style(area, Style::RealName)
                    || style(area, Style::Alias)
                {
                    return Notice::Denied.show(login, io).await;
                }
                if let Some(name) = field(
                    login,
                    io,
                    StringId::WriteName,
                    &[Param::Text("From")],
                    b"%s (Enter cancels): ",
                    35,
                )
                .await?
                {
                    draft.data.from_name = name;
                }
            }
            C::EditSubj => {
                if let Some(subject) = field(
                    login,
                    io,
                    StringId::WriteSubject,
                    &[],
                    b"Subject (Enter cancels): ",
                    72,
                )
                .await?
                {
                    draft.data.subject = subject;
                }
            }
            C::EditHandling => {
                self.handling(login, io, user, area, &mut draft.data)
                    .await?;
            }
            C::EditQuote => {
                if draft.original.is_none() {
                    return Notice::Invalid.show(login, io).await;
                }
                let Some(original) = self.current_quote(login, user, area, draft).await? else {
                    return Notice::Denied.show(login, io).await;
                };
                if !draft.append(quote(&original)) {
                    return Notice::TooLong.show(login, io).await;
                }
                draft.quoted = true;
            }
            C::ReadDiskFile => return self.insert_text(login, io, user, draft).await,
            _ => unreachable!("not a draft action"),
        }
        Ok(())
    }

    async fn insert_text<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        user: &User,
        draft: &mut Draft,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        if !self.sysop(user) {
            return Notice::Denied.show(login, io).await;
        }
        let name = prompt(
            login,
            io,
            StringId::WriteDiskFile,
            &[],
            b"Text filename in MsgText (Enter cancels): ",
        )
        .await?;
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Ok(());
        }
        if name.contains(['\\', '/', ':'])
            || !Path::new(&name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
        {
            return Notice::Invalid.show(login, io).await;
        }
        let paths = self.system.paths.clone();
        let charset = self.system.writer.charset;
        let text = tokio::task::spawn_blocking(move || -> Result<String> {
            const LIMIT: u64 = 65_536;
            let directory = SysPath::new(paths.resolve_existing("MsgText")?)?;
            let file = std::fs::File::open(directory.resolve_existing(&name)?)?;
            let mut bytes = Vec::new();
            file.take(LIMIT + 1).read_to_end(&mut bytes)?;
            anyhow::ensure!(bytes.len() as u64 <= LIMIT, "oversized message text file");
            Ok(charset.decode(&bytes, ControlMode::Text)?)
        })
        .await?;
        match text {
            Ok(text) => {
                if !draft.append(text_lines(&text)) {
                    Notice::TooLong.show(login, io).await?;
                }
                Ok(())
            }
            Err(error) => {
                tracing::warn!(actor = user.id, %error, "could not insert text file into draft");
                Notice::FileError.show(login, io).await
            }
        }
    }
}

pub(super) async fn editor_help<R, W>(
    displays: &crate::login_display::LoginDisplays,
    io: &mut LoginIo<R, W>,
    user: &User,
    help: DisplayFileKeyword,
) -> Result<bool>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    displays
        .show(
            help,
            &mut io.keys,
            &mut io.writer,
            &io.caps,
            io.charset,
            Some(user),
            &mut io.rip_assets_sent,
        )
        .await
}

pub(super) fn text_lines(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .split_terminator(['\r', '\n'])
        .map(safe_line)
        .collect()
}

pub(super) fn quote(original: &max_store::messages::Message) -> Vec<String> {
    let initials: String = original
        .data
        .from_name
        .split_whitespace()
        .filter_map(|part| part.chars().find(|ch| ch.is_alphanumeric()))
        .take(8)
        .flat_map(char::to_uppercase)
        .collect();
    content_lines(original)
        .into_iter()
        .map(|line| format!("{initials}> {line}"))
        .collect()
}

async fn append_lines<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    user: &User,
    draft: &mut Draft,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(
        &login.displays,
        StringId::WriteBody,
        &[],
        b"\r\nEnter message text. An empty line or single dot opens the edit menu; dot-space inserts a blank line.\r\n",
    )
    .await?;
    let width = usize::from(screen_settings(user, io.caps.screen_size).width);
    let mut carry = String::new();
    loop {
        let number = (draft.lines.len() + 1).to_string();
        io.prompt(
            &login.displays,
            StringId::BoredNumber,
            &[Param::Text(&number)],
            b"%s: ",
        )
        .await?;
        let mut options = LineOptions::new(width.min(80).saturating_sub(number.len() + 3).max(8));
        options.initial = std::mem::take(&mut carry);
        options.word_wrap = true;
        let mut terminal = Terminal::new(&mut io.writer, io.caps.video_mode(), io.charset);
        let line = match read_line(&mut io.keys, &mut terminal, options).await? {
            LineOutcome::Done(line) if line.is_empty() || line == "." => return Ok(()),
            LineOutcome::Done(line) if line == ". " => String::new(),
            LineOutcome::Done(line) => line,
            LineOutcome::Wrapped { line, carry: next } => {
                terminal.write_text("\r\n").await?;
                terminal.flush().await?;
                carry = next;
                line
            }
            LineOutcome::Pending | LineOutcome::Hotkey(_) => unreachable!("word-wrap input"),
        };
        if !draft.append(vec![safe_line(&line)]) {
            return Notice::TooLong.show(login, io).await;
        }
    }
}

async fn list<R, W>(login: &Login, io: &mut LoginIo<R, W>, user: &User, draft: &Draft) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let caps = &io.caps;
    let mut terminal = Terminal::new(&mut io.writer, caps.video_mode(), io.charset);
    let mut output = PagedOutput::new(
        &mut terminal,
        &mut io.keys,
        screen_settings(user, caps.screen_size),
    );
    let header = login.displays.plain_text(
        StringId::BoredHeader,
        &[
            Param::Text(&safe_line(&draft.data.from_name)),
            Param::Text(&safe_line(&draft.data.to_name)),
            Param::Text(&safe_line(&draft.data.subject)),
        ],
        b"\r\nFrom: %s\r\nTo: %s\r\nSubject: %s\r\n",
        io.language,
    )?;
    if output.write(&header.replace("\r\n", "\n")).await? == Flow::Stop {
        return Ok(());
    }
    for (index, line) in draft.lines.iter().enumerate() {
        let row = login.displays.plain_text(
            StringId::WriteListedLine,
            &[Param::Text(&(index + 1).to_string()), Param::Text(line)],
            b"%s: %s\r\n",
            io.language,
        )?;
        if output.write(&row.replace("\r\n", "\n")).await? == Flow::Stop {
            break;
        }
    }
    Ok(())
}

async fn edit_line<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    draft: &mut Draft,
    command: C,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let number = prompt(
        login,
        io,
        StringId::WriteLineNumber,
        &[],
        b"Line number (Enter cancels): ",
    )
    .await?;
    if number.trim().is_empty() {
        return Ok(());
    }
    let max = draft.lines.len() + usize::from(command == C::EditInsert);
    let Ok(index @ 1..) = number.trim().parse::<usize>() else {
        return Notice::Invalid.show(login, io).await;
    };
    if index > max {
        return Notice::Invalid.show(login, io).await;
    }
    let at = index - 1;
    if command == C::EditDelete {
        let last = prompt(
            login,
            io,
            StringId::BoredDeleteEnd,
            &[],
            b"Last line (Enter uses first): ",
        )
        .await?;
        let end = if last.trim().is_empty() {
            index
        } else if let Ok(end) = last.trim().parse::<usize>()
            && (index..=max).contains(&end)
        {
            end
        } else {
            return Notice::Invalid.show(login, io).await;
        };
        draft.lines.drain(at..end);
        return Ok(());
    }
    let (end, line) = if command == C::EditInsert {
        (at, replacement_line(login, io).await?)
    } else {
        let old = &draft.lines[at];
        io.prompt(
            &login.displays,
            StringId::WriteListedLine,
            &[Param::Text(&index.to_string()), Param::Text(old)],
            b"%s: %s\r\n",
        )
        .await?;
        let search = prompt(
            login,
            io,
            StringId::BoredSearch,
            &[],
            b"Find text (Enter prepends): ",
        )
        .await?;
        let Some(start) = old.to_ascii_lowercase().find(&search.to_ascii_lowercase()) else {
            return Notice::Invalid.show(login, io).await;
        };
        let line = replacement_line(login, io).await?;
        let mut result = old.clone();
        result.replace_range(start..start + search.len(), &line);
        (at + 1, result)
    };
    if !draft.replace(at..end, vec![line]) {
        return Notice::TooLong.show(login, io).await;
    }
    Ok(())
}

async fn replacement_line<R, W>(login: &Login, io: &mut LoginIo<R, W>) -> Result<String>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    io.prompt(&login.displays, StringId::WriteLine, &[], b"Line text: ")
        .await?;
    Ok(safe_line(&io.long_line(Echo::Normal, 1024).await?))
}
