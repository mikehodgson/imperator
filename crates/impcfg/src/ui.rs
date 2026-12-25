//! SCFG-style menus: a stack of pop-up windows over a full-screen backdrop.

use std::fmt::Write as _;
use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use imp_config::{ConfigCheck, Diagnostic, Severity};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Block, Clear, List, ListState, Paragraph, Wrap};

use crate::ctl::{Control, display_name};
use crate::links::Links;
use crate::menus::{self, Item, Menu, Where};
use crate::model::{Draft, Kind, Scope, Setting};
use crate::references::References;

pub(crate) struct App {
    control: Option<Control>,
    opened: ConfigCheck,
    draft: Option<Draft>,
    links: Links,
    stack: Vec<Window>,
    dialog: Option<Dialog>,
    status: String,
}

enum Window {
    Menu(&'static Menu, usize),
    Classes(usize),
    Class(String, usize),
    Lines(&'static str, &'static Setting, Scope, usize),
    Links(usize),
    Check(usize),
}

enum Dialog {
    Input {
        title: String,
        text: String,
        secret: bool,
        target: Target,
    },
    Pick {
        title: String,
        options: Vec<String>,
        cursor: usize,
        chosen: Option<Vec<bool>>,
        target: Target,
    },
    Confirm(String, Action),
    Save {
        quit: bool,
        cursor: usize,
    },
    Help(String, String),
}

enum Target {
    Setting(&'static Setting, Scope),
    Line(&'static Setting, Scope, Option<usize>),
    NewClass(Option<String>),
    Password(usize),
}

enum Action {
    DeleteClass(String),
    DeleteLine(&'static Setting, Scope, usize),
    ClearPassword(usize),
}

const SAVE: [&str; 3] = ["Yes", "No", "Cancel"];

impl App {
    pub(crate) fn open(system: &Path) -> Self {
        let mut app = Self {
            control: None,
            opened: ConfigCheck::run(system),
            draft: None,
            links: Links::open(None),
            stack: vec![Window::Menu(&menus::MAIN, 0)],
            dialog: None,
            status: String::new(),
        };
        app.reload(system);
        app
    }

    fn reload(&mut self, path: &Path) {
        let (control, opened) = Control::open(path);
        self.draft = control
            .as_ref()
            .and_then(|control| Draft::open(control).ok());
        if self.links.pending.is_none() {
            self.links = Links::open(control.as_ref());
        }
        self.control = control;
        self.opened = opened;
    }

    fn check(&self) -> &ConfigCheck {
        self.draft
            .as_ref()
            .map_or(&self.opened, |draft| &draft.check)
    }

    fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::dirty) || self.links.pending.is_some()
    }

    /// Handles one key; returns true when the editor should exit.
    pub(crate) fn key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return true;
        }
        self.status.clear();
        match self.dialog.take() {
            Some(dialog) => self.dialog_key(dialog, key),
            None => self.window_key(key),
        }
    }

    fn window_key(&mut self, key: KeyEvent) -> bool {
        let len = self.rows(self.stack.len() - 1).len();
        let Some(window) = self.stack.last_mut() else {
            return false;
        };
        let cursor = cursor(window);
        match key.code {
            KeyCode::Up => *cursor = cursor.checked_sub(1).unwrap_or(len.saturating_sub(1)),
            KeyCode::Down => *cursor = if *cursor + 1 >= len { 0 } else { *cursor + 1 },
            KeyCode::PageUp | KeyCode::Home => *cursor = 0,
            KeyCode::PageDown | KeyCode::End => *cursor = len.saturating_sub(1),
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left => return self.back(),
            KeyCode::Enter | KeyCode::Right => self.activate(),
            KeyCode::F(1) | KeyCode::Char('?') => self.help(),
            KeyCode::Insert | KeyCode::Char('+') => self.add(),
            KeyCode::Delete | KeyCode::Char('-') => self.delete(),
            KeyCode::F(5) => self.copy(),
            KeyCode::Char(ch) if ch.is_ascii_alphanumeric() => self.hotkey(ch),
            _ => {}
        }
        false
    }

