mod catalog;

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use catalog::{Group, Row, Shape, Sources, Target};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use imp_config::{ConfigCheck, Directive, Severity, SystemConfig, lex};
use imp_core::charset::ControlMode;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::widgets::{Block, List, ListState, Paragraph, Wrap};

use crate::ctl::{Control, charset};
use crate::edit::Edits;
use crate::ui::printable;

pub(crate) struct Guided {
    group: usize,
    selected: usize,
    rows: Vec<Row>,
    draft: Option<Draft>,
    input: Option<Input>,
    pane: Pane,
    help: bool,
    status: String,
}

struct Draft {
    file: PathBuf,
    bytes: Vec<u8>,
    config: SystemConfig,
    check: ConfigCheck,
    changes: Vec<String>,
}

struct Input {
    target: Target,
    label: String,
    text: String,
    cursor: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Settings,
    Review,
    Diagnostics,
}

impl Guided {
    pub(crate) fn open(control: &Control) -> Result<Self> {
        let mut guided = Self {
            group: 0,
            selected: 0,
            rows: Vec::new(),
            draft: None,
            input: None,
            pane: Pane::Settings,
            help: false,
            status: String::new(),
        };
        guided.rebuild(control)?;
        Ok(guided)
    }

    fn group(&self) -> Group {
        Group::ALL[self.group]
    }

    fn rebuild(&mut self, control: &Control) -> Result<()> {
        let sources = Sources {
            control,
            draft: self
                .draft
                .as_ref()
                .map(|draft| (draft.file.as_path(), draft.bytes.as_slice())),
        };
        self.rows = if let Some(draft) = &self.draft {
            catalog::rows(&draft.config, &sources, self.group())
        } else {
            let entry = control.entry();
            let (config, _) = control
                .load_candidate(
                    entry,
                    control.bytes(entry).context("Entry source unavailable")?,
                )
                .map_err(|error| anyhow::anyhow!("Cannot load editor at {}", error.location))?;
            catalog::rows(&config, &sources, self.group())
        };
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        Ok(())
    }

