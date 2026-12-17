use std::ops::Range;

use anyhow::Result;
use imp_config::DisplayFileKeyword;
use imp_display::language::StringId;
use imp_store::{messages::Message, users::User};
use imp_term::{Key, TerminalEncoder, VideoMode};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::login::{Login, LoginIo};

use super::{
    message_editor::{editor_help, quote},
    message_reader::{safe_line, screen_settings},
    message_write::{Draft, MAX_DRAFT_BYTES, MAX_DRAFT_LINES},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Exit {
    Save,
    Abort,
    Menu,
}

enum Action {
    Continue,
    Bell,
    Help,
    Exit(Exit),
}

struct Editor {
    text: Vec<char>,
    cursor: usize,
    top: usize,
    width: usize,
    height: usize,
    insert: bool,
    prefix: Option<u8>,
    quote: Vec<String>,
    quote_top: Option<usize>,
    copied: bool,
}

impl Editor {
    fn new(lines: &[String], quote: Vec<String>, width: usize, height: usize) -> Self {
        let text: Vec<_> = lines.join("\n").chars().collect();
        Self {
            cursor: text.len(),
            text,
            top: 0,
            width,
            height,
            insert: true,
            prefix: None,
            quote,
            quote_top: None,
            copied: false,
        }
    }

    fn replace(&mut self, range: Range<usize>, chars: &[char]) -> Action {
        let prospective = self.text[..range.start]
            .iter()
            .chain(chars.iter())
            .chain(&self.text[range.end..]);
        if prospective.clone().map(|ch| ch.len_utf8()).sum::<usize>() >= MAX_DRAFT_BYTES
            || prospective.filter(|&&ch| ch == '\n').count() >= MAX_DRAFT_LINES
        {
            return Action::Bell;
        }
        self.cursor = range.start + chars.len();
        self.text.splice(range, chars.iter().copied());
        Action::Continue
    }

    fn quote_height(&self) -> usize {
        (self.height / 3).clamp(1, self.quote.len().max(1))
    }

    fn page_height(&self) -> usize {
        self.height - 1 - self.quote_top.map_or(0, |_| self.quote_height() + 1)
    }

    fn vertical(&mut self, rows: &[Range<usize>], offset: isize) {
        let row = row_at(rows, self.cursor);
        let target = row.saturating_add_signed(offset).min(rows.len() - 1);
        if target != row {
            let col = self.cursor - rows[row].start;
            let end = rows[target].end
                - usize::from(
                    rows.get(target + 1)
                        .is_some_and(|next| next.start == rows[target].end),
                );
            self.cursor = (rows[target].start + col).min(end);
        }
    }

    fn page(&mut self, rows: &[Range<usize>], down: bool) {
        let quote_height = self.quote_height();
        if let Some(top) = &mut self.quote_top {
            *top = if down {
                (*top + quote_height).min(self.quote.len().saturating_sub(quote_height))
            } else {
                top.saturating_sub(quote_height)
            };
        } else {
            let step = isize::try_from(self.page_height()).unwrap_or(isize::MAX);
            self.vertical(rows, if down { step } else { -step });
        }
    }

    fn word_left(&self) -> usize {
        let mut position = self.cursor;
        while position > 0 && self.text[position - 1].is_whitespace() {
            position -= 1;
        }
        while position > 0 && !self.text[position - 1].is_whitespace() {
            position -= 1;
        }
        position
    }

    fn word_right(&self) -> usize {
        let skip_word = self.text[self.cursor..]
            .iter()
            .take_while(|ch| !ch.is_whitespace())
            .count();
        let end = self.cursor + skip_word;
        end + self.text[end..]
            .iter()
            .take_while(|ch| ch.is_whitespace())
            .count()
    }

    fn chord(&mut self, prefix: u8, key: Key, row: &Range<usize>) -> Action {
        let letter = match key {
            Key::Char(ch) => ch.to_ascii_uppercase(),
            Key::Control(ch @ 1..=26) => char::from(b'A' + ch - 1),
            Key::Backspace => 'H',
            _ => return Action::Bell,
        };
        match (prefix, letter) {
            (b'K', 'S' | 'D') => return Action::Exit(Exit::Save),
            (b'K', 'Q') => return Action::Exit(Exit::Abort),
            (b'K', 'H') => return Action::Exit(Exit::Menu),
            (b'K', '?') => return Action::Help,
            (b'K', 'R') if !self.quote.is_empty() => {
                self.quote_top = self.quote_top.is_none().then_some(0);
            }
            (b'K', 'C') if let Some(top) = self.quote_top => {
                let mut excerpt =
                    self.quote[top..(top + self.quote_height()).min(self.quote.len())].join("\n");
                excerpt.push('\n');
                let action = self.replace(
                    self.cursor..self.cursor,
                    &excerpt.chars().collect::<Vec<_>>(),
                );
                self.copied |= matches!(action, Action::Continue);
                return action;
            }
            (b'Q', 'S') => self.cursor = row.start,
            (b'Q', 'D') => self.cursor = row.end,
            (b'Q', 'Y') => return self.replace(self.cursor..row.end, &[]),
            _ => return Action::Bell,
        }
        Action::Continue
    }

    fn apply(&mut self, key: Key, rows: &[Range<usize>]) -> Action {
        let row = &rows[row_at(rows, self.cursor)];
        if let Some(prefix) = self.prefix.take() {
            return self.chord(prefix, key, row);
        }
        match key {
            Key::Control(ch @ (0x0b | 0x11)) => self.prefix = Some(b'A' + ch - 1),
            Key::Control(0x1a) => return Action::Exit(Exit::Save),
            Key::Escape => return Action::Exit(Exit::Abort),
            Key::Function(10) => return Action::Exit(Exit::Menu),
            Key::Function(1) | Key::Control(0x0e | 0x0f) => return Action::Help,
            Key::Insert | Key::Control(0x16) => self.insert = !self.insert,
            Key::Up | Key::Control(0x05) => self.vertical(rows, -1),
            Key::Down | Key::Control(0x18) => self.vertical(rows, 1),
            Key::PageUp | Key::Control(0x12) => self.page(rows, false),
            Key::PageDown | Key::Control(0x03) => self.page(rows, true),
            Key::Left | Key::Control(0x13) => self.cursor = self.cursor.saturating_sub(1),
            Key::Right | Key::Control(0x04) => self.cursor = (self.cursor + 1).min(self.text.len()),
            Key::Control(0x01) => self.cursor = self.word_left(),
            Key::Control(0x06) => self.cursor = self.word_right(),
            Key::Home => self.cursor = row.start,
            Key::End => self.cursor = row.end,
            Key::Backspace if self.cursor > 0 => {
                return self.replace(self.cursor - 1..self.cursor, &[]);
            }
            Key::Delete | Key::Control(0x07) if self.cursor < self.text.len() => {
                return self.replace(self.cursor..self.cursor + 1, &[]);
            }
            Key::Control(0x14) => return self.replace(self.cursor..self.word_right(), &[]),
            Key::Control(0x19) => {
                let end = row.end + usize::from(self.text.get(row.end) == Some(&'\n'));
                return self.replace(row.start..end, &[]);
            }
            Key::Enter => return self.replace(self.cursor..self.cursor, &['\n']),
            Key::Tab => {
                let count = 8 - ((self.cursor - row.start) % 8);
                return self.replace(self.cursor..self.cursor, &[' '; 8][..count]);
            }
            Key::Char(ch) if !ch.is_control() => {
                let overwrite =
                    !self.insert && self.text.get(self.cursor).is_some_and(|c| *c != '\n');
                return self.replace(self.cursor..self.cursor + usize::from(overwrite), &[ch]);
            }
            _ => {}
        }
        Action::Continue
    }

    fn frame(
        &mut self,
        encoder: &TerminalEncoder,
        rows: &[Range<usize>],
        status: &str,
    ) -> Result<Vec<u8>> {
        let cursor_row = row_at(rows, self.cursor);
        let page_height = self.page_height();
        self.top = self
            .top
            .clamp((cursor_row + 1).saturating_sub(page_height), cursor_row);
        let mut frame = encoder.clear_screen();
        let mut draw = |row, text: &str| -> Result<()> {
            frame.extend(encoder.cursor_position(u16::try_from(row)?, 1)?);
            frame.extend(encoder.encode_text(&text.chars().take(self.width).collect::<String>())?);
            Ok(())
        };
        for (index, row) in rows.iter().skip(self.top).take(page_height).enumerate() {
            draw(
                index + 1,
                &safe_line(&self.text[row.clone()].iter().collect::<String>()),
            )?;
        }

        if let Some(top) = self.quote_top {
            draw(page_height + 1, &"-".repeat(self.width))?;
            for (index, line) in self
                .quote
                .iter()
                .skip(top)
                .take(self.quote_height())
                .enumerate()
            {
                draw(page_height + 2 + index, line)?;
            }
        }
        draw(self.height, status)?;
        frame.extend(encoder.cursor_position(
            u16::try_from(cursor_row - self.top + 1)?,
            u16::try_from(self.cursor - rows[cursor_row].start + 1)?,
        )?);
        Ok(frame)
    }
}

fn row_at(rows: &[Range<usize>], cursor: usize) -> usize {
    rows.partition_point(|row| row.start <= cursor) - 1
}

fn visual_rows(text: &[char], width: usize) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let mut offset = 0;
    for line in text.split(|&ch| ch == '\n') {
        let mut start = 0;
        while line.len() - start > width {
            let limit = start + width;
            let end = line[start..limit]
                .iter()
                .rposition(|ch| ch.is_whitespace())
                .map_or(limit, |space| start + space + 1);
            rows.push(offset + start..offset + end);
            start = end;
        }
        rows.push(offset + start..offset + line.len());
        offset += line.len() + 1;
    }
    rows
}