    fn hotkey(&mut self, ch: char) {
        let rows = self.labels(self.stack.len() - 1);
        let Some(window) = self.stack.last_mut() else {
            return;
        };
        let cursor = cursor(window);
        let next = (1..=rows.len())
            .map(|step| (*cursor + step) % rows.len())
            .find(|&row| {
                rows[row]
                    .chars()
                    .next()
                    .is_some_and(|first| first.eq_ignore_ascii_case(&ch))
            });
        if let Some(row) = next {
            *cursor = row;
        }
    }

    fn back(&mut self) -> bool {
        if self.stack.len() <= 2 && self.dirty() {
            self.dialog = Some(Dialog::Save {
                quit: self.stack.len() == 1,
                cursor: 0,
            });
            return false;
        }
        self.stack.pop();
        self.stack.is_empty()
    }

    fn setting(&self) -> Option<(&'static Setting, Scope)> {
        match self.stack.last()? {
            Window::Menu(menu, row) => match &menu.items.get(*row)?.1 {
                Item::Setting(place, setting) => Some((setting, scope(*place))),
                _ => None,
            },
            Window::Class(name, row) => Some((menus::CLASS.get(*row)?, Scope::Class(name.clone()))),
            _ => None,
        }
    }

    fn activate(&mut self) {
        if self.draft.is_none() && !matches!(self.stack.last(), Some(Window::Menu(..))) {
            return;
        }
        let window = match self.stack.last() {
            Some(Window::Menu(menu, row)) => match menu.items.get(*row).map(|item| &item.1) {
                Some(Item::Menu(menu)) => Some(Window::Menu(menu, 0)),
                Some(Item::Classes) => Some(Window::Classes(0)),
                Some(Item::Links) => Some(Window::Links(0)),
                Some(Item::Check) => Some(Window::Check(0)),
                Some(Item::Setting(..)) | None => None,
            },
            Some(Window::Classes(row)) => self
                .draft
                .as_ref()
                .and_then(|draft| draft.classes().get(*row).cloned())
                .map(|name| Window::Class(name, 0)),
            _ => None,
        };
        if let Some(window) = window {
            let needs_draft = !matches!(window, Window::Menu(..) | Window::Check(_));
            if needs_draft && self.draft.is_none() {
                self.status =
                    "The configuration could not be loaded; see Configuration Check.".into();
            } else {
                self.stack.push(window);
            }
            return;
        }
        if let Some((setting, scope)) = self.setting() {
            self.edit(setting, scope);
        } else {
            match self.stack.last() {
                Some(Window::Lines(label, setting, scope, row)) => {
                    let lines = self.lines(setting, scope);
                    if let Some(text) = lines.get(*row) {
                        self.dialog = Some(Dialog::Input {
                            title: (*label).into(),
                            text: text.clone(),
                            secret: false,
                            target: Target::Line(setting, scope.clone(), Some(*row)),
                        });
                    }
                }
                Some(Window::Links(row)) if self.link_count() > *row => {
                    self.dialog = Some(Dialog::Input {
                        title: "New AreaFix password".into(),
                        text: String::new(),
                        secret: true,
                        target: Target::Password(*row),
                    });
                }
                _ => {}
            }
        }
    }

    fn edit(&mut self, setting: &'static Setting, scope: Scope) {
        let Some(draft) = &self.draft else { return };
        let current = draft.value(setting, &scope);
        let title = self.labels(self.stack.len() - 1)[cursor_of(self.stack.last())].clone();
        let pick = |options: Vec<String>, chosen| {
            let cursor = options
                .iter()
                .position(|option| {
                    current
                        .as_deref()
                        .is_some_and(|value| option.eq_ignore_ascii_case(value))
                })
                .unwrap_or(0);
            Dialog::Pick {
                title: title.clone(),
                options,
                cursor,
                chosen,
                target: Target::Setting(setting, scope.clone()),
            }
        };
        self.dialog = Some(match setting.kind {
            Kind::Toggle => {
                let value = current.is_none().then_some("");
                self.apply(|draft, control| draft.set(control, setting, &scope, value));
                return;
            }
            Kind::Lines => {
                let label = menu_label(self.stack.last());
                self.stack.push(Window::Lines(label, setting, scope, 0));
                return;
            }
            Kind::Switch => pick(vec!["on".into(), "off".into()], None),
            Kind::Choice(options) => {
                pick(options.iter().map(|&option| option.into()).collect(), None)
            }
            Kind::Class => pick(draft.classes(), None),
            Kind::Flags(options) => {
                let set: Vec<String> = current
                    .clone()
                    .unwrap_or_default()
                    .split_whitespace()
                    .map(str::to_ascii_lowercase)
                    .collect();
                let chosen = options
                    .iter()
                    .map(|option| set.contains(&option.to_ascii_lowercase()))
                    .collect();
                pick(
                    options.iter().map(|&option| option.into()).collect(),
                    Some(chosen),
                )
            }
            Kind::Text | Kind::Words | Kind::Number(..) => Dialog::Input {
                title,
                text: current.unwrap_or_default(),
                secret: false,
                target: Target::Setting(setting, scope),
            },
        });
    }