    pub(crate) fn key(&mut self, key: KeyEvent, edits: &mut Edits) -> bool {
        if self.help {
            if matches!(key.code, KeyCode::Esc | KeyCode::F(1)) {
                self.help = false;
            }
            return false;
        }
        if self.input.is_some() {
            self.input_key(key, edits.control.as_ref());
            return false;
        }
        let result = match key.code {
            KeyCode::Esc if self.pane != Pane::Settings => {
                self.pane = Pane::Settings;
                self.selected = self.selected.min(self.rows.len().saturating_sub(1));
                Ok(())
            }
            KeyCode::Esc | KeyCode::F(2) => {
                if self.draft.is_none() {
                    return true;
                }
                self.status = "Save from Review or press D to discard before leaving.".into();
                Ok(())
            }
            KeyCode::F(1) => {
                self.help = true;
                Ok(())
            }
            KeyCode::F(3) => {
                self.pane = Pane::Diagnostics;
                self.selected = 0;
                Ok(())
            }
            KeyCode::Char('r' | 'R') => {
                self.pane = Pane::Review;
                self.selected = 0;
                Ok(())
            }
            KeyCode::Char('d' | 'D') if self.draft.is_some() => {
                self.draft = None;
                self.pane = Pane::Settings;
                self.status = "Discarded without writing.".into();
                edits
                    .control
                    .as_ref()
                    .map_or(Ok(()), |control| self.rebuild(control))
            }
            KeyCode::Left | KeyCode::BackTab if self.pane == Pane::Settings => {
                self.move_group(Group::ALL.len() - 1, edits.control.as_ref())
            }
            KeyCode::Right | KeyCode::Tab if self.pane == Pane::Settings => {
                self.move_group(1, edits.control.as_ref())
            }
            KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                Ok(())
            }
            KeyCode::Down => {
                self.selected = (self.selected + 1).min(self.items(edits).len().saturating_sub(1));
                Ok(())
            }
            KeyCode::Enter if self.pane == Pane::Review => self.save(edits),
            KeyCode::Enter | KeyCode::Insert if self.pane == Pane::Settings => {
                self.open_input(key.code == KeyCode::Insert)
            }
            KeyCode::Delete if self.pane == Pane::Settings => self.remove(edits.control.as_ref()),
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.status = format!("{error:#}");
        }
        false
    }

    fn move_group(&mut self, step: usize, control: Option<&Control>) -> Result<()> {
        self.group = (self.group + step) % Group::ALL.len();
        self.selected = 0;
        control.map_or(Ok(()), |control| self.rebuild(control))
    }

    fn open_input(&mut self, add: bool) -> Result<()> {
        let row = self
            .rows
            .get(self.selected)
            .context("No setting selected")?;
        let target = if add {
            row.add
                .as_ref()
                .context("Select a section header to insert a setting in that section")?
        } else {
            &row.edit
        };
        self.input = Some(Input {
            target: target.clone(),
            label: row.label.clone(),
            text: target.text.clone(),
            cursor: target.text.len(),
        });
        self.status = if target.masked {
            "Existing value hidden. Type the full replacement statement, or Esc to keep it.".into()
        } else {
            String::new()
        };
        Ok(())
    }

    fn input_key(&mut self, key: KeyEvent, control: Option<&Control>) {
        let Some(input) = self.input.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Esc => {
                self.input = None;
                self.status.clear();
            }
            KeyCode::F(1) => self.help = true,
            KeyCode::Enter
                if key.modifiers.contains(KeyModifiers::ALT)
                    && matches!(input.target.shape, Shape::Block(_)) =>
            {
                input.insert('\n');
            }
            KeyCode::Enter => {
                let target = input.target.clone();
                let text = input.text.clone();
                let label = input.label.clone();
                let result = control
                    .context("The control source is unavailable")
                    .and_then(|control| self.stage(control, &target, Some(&text), &label));
                match result {
                    Ok(()) => self.input = None,
                    Err(error) => self.status = error.to_string(),
                }
            }
            KeyCode::Home => input.cursor = 0,
            KeyCode::End => input.cursor = input.text.len(),
            KeyCode::Left => input.cursor = input.previous(),
            KeyCode::Right => input.cursor = input.next(),
            KeyCode::Backspace => {
                let previous = input.previous();
                input.text.drain(previous..input.cursor);
                input.cursor = previous;
            }
            KeyCode::Delete => {
                input.text.drain(input.cursor..input.next());
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                input.text.clear();
                input.cursor = 0;
            }
            KeyCode::Char(ch)
                if !ch.is_control()
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::ALT | KeyModifiers::CONTROL) =>
            {
                input.insert(ch);
            }
            _ => {}
        }
    }

    fn remove(&mut self, control: Option<&Control>) -> Result<()> {
        let row = self
            .rows
            .get(self.selected)
            .context("No setting selected")?;
        let span = row.remove.clone().context("This entry cannot be removed")?;
        let mut target = row.edit.clone();
        target.span = span;
        let label = format!("Remove {}", row.label);
        self.stage(
            control.context("The control source is unavailable")?,
            &target,
            None,
            &label,
        )
    }

    fn stage(
        &mut self,
        control: &Control,
        target: &Target,
        text: Option<&str>,
        label: &str,
    ) -> Result<()> {
        ensure!(
            self.draft
                .as_ref()
                .is_none_or(|draft| draft.file == target.file),
            "Save or discard the current file before editing another source"
        );
        let original = control
            .bytes(&target.file)
            .context("Missing configuration source")?;
        let current = self
            .draft
            .as_ref()
            .map_or(original, |draft| draft.bytes.as_slice());
        let change = if let Some(text) = text {
            validate_input(target, text)?;
            replacement(target, current, text)?
        } else {
            Vec::new()
        };
        let mut bytes = current.to_vec();
        bytes.splice(target.span.clone(), change);
        if bytes == original {
            self.draft = None;
            self.status = "No changes to save.".into();
            return self.rebuild(control);
        }
        if current == bytes {
            return Ok(());
        }
        let (config, _) = control
            .load_candidate(&target.file, &bytes)
            .map_err(|error| {
                anyhow::anyhow!(
                    "Invalid control structure at {}; no edit was staged",
                    error.location
                )
            })?;
        let check = control.check_candidate(&target.file, &bytes);
        let mut changes = self
            .draft
            .take()
            .map_or_else(Vec::new, |draft| draft.changes);
        let detail = match text {
            Some(text) if catalog::sensitive(target, text) => " (hidden)".into(),
            Some(text) => format!(": {}", text.lines().next().unwrap_or_default()),
            None => String::new(),
        };
        changes.push(format!(
            "{}:{} | {label}{detail}",
            filename(&target.file),
            target.line
        ));
        self.status = format!(
            "{} staged. {} error(s), {} warning(s). F3: Diagnostics; R: Review.",
            label,
            check.count(Severity::Error),
            check.count(Severity::Warning)
        );
        self.draft = Some(Draft {
            file: target.file.clone(),
            bytes,
            config,
            check,
            changes,
        });
        self.rebuild(control)
    }

    fn save(&mut self, edits: &mut Edits) -> Result<()> {
        let draft = self
            .draft
            .as_ref()
            .context("No settings have been staged")?;
        ensure!(
            !draft.check.has_errors(),
            "Fix the configuration errors shown in Diagnostics before saving"
        );
        let control = edits
            .control
            .as_ref()
            .context("The control source is unavailable")?;
        let saved = control.save_file(&draft.file, &draft.bytes)?;
        let name = filename(&draft.file);
        *edits = Edits::open(control.entry());
        self.draft = None;
        self.pane = Pane::Settings;
        self.selected = 0;
        self.status = format!(
            "Saved {name}; restart impd. Backup: {}{}",
            saved.backup.display(),
            saved.sync_error.map_or_else(String::new, |error| format!(
                " (directory sync failed: {error})"
            ))
        );
        edits
            .control
            .as_ref()
            .map_or(Ok(()), |control| self.rebuild(control))
    }

    pub(crate) fn draw(&self, frame: &mut Frame<'_>, edits: &Edits) {
        let [title, body, status, guide] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(if self.status.is_empty() { 0 } else { 4 }),
            Constraint::Length(3),
        ])
        .areas(frame.area());
        let group = self.group();
        frame.render_widget(
            Paragraph::new(format!(
                "{} / {}  {}",
                self.group + 1,
                Group::ALL.len(),
                group.title()
            ))
            .block(Block::bordered().title("impcfg | Whole-BBS editors")),
            title,
        );
        if self.help {
            frame.render_widget(
                Paragraph::new(group.help())
                    .block(Block::bordered().title("Context help"))
                    .wrap(Wrap { trim: true }),
                body,
            );
        } else if let Some(input) = &self.input {
            let text = if catalog::sensitive(&input.target, &input.text) {
                format!(
                    "{} ********",
                    input.target.keyword.as_deref().unwrap_or_default()
                )
            } else {
                input.visible()
            };
            frame.render_widget(
                Paragraph::new(text)
                    .block(Block::bordered().title(format!(
                        "{} | {}:{}",
                        printable(&input.label),
                        filename(&input.target.file),
                        input.target.line
                    )))
                    .wrap(Wrap { trim: false }),
                body,
            );
        } else {
            let label = match self.pane {
                Pane::Settings => group.title(),
                Pane::Review => "Review | Enter saves the current source",
                Pane::Diagnostics => "Diagnostics | source locations",
            };
            let list = List::new(self.items(edits))
                .block(Block::bordered().title(label))
                .highlight_symbol("> ");
            let mut state = ListState::default().with_selected(Some(self.selected));
            frame.render_stateful_widget(list, body, &mut state);
        }
        frame.render_widget(
            Paragraph::new(printable(&self.status)).wrap(Wrap { trim: true }),
            status,
        );
        let keys = if self.help {
            "F1/Esc: Close help"
        } else if self.input.is_some() {
            "Enter: Stage  Alt+Enter: New block line  Left/Right: Cursor  Ctrl+U: Clear  Esc: Cancel  F1: Help"
        } else if self.pane == Pane::Settings {
            "Left/Right: Group  Up/Down: Select  Enter: Edit  Ins: Add to section  Del: Remove\nR: Review  F3: Diagnostics  D: Discard  F1: Help  F2/Esc: Back"
        } else {
            "Enter: Save in Review  Up/Down: Select  Esc: Back  R: Review  F3: Diagnostics  D: Discard"
        };
        frame.render_widget(Paragraph::new(keys).wrap(Wrap { trim: true }), guide);
    }

    fn items(&self, edits: &Edits) -> Vec<String> {
        match self.pane {
            Pane::Settings => self
                .rows
                .iter()
                .map(|row| {
                    format!(
                        "{} | {}:{}",
                        printable(&row.label),
                        filename(&row.edit.file),
                        row.edit.line
                    )
                })
                .collect(),
            Pane::Review => self.draft.as_ref().map_or_else(
                || vec!["No staged changes.".into()],
                |draft| {
                    let mut lines = vec![format!(
                        "{} | {} error(s), {} warning(s)",
                        filename(&draft.file),
                        draft.check.count(Severity::Error),
                        draft.check.count(Severity::Warning)
                    )];
                    lines.extend(draft.changes.iter().map(|change| printable(change)));
                    lines
                },
            ),
            Pane::Diagnostics => {
                let check = self
                    .draft
                    .as_ref()
                    .map_or_else(|| edits.check(), |draft| &draft.check);
                if check.diagnostics.is_empty() {
                    vec!["No configuration diagnostics.".into()]
                } else {
                    check
                        .diagnostics
                        .iter()
                        .map(crate::ui::diagnostic_line)
                        .collect()
                }
            }
        }
    }
}