pub(super) async fn edit<R, W>(
    login: &Login,
    io: &mut LoginIo<R, W>,
    user: &User,
    draft: &mut Draft,
    source: Option<&Message>,
) -> Result<Exit>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let displays = &login.displays;
    let geometry = screen_settings(user, io.caps.screen_size);
    let max_dimension = if io.caps.video_mode() == VideoMode::Avatar {
        255
    } else {
        256
    };
    let width = usize::from(geometry.width.clamp(10, max_dimension) - 1);
    let height = usize::from(geometry.length.clamp(6, max_dimension));
    let original = source.map_or_else(Vec::new, |message| {
        let text: Vec<_> = quote(message).join("\n").chars().collect();
        visual_rows(&text, width)
            .into_iter()
            .map(|row| text[row].iter().collect())
            .collect()
    });
    let mut editor = Editor::new(&draft.lines, original, width, height);
    let encoder = TerminalEncoder::new(io.caps.video_mode(), io.charset);
    loop {
        let rows = visual_rows(&editor.text, width);
        let (id, fallback) = if editor.insert {
            (StringId::MaxedInsert, b"MaxEd INS ^K? Help".as_slice())
        } else {
            (StringId::MaxedOverwrite, b"MaxEd OVR ^K? Help".as_slice())
        };
        let mut status = displays.plain_text(id, &[], fallback, io.language)?;
        if let Some(prefix) = editor.prefix {
            status = format!("^{} {status}", char::from(prefix));
        }
        io.write(&editor.frame(&encoder, &rows, &status)?).await?;
        match editor.apply(io.keys.read_key().await?, &rows) {
            Action::Continue => {}
            Action::Bell => io.write(b"\x07").await?,
            Action::Help => {
                io.write(&encoder.clear_screen()).await?;
                if !editor_help(login, io, user, DisplayFileKeyword::MaxedHelp).await? {
                    io.prompt(displays, StringId::MaxedHelp, &[],
                        b"^KS Save  ^KQ Abort  ^KH Edit menu\r\n^KR Quote window  ^KC Copy quote page\r\n").await?;
                }
                io.prompt(
                    displays,
                    StringId::MaxedResume,
                    &[],
                    b"\r\nPress any key to return.\r\n",
                )
                .await?;
                io.keys.read_key().await?;
            }
            Action::Exit(exit) => {
                if exit != Exit::Abort {
                    let lines = editor
                        .text
                        .split(|&ch| ch == '\n')
                        .map(|line| safe_line(&line.iter().collect::<String>()))
                        .collect();
                    if !draft.replace(0..draft.lines.len(), lines) {
                        io.write(b"\x07").await?;
                        continue;
                    }
                    draft.quoted |= editor.copied;
                }
                io.write(&encoder.clear_screen()).await?;
                return Ok(exit);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use imp_config::{MaxCtlSettings, SystemConfig};
    use imp_paths::SysPath;
    use imp_store::{
        messages::{Message, MessageData},
        password::PasswordHash,
    };
    use imp_term::{
        Capabilities, KeyDecoder, KeyReader, OutputCharset,
        avatar::AvatarTranslator,
        harness::{SessionHarness, VirtualScreen},
    };

    #[test]
    fn maxed_positions_the_avatar_cursor_and_draws_wrapped_rows() -> Result<()> {
        let mut editor = Editor::new(&["one two three four five".into()], Vec::new(), 19, 9);
        let rows = visual_rows(&editor.text, 19);
        let frame = editor.frame(
            &TerminalEncoder::new(VideoMode::Avatar, OutputCharset::Cp437),
            &rows,
            "MaxEd",
        )?;
        let mut screen = VirtualScreen::new(9, 20, OutputCharset::Cp437);
        let ansi = TerminalEncoder::new(VideoMode::Ansi, OutputCharset::Cp437);
        screen.feed(&AvatarTranslator::new(ansi).translate(&frame));
        assert_eq!(screen.row_text(0), "one two three four");
        assert_eq!(screen.row_text(1), "five");
        assert_eq!(screen.cursor(), (1, 4));
        Ok(())
    }

    #[tokio::test]
    async fn maxed_wraps_moves_deletes_quotes_and_saves() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("max.ctl");
        std::fs::write(&path, "System Section\n Name Test\nEnd System Section\n")?;
        let (config, _) = SystemConfig::load(path)?;
        let settings = MaxCtlSettings::parse(&config)?;
        let login = Login::new(
            &config,
            &settings,
            SysPath::new(dir.path())?,
            imp_store::Database::open(dir.path().join("max.db"))?,
        )
        .await?;
        let user = User::new(
            "Test",
            PasswordHash::hash("test password")?,
            "2026-01-01T00:00:00".parse()?,
        );
        let (mut caller, bbs) = SessionHarness::with_size(9, 20, OutputCharset::Utf8);
        let (reader, writer) = tokio::io::split(bbs);
        let caps = Capabilities {
            ansi: true,
            screen_size: Some((9, 20)),
            ..Capabilities::default()
        };
        let mut io = LoginIo {
            mex: crate::mex::State::new(0, None),
            local: false,
            transport: imp_config::Transport::Telnet,
            peer: std::net::Ipv4Addr::LOCALHOST.into(),
            idle_timeout: std::time::Duration::from_secs(60),
            keys: KeyReader::new(reader, KeyDecoder::new(OutputCharset::Utf8)),
            writer,
            rip_assets_sent: std::collections::HashSet::new(),
            detected: caps.clone(),
            caps,
            charset: OutputCharset::Utf8,
            language: 0,
            control: None,
            broadcasts: tokio::sync::mpsc::channel(1).1,
            snoop: std::sync::Arc::default(),
        };
        let mut draft = Draft {
            original: Some(Message {
                id: 1,
                area_id: 1,
                number: 1,
                uid: 1,
                data: MessageData {
                    body: "The original".into(),
                    ..MessageData::default()
                },
            }),
            ..Draft::default()
        };
        let session = async {
            let source = draft.original.clone();
            let exit = edit(&login, &mut io, &user, &mut draft, source.as_ref()).await?;
            anyhow::Ok((exit, draft.lines))
        };
        let input = async {
            caller.expect("MaxEd INS").await?;
            caller.send("alpha beta gamma delta").await?;
            caller.expect("delta").await?;
            assert_eq!(caller.screen().row_text(0), "alpha beta gamma");
            assert_eq!(caller.screen().row_text(1), "delta");
            caller.send(b"\x1b[H\x1b[3~D\x1b[F\r\x0br").await?;
            caller.expect("> The original").await?;
            caller.send(b"\x0bc\x0bs").await
        };
        let (state, ()) = tokio::try_join!(session, async { Ok(input.await?) })?;
        assert_eq!(
            state,
            (
                Exit::Save,
                vec![
                    "alpha beta gamma Delta".into(),
                    "> The original".into(),
                    String::new()
                ]
            )
        );
        Ok(())
    }
}