    fn apply(&mut self, change: impl FnOnce(&mut Draft, &Control) -> anyhow::Result<()>) -> bool {
        let (Some(draft), Some(control)) = (&mut self.draft, &self.control) else {
            return false;
        };
        match change(draft, control) {
            Ok(()) => true,
            Err(error) => {
                self.status = printable(&error.to_string());
                false
            }
        }
    }

    fn add(&mut self) {
        match self.stack.last() {
            Some(Window::Classes(_)) => {
                self.dialog = Some(Dialog::Input {
                    title: "New class name".into(),
                    text: String::new(),
                    secret: false,
                    target: Target::NewClass(None),
                });
            }
            Some(Window::Lines(label, setting, scope, _)) => {
                self.dialog = Some(Dialog::Input {
                    title: (*label).into(),
                    text: String::new(),
                    secret: false,
                    target: Target::Line(setting, scope.clone(), None),
                });
            }
            _ => {}
        }
    }

    fn copy(&mut self) {
        if let Some(Window::Classes(row)) = self.stack.last()
            && let Some(name) = self
                .draft
                .as_ref()
                .and_then(|draft| draft.classes().get(*row).cloned())
        {
            self.dialog = Some(Dialog::Input {
                title: format!("Copy {name} as"),
                text: String::new(),
                secret: false,
                target: Target::NewClass(Some(name)),
            });
        }
    }

    fn delete(&mut self) {
        let confirm = match self.stack.last() {
            Some(Window::Classes(row)) => self
                .draft
                .as_ref()
                .and_then(|draft| draft.classes().get(*row).cloned())
                .map(|name| {
                    (
                        format!("Delete access class {name}?"),
                        Action::DeleteClass(name),
                    )
                }),
            Some(Window::Lines(_, setting, scope, row)) => {
                (*row < self.lines(setting, scope).len()).then(|| {
                    (
                        "Delete this entry?".into(),
                        Action::DeleteLine(setting, scope.clone(), *row),
                    )
                })
            }
            Some(Window::Links(row)) if self.link_count() > *row => Some((
                "Clear this link's AreaFix password?".into(),
                Action::ClearPassword(*row),
            )),
            _ => {
                if let Some((setting, scope)) = self.setting()
                    && setting.kind != Kind::Lines
                {
                    self.apply(|draft, control| draft.set(control, setting, &scope, None));
                }
                None
            }
        };
        if let Some((message, action)) = confirm {
            self.dialog = Some(Dialog::Confirm(message, action));
        }
    }

    fn help(&mut self) {
        let (title, text) = if let Some((setting, _)) = self.setting() {
            let mut text = setting.help.to_owned();
            text.push_str(match setting.kind {
                Kind::Toggle => "\n\nEnter switches Yes and No.",
                Kind::Lines => "\n\nEnter opens the list.",
                _ => "\n\nEnter edits. Del restores the default.",
            });
            (menu_label(self.stack.last()).to_owned(), text)
        } else {
            let text = match self.stack.last() {
                Some(Window::Classes(_)) => {
                    "Enter edits a class. Ins adds one, F5 copies the highlighted class, Del removes it. \
                     A class still used by an access expression or Logon Level cannot be removed."
                }
                Some(Window::Lines(..)) => "Enter edits an entry. Ins adds one and Del removes it.",
                Some(Window::Links(_)) => {
                    "Enter sets a link's AreaFix password; Del clears it. Passwords are never shown. \
                     They are saved to the SQLite database and need no restart."
                }
                Some(Window::Check(_)) => {
                    "Errors and warnings from the same checks as impctl config check. Parser text is \
                     hidden because it may contain credentials."
                }
                _ => {
                    "Up/Down or a letter selects, Enter opens, and Esc goes back. Leaving a changed \
                     section asks whether to save. Saved control files take effect when impd restarts."
                }
            };
            ("Help".into(), text.into())
        };
        self.dialog = Some(Dialog::Help(title, text));
    }