impl Input {
    fn previous(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next(&self) -> usize {
        self.cursor
            + self.text[self.cursor..]
                .chars()
                .next()
                .map_or(0, char::len_utf8)
    }

    fn insert(&mut self, ch: char) {
        self.text.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    fn visible(&self) -> String {
        let text = format!(
            "{}|{}",
            &self.text[..self.cursor],
            &self.text[self.cursor..]
        );
        text.lines().map(printable).collect::<Vec<_>>().join("\n")
    }
}

fn validate_input(target: &Target, text: &str) -> Result<()> {
    let text = text.trim();
    ensure!(
        !text.is_empty(),
        "A statement is required; use Delete to remove it"
    );
    let tokens = lex(&target.file, format!("\u{feff}{text}").as_bytes())
        .map_err(|error| anyhow::anyhow!("Invalid syntax at column {}", error.location.column))?;
    let statement = |line: &[imp_config::Token]| {
        line.split_first().map(|(keyword, arguments)| Directive {
            keyword: keyword.clone(),
            arguments: arguments.to_vec(),
        })
    };
    match target.shape {
        Shape::Statement(section) => {
            ensure!(
                tokens.len() == 1 && !text.contains('\n'),
                "Enter one configuration statement"
            );
            let directive = tokens
                .first()
                .and_then(|line| statement(line))
                .context("Enter a configuration statement")?;
            ensure!(
                !directive.keyword.quoted
                    && target
                        .keyword
                        .as_ref()
                        .is_none_or(|word| directive.keyword.is_keyword(word)),
                "Keep the original keyword when editing a statement"
            );
            ensure!(
                catalog::statement_group(section, &directive).is_some(),
                "This keyword is not supported in this editor"
            );
        }
        Shape::Block(kind) | Shape::Header(kind) => {
            let header = tokens
                .first()
                .and_then(|line| line.first())
                .context("Enter a section header")?;
            ensure!(
                !header.quoted && section_matches(kind, &header.text),
                "Keep the original section type"
            );
            if matches!(target.shape, Shape::Header(_)) {
                ensure!(
                    tokens.len() == 1 && !text.contains('\n'),
                    "Enter one section header"
                );
            } else {
                ensure!(tokens.len() >= 2 && tokens.last().is_some_and(|line| {
                    matches!(line.as_slice(), [end, name] if end.is_keyword("end") && !name.quoted && section_matches(kind, &name.text))
                }),
                    "Finish the section with End and its type");
                for directive in tokens[1..tokens.len() - 1]
                    .iter()
                    .filter_map(|line| statement(line))
                {
                    ensure!(
                        catalog::statement_group(Some(kind), &directive).is_some(),
                        "A block contains an unsupported keyword"
                    );
                }
            }
        }
    }
    Ok(())
}

fn section_matches(kind: imp_config::SectionKind, text: &str) -> bool {
    use imp_config::SectionKind;
    let names = match kind {
        SectionKind::System => "system",
        SectionKind::Session => "session",
        SectionKind::Access => "access",
        SectionKind::MsgArea => "msgarea",
        SectionKind::FileArea => "filearea",
        SectionKind::Menu => "menu",
        SectionKind::Language => "language",
        SectionKind::Colors => "color colour colors colours",
        SectionKind::Reader => "reader",
        SectionKind::Protocol => "protocol",
        _ => return false,
    };
    names
        .split_ascii_whitespace()
        .any(|name| text.eq_ignore_ascii_case(name))
}

fn replacement(target: &Target, bytes: &[u8], text: &str) -> Result<Vec<u8>> {
    let eol = if bytes.windows(2).any(|pair| pair == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut text = text.trim().replace('\n', eol);
    if target.insertion {
        let offset = target.span.start;
        if offset > 0 && !bytes[..offset].ends_with(b"\n") && bytes[..offset] != *b"\xef\xbb\xbf" {
            text.insert_str(0, eol);
        }
        text.push_str(eol);
    }
    charset(bytes)
        .encode(&text, ControlMode::Text)
        .map_err(|_| anyhow::anyhow!("The value cannot be saved in the source file encoding"))
}

fn filename(path: &Path) -> String {
    printable(
        &path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy(),
    )
}
