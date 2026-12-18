use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use imp_config::{Diagnostic, Severity};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Block, List, ListState, Paragraph, Tabs, Wrap};

use crate::edit::Edits;
use crate::guided::Guided;

const GROUPS: [&str; 4] = ["System", "FTN links", "Review", "Diagnostics"];
const SYSTEM: usize = 0;
const LINKS: usize = 1;
const REVIEW: usize = 2;
const DIAGNOSTICS: usize = 3;

pub(crate) struct App {
    edits: Edits,
    group: usize,
    selected: usize,
    help: bool,
    input: Option<Input>,
    status: String,
    guided: Option<Guided>,
}

struct Input {
    link: Option<usize>,
    text: String,
}

impl App {
    pub(crate) fn new(edits: Edits) -> Self {
        Self {
            edits,
            group: SYSTEM,
            selected: 0,
            help: false,
            input: None,
            status: String::new(),
            guided: None,
        }
    }

    pub(crate) fn key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return true;
        }
        if let Some(guided) = &mut self.guided {
            if guided.key(key, &mut self.edits) {
                self.guided = None;
            }
            return false;
        }
        if self.help {
            if matches!(key.code, KeyCode::F(1) | KeyCode::Esc) {
                self.help = false;
            }
            return false;
        }
        if self.input.is_some() {
            self.input_key(key);
            return false;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => {
                if !self.edits.dirty() {
                    return true;
                }
                self.status = "Changes are staged. Save from Review or press D to discard.".into();
            }
            KeyCode::Left | KeyCode::BackTab => {
                self.select_group((self.group + GROUPS.len() - 1) % GROUPS.len());
            }
            KeyCode::Right | KeyCode::Tab => self.select_group((self.group + 1) % GROUPS.len()),
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                self.selected = (self.selected + 1).min(self.row_count().saturating_sub(1));
            }
            KeyCode::F(1) => self.help = true,
            KeyCode::F(2) => {
                if self.edits.dirty() {
                    self.status =
                        "Save or discard these edits before opening whole-BBS editors.".into();
                } else if let Some(control) = &self.edits.control {
                    match Guided::open(control) {
                        Ok(guided) => self.guided = Some(guided),
                        Err(error) => self.status = error.to_string(),
                    }
                } else {
                    self.status = "Cannot open BBS editors; check the Diagnostics group.".into();
                }
            }
            KeyCode::Char('d' | 'D') if self.edits.dirty() => {
                self.edits.discard();
                self.selected = 0;
                self.status = "Staged changes discarded; nothing was written.".into();
            }
            KeyCode::Enter => self.activate(),
            KeyCode::Delete if self.group == LINKS => self.stage_password(self.selected, None),
            _ => {}
        }
        false
    }

    fn input_key(&mut self, key: KeyEvent) {
        let Some(input) = &mut self.input else {
            return;
        };
        match key.code {
            KeyCode::F(1) => self.help = true,
            KeyCode::Esc => {
                self.input = None;
                self.status.clear();
            }
            KeyCode::Backspace => {
                input.text.pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                input.text.clear();
            }
            KeyCode::Char(ch)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && !ch.is_control() =>
            {
                input.text.push(ch);
            }
            KeyCode::Enter => {
                if let Some(link) = input.link {
                    let text = input.text.clone();
                    self.stage_password(link, Some(text));
                } else {
                    match self.edits.stage_name(input.text.clone()) {
                        Ok(()) => self.staged(),
                        Err(error) => self.status = error.to_string(),
                    }
                }
            }
            _ => {}
        }
    }

    fn stage_password(&mut self, link: usize, value: Option<String>) {
        match self.edits.stage_password(link, value) {
            Ok(()) => self.staged(),
            Err(error) => self.status = error.to_string(),
        }
    }

    fn staged(&mut self) {
        self.input = None;
        self.select_group(REVIEW);
        self.status = "Review staged changes. Enter saves only the selected source.".into();
    }

    fn select_group(&mut self, group: usize) {
        self.group = group;
        self.selected = 0;
    }

    fn activate(&mut self) {
        match self.group {
            SYSTEM => {
                if let Some((name, _, _)) = self
                    .edits
                    .control
                    .as_ref()
                    .and_then(crate::ctl::Control::name)
                {
                    self.status.clear();
                    self.input = Some(Input {
                        link: None,
                        text: self.edits.name.as_deref().unwrap_or(name).into(),
                    });
                }
            }
            LINKS => {
                if self
                    .edits
                    .links
                    .as_ref()
                    .is_ok_and(|links| self.selected < links.len())
                {
                    self.status.clear();
                    self.input = Some(Input {
                        link: Some(self.selected),
                        text: String::new(),
                    });
                }
            }
            REVIEW => self.save_selected(),
            _ => {}
        }
    }

    fn save_selected(&mut self) {
        if self.selected == 0 && self.edits.name.is_some() {
            self.status = match self.edits.save_name() {
                Ok(saved) => format!(
                    "Saved board name; restart impd. Backup: {}{}",
                    saved.backup.display(),
                    saved.sync_error.map_or_else(String::new, |error| format!(
                        " (directory sync failed: {error})"
                    ))
                ),
                Err(error) => format!("{error:#}"),
            };
        } else if self.edits.password.is_some() {
            self.status = match self.edits.save_password() {
                Ok(()) => "Saved the AreaFix password to SQLite; no restart needed.".into(),
                Err(error) => error.to_string(),
            };
        }
        self.selected = 0;
    }

    fn row_count(&self) -> usize {
        match self.group {
            LINKS => self.edits.links.as_ref().map_or(0, Vec::len),
            REVIEW => {
                usize::from(self.edits.name.is_some()) + usize::from(self.edits.password.is_some())
            }
            DIAGNOSTICS => self.edits.check().diagnostics.len(),
            _ => 1,
        }
    }

    pub(crate) fn draw(&self, frame: &mut Frame<'_>) {
        if let Some(guided) = &self.guided {
            guided.draw(frame, &self.edits);
            return;
        }
        let [tabs, body, status, guide] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(if self.status.is_empty() { 0 } else { 4 }),
            Constraint::Length(2),
        ])
        .areas(frame.area());
        frame.render_widget(
            Tabs::new(GROUPS)
                .block(Block::bordered().title("impcfg | Offline configuration"))
                .select(self.group)
                .highlight_style(Style::new().cyan().add_modifier(Modifier::BOLD)),
            tabs,
        );
        if self.help {
            let help = [
                "--system accepts a directory or entry control file. Enter edits the existing System Name.",
                "Enter replaces a link's AreaFix password; Del stages clearing it. Review before saving.",
                "Enter saves the highlighted source only. D discards all unsaved edits. Fix errors first.",
                "Diagnostics show source locations. Parser details are hidden because they may contain credentials.",
            ];
            frame.render_widget(
                Paragraph::new(help[self.group])
                    .block(Block::bordered().title(format!("Help: {}", GROUPS[self.group])))
                    .wrap(Wrap { trim: true }),
                body,
            );
        } else if let Some(input) = &self.input {
            let (field, text) = if input.link.is_some() {
                (
                    "New AreaFix password",
                    if input.text.is_empty() {
                        String::new()
                    } else {
                        "********".into()
                    },
                )
            } else {
                ("Board name", printable(&input.text))
            };
            frame.render_widget(
                Paragraph::new(text)
                    .block(Block::bordered().title(field))
                    .wrap(Wrap { trim: false }),
                body,
            );
        } else {
            let rows = self.rows();
            let list = List::new(rows)
                .block(Block::bordered().title(GROUPS[self.group]))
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
            "Enter: Stage   Backspace: Delete   Ctrl+U: Clear   Esc: Cancel   F1: Help"
        } else {
            "Left/Right: Group  Up/Down: Select  Enter: Open/Save  F2: BBS editors  D: Discard  F1: Help  Q/Esc: Quit"
        };
        frame.render_widget(Paragraph::new(keys).wrap(Wrap { trim: true }), guide);
    }

    fn rows(&self) -> Vec<String> {
        let check = self.edits.check();
        match self.group {
            SYSTEM => {
                let name = self
                    .edits
                    .control
                    .as_ref()
                    .and_then(crate::ctl::Control::name)
                    .map_or_else(
                        || "No editable System Name found".into(),
                        |(name, _, _)| format!("Board name: {}", printable(name)),
                    );
                vec![
                    name,
                    format!("Entry: {}", printable(&check.entry.display().to_string())),
                    format!(
                        "Errors: {}   Warnings: {}",
                        check.count(Severity::Error),
                        check.count(Severity::Warning)
                    ),
                ]
            }
            LINKS => match &self.edits.links {
                Ok(links) if links.is_empty() => vec!["No existing FTN links.".into()],
                Ok(links) => links
                    .iter()
                    .map(|link| {
                        let state = if link.credentials.robot.is_some() {
                            "set"
                        } else {
                            "not set"
                        };
                        format!(
                            "{}   AreaFix password: {state}",
                            printable(&link.address.to_string())
                        )
                    })
                    .collect(),
                Err(error) => vec![error.to_string()],
            },
            REVIEW => self.review_rows(),
            _ if check.diagnostics.is_empty() => vec!["No configuration diagnostics.".into()],
            _ => check
                .by_file()
                .into_iter()
                .flat_map(|(_, diagnostics)| diagnostics.into_iter().map(diagnostic_line))
                .collect(),
        }
    }

    fn review_rows(&self) -> Vec<String> {
        let mut rows = Vec::new();
        if let Some(value) = &self.edits.name
            && let Some((old, path, line)) = self
                .edits
                .control
                .as_ref()
                .and_then(crate::ctl::Control::name)
        {
            rows.push(format!(
                "{}:{line} | Board name: {} -> {} (restart impd)",
                printable(
                    &path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                ),
                printable(old),
                printable(value)
            ));
        }
        if let Some(change) = &self.edits.password
            && let Some(link) = self
                .edits
                .links
                .as_ref()
                .ok()
                .and_then(|links| links.get(change.link))
        {
            let operation = if change.replacement.is_some() {
                "replace"
            } else {
                "clear"
            };
            rows.push(format!(
                "SQLite | {} AreaFix password: {operation} (hidden)",
                printable(&link.address.to_string())
            ));
        }
        if rows.is_empty() {
            rows.push("No staged changes.".into());
        } else {
            let check = self.edits.check();
            rows.push(format!(
                "Validation: {} errors, {} warnings. See Diagnostics.",
                check.count(Severity::Error),
                check.count(Severity::Warning)
            ));
        }
        rows
    }
}

pub(crate) fn diagnostic_line(diagnostic: &Diagnostic) -> String {
    let kind = match diagnostic.severity {
        Severity::Info => "Ignored",
        Severity::Warning => "Warning",
        Severity::Error => "Error",
    };
    format!("{kind} {}", printable(&diagnostic.location.to_string()))
}

pub(crate) fn printable(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

#[cfg(test)]
mod tests;