    fn dialog_key(&mut self, dialog: Dialog, key: KeyEvent) -> bool {
        match dialog {
            Dialog::Help(..) => {}
            Dialog::Confirm(message, action) => match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => self.confirm(action),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {}
                _ => self.dialog = Some(Dialog::Confirm(message, action)),
            },
            Dialog::Save { quit, cursor } => {
                let choice = match key.code {
                    KeyCode::Char('y' | 'Y') => Some(0),
                    KeyCode::Char('n' | 'N') => Some(1),
                    KeyCode::Char('c' | 'C') | KeyCode::Esc => Some(2),
                    KeyCode::Enter => Some(cursor),
                    KeyCode::Left | KeyCode::Up => Some(cursor + 3 + SAVE.len() - 1),
                    KeyCode::Right | KeyCode::Down | KeyCode::Tab => Some(cursor + 3 + 1),
                    _ => None,
                };
                match choice {
                    Some(choice @ 3..) => {
                        self.dialog = Some(Dialog::Save {
                            quit,
                            cursor: (choice - 3) % SAVE.len(),
                        });
                    }
                    Some(choice) => return self.finish(quit, choice),
                    None => self.dialog = Some(Dialog::Save { quit, cursor }),
                }
            }
            Dialog::Input {
                title,
                text,
                secret,
                target,
            } => {
                self.input_key(key, title, text, secret, target);
            }
            Dialog::Pick {
                title,
                options,
                cursor,
                chosen,
                target,
            } => {
                self.pick_key(key, title, options, cursor, chosen, target);
            }
        }
        false
    }

    fn finish(&mut self, quit: bool, choice: usize) -> bool {
        match choice {
            0 if !self.save() => return false,
            1 => {
                self.links.pending = None;
                if let Some(control) = &self.control {
                    let entry = control.entry().to_owned();
                    self.reload(&entry);
                }
                self.status = "Changes discarded.".into();
            }
            2 => return false,
            _ => {}
        }
        if quit {
            return true;
        }
        self.stack.pop();
        false
    }

    fn save(&mut self) -> bool {
        let Some(control) = &self.control else {
            return false;
        };
        let mut messages = Vec::new();
        if self.links.pending.is_some() {
            if let Err(error) = self.links.save(control) {
                self.status = printable(&format!("{error:#}"));
                return false;
            }
            messages.push("Saved the AreaFix password; no restart needed.".to_owned());
        }
        if let Some(draft) = self.draft.as_ref().filter(|draft| draft.dirty()) {
            match control.save_files(draft.staged()) {
                Ok(saved) => {
                    let names: Vec<_> = saved.iter().map(|(path, _)| display_name(path)).collect();
                    let backups: Vec<_> = saved
                        .iter()
                        .map(|(_, published)| {
                            let mut text = published.backup.display().to_string();
                            if let Some(error) = &published.sync_error {
                                let _ = write!(text, " (directory sync failed: {error})");
                            }
                            text
                        })
                        .collect();
                    messages.push(format!(
                        "Saved {}; restart impd to apply. Backup: {}",
                        names.join(", "),
                        backups.join(", ")
                    ));
                    let entry = control.entry().to_owned();
                    self.reload(&entry);
                }
                Err(error) => {
                    self.status = printable(&format!("{error:#}"));
                    return false;
                }
            }
        }
        self.status = printable(&messages.join(" "));
        true
    }

    fn confirm(&mut self, action: Action) {
        match action {
            Action::DeleteClass(name) => {
                self.apply(|draft, control| draft.delete_class(control, &name));
            }
            Action::DeleteLine(setting, scope, row) => {
                self.apply(|draft, control| {
                    draft.set_line(control, setting, &scope, Some(row), None)
                });
            }
            Action::ClearPassword(link) => {
                if let Err(error) = self.links.stage(link, None) {
                    self.status = printable(&error.to_string());
                }
            }
        }
        let len = self.rows(self.stack.len() - 1).len();
        let Some(window) = self.stack.last_mut() else {
            return;
        };
        let cursor = cursor(window);
        *cursor = (*cursor).min(len.saturating_sub(1));
    }

    fn input_key(
        &mut self,
        key: KeyEvent,
        title: String,
        mut text: String,
        secret: bool,
        target: Target,
    ) {
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Enter => {
                if self.commit_input(&text, &target) {
                    return;
                }
            }
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => text.clear(),
            KeyCode::Char(ch)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && !ch.is_control() =>
            {
                text.push(ch);
            }
            _ => {}
        }
        self.dialog = Some(Dialog::Input {
            title,
            text,
            secret,
            target,
        });
    }

    fn commit_input(&mut self, text: &str, target: &Target) -> bool {
        let value = Some(text.trim()).filter(|value| !value.is_empty());
        match target {
            Target::Setting(setting, scope) => {
                self.apply(|draft, control| draft.set(control, setting, scope, value))
            }
            Target::Line(setting, scope, row) => {
                if value.is_some() {
                    self.apply(|draft, control| {
                        draft.set_line(control, setting, scope, *row, value)
                    })
                } else {
                    self.status = "A value is required.".into();
                    false
                }
            }
            Target::NewClass(from) => {
                let done = self
                    .apply(|draft, control| draft.add_class(control, text.trim(), from.as_deref()));
                if done
                    && let (Some(Window::Classes(row)), Some(draft)) =
                        (self.stack.last_mut(), &self.draft)
                {
                    *row = draft
                        .classes()
                        .iter()
                        .position(|name| name.eq_ignore_ascii_case(text.trim()))
                        .unwrap_or(*row);
                }
                done
            }
            Target::Password(link) => match self.links.stage(*link, Some(text.to_owned())) {
                Ok(()) => true,
                Err(error) => {
                    self.status = printable(&error.to_string());
                    false
                }
            },
        }
    }

    fn pick_key(
        &mut self,
        key: KeyEvent,
        title: String,
        options: Vec<String>,
        mut cursor: usize,
        mut chosen: Option<Vec<bool>>,
        target: Target,
    ) {
        let len = options.len().max(1);
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Up => cursor = (cursor + len - 1) % len,
            KeyCode::Down => cursor = (cursor + 1) % len,
            KeyCode::Char(' ') => {
                if let Some(flag) = chosen.as_mut().and_then(|chosen| chosen.get_mut(cursor)) {
                    *flag = !*flag;
                }
            }
            KeyCode::Char(ch) if ch.is_ascii_alphanumeric() => {
                if let Some(row) = (1..=options.len())
                    .map(|step| (cursor + step) % options.len())
                    .find(|&row| {
                        options[row]
                            .to_ascii_lowercase()
                            .starts_with(ch.to_ascii_lowercase())
                    })
                {
                    cursor = row;
                }
            }
            KeyCode::Enter => {
                let value = match &chosen {
                    Some(chosen) => {
                        let flags: Vec<_> = options
                            .iter()
                            .zip(chosen)
                            .filter(|(_, on)| **on)
                            .map(|(option, _)| option.as_str())
                            .collect();
                        (!flags.is_empty()).then(|| flags.join(" "))
                    }
                    None => options.get(cursor).cloned(),
                };
                if let Target::Setting(setting, scope) = &target
                    && self.apply(|draft, control| {
                        draft.set(control, setting, scope, value.as_deref())
                    })
                {
                    return;
                }
            }
            _ => {}
        }
        self.dialog = Some(Dialog::Pick {
            title,
            options,
            cursor,
            chosen,
            target,
        });
    }

    fn lines(&self, setting: &Setting, scope: &Scope) -> Vec<String> {
        self.draft
            .as_ref()
            .map_or_default(|draft| draft.lines(setting, scope))
    }

    fn link_count(&self) -> usize {
        self.links.list.as_ref().map_or(0, Vec::len)
    }

    fn value(&self, setting: &Setting, scope: &Scope) -> String {
        let Some(draft) = &self.draft else {
            return String::new();
        };
        match setting.kind {
            Kind::Toggle => if draft.value(setting, scope).is_some() {
                "Yes"
            } else {
                "No"
            }
            .into(),
            Kind::Lines => match draft.lines(setting, scope).len() {
                0 => "none".into(),
                1 => "1 entry".into(),
                count => format!("{count} entries"),
            },
            _ => draft.value(setting, scope).unwrap_or_else(|| {
                if setting.default.is_empty() {
                    "(not set)".into()
                } else {
                    setting.default.into()
                }
            }),
        }
    }

    /// The selectable labels of a window, used for hotkeys.
    fn labels(&self, index: usize) -> Vec<String> {
        match &self.stack[index] {
            Window::Menu(menu, _) => menu
                .items
                .iter()
                .map(|(label, _)| (*label).into())
                .collect(),
            Window::Class(..) => menus::CLASS
                .iter()
                .map(|setting| setting.label.into())
                .collect(),
            _ => self.rows(index),
        }
    }

    fn rows(&self, index: usize) -> Vec<String> {
        let pair = |label: &str, value: String, width: usize| {
            format!("{label:<width$}  {}", printable(&value))
        };
        match &self.stack[index] {
            Window::Menu(menu, _) => {
                let width = menu
                    .items
                    .iter()
                    .map(|(label, _)| label.len())
                    .max()
                    .unwrap_or(0);
                menu.items
                    .iter()
                    .map(|(label, item)| match item {
                        Item::Setting(place, setting) => {
                            pair(label, self.value(setting, &scope(*place)), width)
                        }
                        Item::Check => {
                            let check = self.check();
                            pair(
                                label,
                                format!(
                                    "{} errors, {} warnings",
                                    check.count(Severity::Error),
                                    check.count(Severity::Warning)
                                ),
                                width,
                            )
                        }
                        _ => (*label).into(),
                    })
                    .collect()
            }
            Window::Classes(_) => self.class_rows(),
            Window::Class(name, _) => {
                let scope = Scope::Class(name.clone());
                let width = menus::CLASS
                    .iter()
                    .map(|setting| setting.label.len())
                    .max()
                    .unwrap_or(0);
                menus::CLASS
                    .iter()
                    .map(|setting| pair(setting.label, self.value(setting, &scope), width))
                    .collect()
            }
            Window::Lines(_, setting, scope, _) => self
                .lines(setting, scope)
                .iter()
                .map(|line| printable(line))
                .collect(),
            Window::Links(_) => self.link_rows(),
            Window::Check(_) => {
                let check = self.check();
                if check.diagnostics.is_empty() {
                    vec!["No problems found.".into()]
                } else {
                    check
                        .by_file()
                        .into_iter()
                        .flat_map(|(_, diagnostics)| diagnostics.into_iter().map(diagnostic_line))
                        .collect()
                }
            }
        }
    }

    fn class_rows(&self) -> Vec<String> {
        let Some(draft) = &self.draft else {
            return Vec::new();
        };
        let classes = draft.classes();
        let width = classes.iter().map(String::len).max().unwrap_or(0);
        classes
            .iter()
            .map(|name| {
                let scope = Scope::Class(name.clone());
                let level = self.value(&menus::CLASS[0], &scope);
                format!("{:<width$}  Level {level}", printable(name))
            })
            .collect()
    }

    fn link_rows(&self) -> Vec<String> {
        match &self.links.list {
            Ok(links) => links
                .iter()
                .enumerate()
                .map(|(index, link)| {
                    let state = match &self.links.pending {
                        Some(change) if change.link == index && change.replacement.is_some() => {
                            "changed"
                        }
                        Some(change) if change.link == index => "cleared",
                        _ if link.credentials.robot.is_some() => "set",
                        _ => "not set",
                    };
                    format!(
                        "{:<20}  AreaFix password: {state}",
                        printable(&link.address.to_string())
                    )
                })
                .collect(),
            Err(error) => vec![printable(&error.to_string())],
        }
    }

    fn title(&self, index: usize) -> String {
        match &self.stack[index] {
            Window::Menu(menu, _) => menu.title.into(),
            Window::Classes(_) => "Access Classes".into(),
            Window::Class(name, _) => format!("Access Class: {}", printable(name)),
            Window::Lines(label, ..) => (*label).into(),
            Window::Links(_) => "FTN Link Passwords".into(),
            Window::Check(_) => "Configuration Check".into(),
        }
    }

    pub(crate) fn draw(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let path = self.control.as_ref().map_or_else(
            || self.opened.entry.clone(),
            |control| control.entry().to_owned(),
        );
        let changed = if self.dirty() { " [changed]" } else { "" };
        frame.render_widget(
            Block::bordered().title(
                ratatui::text::Line::from(format!(
                    " Imperator Configuration - {}{changed} ",
                    printable(&path.display().to_string())
                ))
                .style(Style::new().add_modifier(Modifier::BOLD)),
            ),
            area,
        );
        for index in 0..self.stack.len() {
            self.draw_window(frame, index);
        }
        if let Some(dialog) = &self.dialog {
            draw_dialog(frame, dialog);
        }
        let hint = if self.status.is_empty() {
            self.hint().into()
        } else {
            self.status.clone()
        };
        let line = Rect::new(
            area.x + 1,
            area.bottom().saturating_sub(2),
            area.width.saturating_sub(2),
            1,
        );
        frame.render_widget(Paragraph::new(hint), line);
    }

    fn hint(&self) -> &'static str {
        match (&self.dialog, self.stack.last()) {
            (Some(Dialog::Input { .. }), _) => {
                "Enter: Accept  Esc: Cancel  Ctrl+U: Clear  Blank: Default"
            }
            (
                Some(Dialog::Pick {
                    chosen: Some(_), ..
                }),
                _,
            ) => "Space: Select  Enter: Accept  Esc: Cancel",
            (Some(_), _) => "Enter: Select  Esc: Cancel",
            (None, Some(Window::Classes(_))) => {
                "Enter: Edit  Ins: Add  F5: Copy  Del: Remove  Esc: Back  F1: Help"
            }
            (None, Some(Window::Lines(..))) => {
                "Enter: Edit  Ins: Add  Del: Remove  Esc: Back  F1: Help"
            }
            (None, Some(Window::Links(_))) => {
                "Enter: Set password  Del: Clear  Esc: Back  F1: Help"
            }
            (None, Some(Window::Check(_))) => "Up/Down: Scroll  Esc: Back  F1: Help",
            (None, Some(Window::Menu(_, _))) if self.stack.len() == 1 => {
                "Enter: Open  Esc: Quit  F1: Help"
            }
            _ => "Enter: Edit  Del: Default  Esc: Back  F1: Help",
        }
    }

    fn draw_window(&self, frame: &mut Frame<'_>, index: usize) {
        let rows = self.rows(index);
        let title = self.title(index);
        let area = frame.area();
        let content = rows
            .iter()
            .map(|row| row.chars().count())
            .max()
            .unwrap_or(0)
            .max(title.len() + 2);
        let offset = u16::try_from(index).unwrap_or(u16::MAX);
        let x = area.x + 2 + offset.saturating_mul(3);
        let y = area.y + 1 + offset;
        let max_width = area.right().saturating_sub(x + 1);
        let max_height = area.bottom().saturating_sub(y + 2);
        let width = u16::try_from(content + 4)
            .unwrap_or(u16::MAX)
            .min(max_width);
        let height = u16::try_from(rows.len().max(1) + 2)
            .unwrap_or(u16::MAX)
            .min(max_height);
        if width < 4 || height < 3 {
            return;
        }
        let rect = Rect::new(x, y, width, height);
        let top = index + 1 == self.stack.len() && self.dialog.is_none();
        let mut state =
            ListState::default().with_selected(Some(cursor_of(Some(&self.stack[index]))));
        let list =
            List::new(rows)
                .block(Block::bordered().title(
                    ratatui::text::Line::from(format!(" {title} ")).style(if top {
                        Style::new().add_modifier(Modifier::BOLD)
                    } else {
                        Style::new()
                    }),
                ))
                .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_widget(Clear, rect);
        frame.render_stateful_widget(list, rect, &mut state);
    }
}

fn draw_dialog(frame: &mut Frame<'_>, dialog: &Dialog) {
    let (title, lines, selected): (&str, Vec<String>, Option<usize>) = match dialog {
        Dialog::Input {
            title,
            text,
            secret,
            ..
        } => {
            let shown = if *secret {
                "*".repeat(text.chars().count())
            } else {
                printable(text)
            };
            (title, vec![format!("{shown}_")], None)
        }
        Dialog::Pick {
            title,
            options,
            cursor,
            chosen,
            ..
        } => (
            title,
            options
                .iter()
                .enumerate()
                .map(|(index, option)| match chosen {
                    Some(chosen) => format!(
                        "[{}] {}",
                        if chosen[index] { 'x' } else { ' ' },
                        printable(option)
                    ),
                    None => printable(option),
                })
                .collect(),
            Some(*cursor),
        ),
        Dialog::Confirm(message, _) => ("Confirm", vec![message.clone(), "Yes / No".into()], None),
        Dialog::Save { cursor, .. } => (
            "Save changes?",
            SAVE.iter().map(|&choice| choice.into()).collect(),
            Some(*cursor),
        ),
        Dialog::Help(title, text) => (title, vec![text.clone()], None),
    };
    let area = frame.area();
    let width = area
        .width
        .saturating_sub(4)
        .min(if matches!(dialog, Dialog::Help(..)) {
            70
        } else {
            50
        });
    let text_rows: usize = lines
        .iter()
        .map(|line| {
            line.split('\n')
                .map(|part| part.chars().count() / usize::from(width.saturating_sub(2).max(1)) + 1)
                .sum::<usize>()
        })
        .sum();
    let height = u16::try_from(text_rows + 2)
        .unwrap_or(u16::MAX)
        .min(area.height.saturating_sub(2));
    let rect = Rect::new(
        area.x + (area.width.saturating_sub(width)) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    let block = Block::bordered().title(
        ratatui::text::Line::from(format!(" {} ", printable(title)))
            .style(Style::new().add_modifier(Modifier::BOLD)),
    );
    if let Some(selected) = selected {
        let mut state = ListState::default().with_selected(Some(selected));
        let list = List::new(lines)
            .block(block)
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_stateful_widget(list, rect, &mut state);
    } else {
        frame.render_widget(
            Paragraph::new(lines.join("\n"))
                .block(block)
                .wrap(Wrap { trim: false }),
            rect,
        );
    }
}

fn scope(place: Where) -> Scope {
    match place {
        Where::System => Scope::System,
        Where::Session => Scope::Session,
    }
}

fn cursor(window: &mut Window) -> &mut usize {
    match window {
        Window::Menu(_, row)
        | Window::Classes(row)
        | Window::Class(_, row)
        | Window::Lines(.., row)
        | Window::Links(row)
        | Window::Check(row) => row,
    }
}

fn cursor_of(window: Option<&Window>) -> usize {
    match window {
        Some(
            Window::Menu(_, row)
            | Window::Classes(row)
            | Window::Class(_, row)
            | Window::Lines(.., row)
            | Window::Links(row)
            | Window::Check(row),
        ) => *row,
        None => 0,
    }
}

fn menu_label(window: Option<&Window>) -> &'static str {
    match window {
        Some(Window::Menu(menu, row)) => menu.items.get(*row).map_or("", |item| item.0),
        Some(Window::Class(_, row)) => menus::CLASS.get(*row).map_or("", |setting| setting.label),
        Some(Window::Lines(label, ..)) => label,
        _ => "",
    }
}

pub(crate) fn diagnostic_line(diagnostic: &Diagnostic) -> String {
    let kind = match diagnostic.severity {
        Severity::Info => "Ignored",
        Severity::Warning => "Warning",
        Severity::Error => "Error",
    };
    let location = printable(&diagnostic.location.to_string());
    if References::is_safe_message(&diagnostic.message) {
        format!("{kind} {location}: {}", diagnostic.message)
    } else {
        format!("{kind} {location}")
    }
}

pub(crate) fn printable(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

#[cfg(test)]
mod tests;
