//! SCFG-style menus: a stack of pop-up windows over a full-screen backdrop.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::Context as _;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use imp_config::{ConfigCheck, SectionKind};

use crate::archivers::Archivers;
use crate::blocks::Add;
use crate::ctl::{Control, display_name};
use crate::doors::Field;
use crate::events::Events;
use crate::links::Links;
use crate::menus::{self, Item, Menu, Records};
use crate::model::{Draft, Kind, Scope, Setting, option_label, option_matches};
use crate::squish::Squish;

mod doors;
mod draw;
mod records;

use draw::printable;

pub(crate) struct App {
    control: Option<Control>,
    opened: ConfigCheck,
    draft: Option<Draft>,
    archivers: Option<Archivers>,
    events: Option<Events>,
    squish: Option<Squish>,
    links: Links,
    stack: Vec<Window>,
    dialog: Option<Dialog>,
    status: String,
    last_network_poll: std::time::Instant,
}

type Rec = &'static Records;

enum Window {
    Menu(&'static Menu, usize),
    /// The blocks of a kind.
    Records(Rec, usize),
    /// One block: row 0 is its name, then its fields.
    Record(Rec, usize, usize),
    Areas(Rec, usize),
    /// The division begun on an area-list row.
    Division(Rec, usize, usize),
    Archivers(usize),
    /// One archiver: row 0 is its name, then its fields.
    Archiver(usize, usize),
    Lines(&'static str, &'static Setting, Scope, usize),
    Doors(usize),
    /// One door: its fields depend on the door's mode.
    Door(usize, usize),
    Events(usize),
    Squish(usize),
    BinkpPeers(usize),
    Links(usize),
    Subscriptions(usize),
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
    /// A new block after a row (or at the end), copying it if asked.
    NewBlock(Rec, Option<usize>, bool),
    Rename(Rec, usize),
    /// Chooses what to add to an area list after a row.
    AddEntry(Rec, Option<usize>),
    NewEntry(Rec, Option<usize>, Add),
    DivisionField(Rec, usize, usize),
    NewArchiver(Option<usize>, bool),
    RenameArchiver(usize),
    ArchiverField(usize, &'static str),
    Password(usize),
    PacketPassword(usize),
    LinkGroups(usize),
    LinkFlavour(usize),
    NewLink,
    NewDoor,
    NewDoorProgram(String),
    DoorField(usize, Field),
    /// Edits an event, or adds one with `None`.
    Event(Option<usize>),
    SquishLine(Option<usize>),
    BinkpPeer(Option<usize>),
    BinkpPassword(usize),
    NewSubscription,
}

#[derive(Clone, Copy)]
enum Action {
    DeleteBlock(Rec, usize),
    DeleteEntry(Rec, usize),
    DeleteArchiver(usize),
    DeleteLine(&'static Setting, Scope, usize),
    ClearPassword(usize),
    RemoveLink(usize),
    DeleteDoor(usize),
    DeleteEvent(usize),
    DeleteSquishLine(usize),
    DeleteBinkpPeer(usize),
    DeleteSubscription(usize),
}

#[derive(Clone, Copy)]
enum LinkInput {
    PacketPassword,
    Groups,
    Flavour,
}

const SAVE: [&str; 3] = ["Yes", "No", "Cancel"];

impl App {
    pub(crate) fn open(system: &Path) -> Self {
        let mut app = Self {
            control: None,
            opened: ConfigCheck::run(system),
            draft: None,
            archivers: None,
            events: None,
            squish: None,
            links: Links::open(None),
            stack: vec![Window::Menu(&menus::MAIN, 0)],
            dialog: None,
            status: String::new(),
            last_network_poll: std::time::Instant::now(),
        };
        app.reload(system);
        app
    }

    fn reload(&mut self, path: &Path) {
        let (control, opened) = Control::open(path);
        self.draft = control
            .as_ref()
            .and_then(|control| Draft::open(control).ok());
        if !self.links.dirty() {
            self.links = Links::open(control.as_ref());
        }
        if !self.archivers.as_ref().is_some_and(Archivers::dirty) {
            self.archivers = None;
        }
        if !self.events.as_ref().is_some_and(Events::dirty) {
            self.events = self
                .draft
                .as_ref()
                .and_then(|draft| Events::open(&draft.config).ok());
        }
        if !self.squish.as_ref().is_some_and(Squish::dirty) {
            self.squish = self
                .draft
                .as_ref()
                .and_then(|draft| Squish::open(&draft.config).ok());
        }
        self.control = control;
        self.opened = opened;
    }

    /// The configuration check, with warnings for events whose exit level
    /// no Event Action handles.
    fn check(&self) -> Cow<'_, ConfigCheck> {
        let Some(draft) = &self.draft else {
            return Cow::Borrowed(&self.opened);
        };
        let unmapped = self.events.as_ref().map_or_default(|events| {
            imp_config::MaxCtlSettings::parse(&draft.config)
                .map_or_default(|settings| events.unmapped(&settings))
        });
        if unmapped.is_empty() {
            return Cow::Borrowed(&draft.check);
        }
        let mut check = draft.check.clone();
        let file = self.events.as_ref().map(|events| events.file.clone());
        for (line, level) in unmapped {
            check.diagnostics.push(imp_config::Diagnostic {
                location: imp_config::SourceLocation {
                    file: file.clone().unwrap_or_default(),
                    line,
                    column: 1,
                },
                severity: imp_config::Severity::Warning,
                message: format!("event exit level {level} has no Event Action"),
            });
        }
        Cow::Owned(check)
    }

    fn dirty(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::dirty)
            || self.archivers.as_ref().is_some_and(Archivers::dirty)
            || self.events.as_ref().is_some_and(Events::dirty)
            || self.squish.as_ref().is_some_and(Squish::dirty)
            || self.links.dirty()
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
        if matches!(self.stack.last(), Some(Window::Subscriptions(_))) {
            match key.code {
                KeyCode::F(5) => {
                    self.open_subscriptions(true);
                    return false;
                }
                KeyCode::Char(' ') | KeyCode::Enter | KeyCode::Right => {
                    let row = cursor_of(self.stack.last());
                    if let Err(error) = self.links.toggle_row(row) {
                        self.status = printable(&error.to_string());
                    }
                    return false;
                }
                _ => {}
            }
        }
        if matches!(self.stack.last(), Some(Window::BinkpPeers(_)))
            && key.code == KeyCode::Char('p')
        {
            let row = cursor_of(self.stack.last());
            if row < self.binkp_peers().len() {
                self.dialog = Some(Dialog::Input {
                    title: "New binkp session password (blank clears)".into(),
                    text: String::new(),
                    secret: true,
                    target: Target::BinkpPassword(row),
                });
            }
            return false;
        }
        if matches!(self.stack.last(), Some(Window::Links(_))) {
            match key.code {
                KeyCode::Char('p') => {
                    self.link_input(LinkInput::PacketPassword);
                    return false;
                }
                KeyCode::Char('g') => {
                    self.link_input(LinkInput::Groups);
                    return false;
                }
                KeyCode::Char('f') => {
                    self.link_input(LinkInput::Flavour);
                    return false;
                }
                KeyCode::Char('a') => {
                    let row = cursor_of(self.stack.last());
                    if row < self.link_count()
                        && let Err(error) = self.links.toggle_auto_create(row)
                    {
                        self.status = printable(&error.to_string());
                    }
                    return false;
                }
                KeyCode::Char('x') => {
                    let row = cursor_of(self.stack.last());
                    if row < self.link_count() {
                        self.dialog = Some(Dialog::Confirm(
                            "Remove this FTN link and its subscriptions?".into(),
                            Action::RemoveLink(row),
                        ));
                    }
                    return false;
                }
                _ => {}
            }
        }
        let len = self.rows(self.stack.len() - 1).len();
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let Some(window) = self.stack.last_mut() else {
            return false;
        };
        let cursor = cursor(window);
        match key.code {
            KeyCode::Up if control => self.move_entry(true),
            KeyCode::Down if control => self.move_entry(false),
            KeyCode::Char('[') => self.move_entry(true),
            KeyCode::Char(']') => self.move_entry(false),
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

    pub(crate) fn poll(&mut self) {
        if matches!(self.stack.last(), Some(Window::Subscriptions(_)))
            && self.last_network_poll.elapsed() >= std::time::Duration::from_secs(5)
        {
            self.last_network_poll = std::time::Instant::now();
            if let Err(error) = self.links.poll_cache() {
                self.status = printable(&error.to_string());
            }
        }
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
                    .trim_start()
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
                Item::Setting(scope, setting) => Some((setting, *scope)),
                _ => None,
            },
            Window::Record(records, index, row) => Some((
                records.fields.get(row.checked_sub(1)?)?,
                Scope::Block(records.kind, *index),
            )),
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
                Some(Item::Records(records)) => Some(Window::Records(records, 0)),
                Some(Item::Areas(records)) => Some(Window::Areas(records, 0)),
                Some(Item::Archivers) => self.open_archivers().then_some(Window::Archivers(0)),
                Some(Item::Doors) => Some(Window::Doors(0)),
                Some(Item::Events) => self.open_events().then_some(Window::Events(0)),
                Some(Item::Squish) => self.open_squish().then_some(Window::Squish(0)),
                Some(Item::BinkpPeers) => Some(Window::BinkpPeers(0)),
                Some(Item::Links) => Some(Window::Links(0)),
                Some(Item::Subscriptions) => {
                    self.open_subscriptions(false);
                    Some(Window::Subscriptions(0))
                }
                Some(Item::Check) => Some(Window::Check(0)),
                Some(Item::Setting(..)) | None => None,
            },
            _ => self.open_record(),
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
        } else if let Some(dialog) = self.record_input() {
            self.dialog = Some(dialog);
        } else {
            match self.stack.last() {
                Some(Window::Lines(label, setting, scope, row)) => {
                    let lines = self.lines(setting, scope);
                    if let Some(text) = lines.get(*row) {
                        self.dialog = Some(input(
                            *label,
                            text.clone(),
                            Target::Line(setting, *scope, Some(*row)),
                        ));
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
                Some(Window::Squish(row)) if self.squish_count() > *row => {
                    self.dialog = Some(input(
                        "Squish setting",
                        self.squish_line(*row).unwrap_or_default(),
                        Target::SquishLine(Some(*row)),
                    ));
                }
                Some(Window::BinkpPeers(row)) => {
                    if let Some(peer) = self.binkp_peers().get(*row) {
                        self.dialog = Some(input(
                            "FTN address and endpoint (- for inbound only)",
                            format!(
                                "{} {}",
                                peer.address,
                                peer.endpoint.as_deref().unwrap_or("-")
                            ),
                            Target::BinkpPeer(Some(*row)),
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    fn edit(&mut self, setting: &'static Setting, scope: Scope) {
        let Some(draft) = &self.draft else { return };
        let current = draft.value(setting, &scope);
        let title = draw::label(self.stack.last()).to_owned();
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
                target: Target::Setting(setting, scope),
            }
        };
        self.dialog = Some(match setting.kind {
            Kind::Toggle => {
                let value = current.is_none().then_some("");
                self.apply(|draft, control| draft.set(control, setting, &scope, value));
                return;
            }
            Kind::Lines | Kind::Options(_) => {
                let label = draw::label(self.stack.last());
                self.stack.push(Window::Lines(label, setting, scope, 0));
                return;
            }
            Kind::Switch => pick(vec!["on".into(), "off".into()], None),
            Kind::Choice(options) => {
                pick(options.iter().map(|&option| option.into()).collect(), None)
            }
            Kind::Class => pick(draft.blocks(SectionKind::Access), None),
            Kind::Flags(options) | Kind::FlagLines(options) => {
                let (options, chosen) = flags(options, current.as_deref().unwrap_or_default());
                pick(options, Some(chosen))
            }
            Kind::Text | Kind::Words | Kind::Number(..) => input(
                title,
                current.unwrap_or_default(),
                Target::Setting(setting, scope),
            ),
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
        if let Some(Window::Lines(label, setting, scope, _)) = self.stack.last() {
            self.dialog = Some(input(
                *label,
                String::new(),
                Target::Line(setting, *scope, None),
            ));
        } else if matches!(self.stack.last(), Some(Window::Squish(_))) {
            self.dialog = Some(input(
                "New Squish setting",
                String::new(),
                Target::SquishLine(None),
            ));
        } else if matches!(self.stack.last(), Some(Window::BinkpPeers(_))) {
            self.dialog = Some(input(
                "FTN address and endpoint (- for inbound only)",
                String::new(),
                Target::BinkpPeer(None),
            ));
        } else if matches!(self.stack.last(), Some(Window::Subscriptions(_))) {
            self.dialog = Some(input(
                "Echo tag and FTN address",
                String::new(),
                Target::NewSubscription,
            ));
        } else if matches!(self.stack.last(), Some(Window::Links(_))) {
            self.dialog = Some(input(
                "New FTN link address",
                String::new(),
                Target::NewLink,
            ));
        } else {
            self.add_record();
        }
    }

    fn delete(&mut self) {
        let confirm = match self.stack.last() {
            Some(Window::Lines(_, setting, scope, row)) => {
                (*row < self.lines(setting, scope).len()).then(|| {
                    (
                        "Delete this entry?".into(),
                        Action::DeleteLine(setting, *scope, *row),
                    )
                })
            }
            Some(Window::Links(row)) if self.link_count() > *row => Some((
                "Clear this link's AreaFix password?".into(),
                Action::ClearPassword(*row),
            )),
            Some(Window::Squish(row)) if self.squish_count() > *row => Some((
                "Delete this Squish setting?".into(),
                Action::DeleteSquishLine(*row),
            )),
            Some(Window::BinkpPeers(row)) if self.binkp_peers().len() > *row => Some((
                "Delete this binkp peer?".into(),
                Action::DeleteBinkpPeer(*row),
            )),
            Some(Window::Subscriptions(row)) => self.links.subscribed_index(*row).map(|index| {
                (
                    "Remove this FTN echo subscription?".into(),
                    Action::DeleteSubscription(index),
                )
            }),
            _ => {
                if let Some((setting, scope)) = self.setting() {
                    if !matches!(setting.kind, Kind::Lines | Kind::Options(_)) {
                        self.apply(|draft, control| draft.set(control, setting, &scope, None));
                    }
                    None
                } else {
                    self.delete_record()
                }
            }
        };
        if let Some((message, action)) = confirm {
            self.dialog = Some(Dialog::Confirm(message, action));
        }
    }

    fn help(&mut self) {
        let door = match self.stack.last() {
            Some(&Window::Door(index, row)) => self
                .doors()
                .into_iter()
                .nth(index)
                .and_then(|door| door.fields().get(row).copied()),
            _ => None,
        };
        let (title, text) = if let Some(field) = door {
            (field.label().to_owned(), field.help().to_owned())
        } else if let Some((setting, _)) = self.setting() {
            let mut text = setting.help.to_owned();
            text.push_str(match setting.kind {
                Kind::Toggle => "\n\nEnter switches Yes and No.",
                Kind::Lines | Kind::Options(_) => "\n\nEnter opens the list.",
                _ => "\n\nEnter edits. Del restores the default.",
            });
            (draw::label(self.stack.last()).to_owned(), text)
        } else {
            ("Help".into(), draw::help(self.stack.last()).into())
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
                self.links = Links::open(self.control.as_ref());
                self.archivers = None;
                self.events = None;
                self.squish = None;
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
        if self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.check.has_errors())
        {
            self.status =
                "Configuration errors must be fixed before saving; see the configuration check."
                    .into();
            return false;
        }
        if let Some(draft) = &self.draft
            && let Err(error) = crate::binkp::validate(control, draft, self.squish.as_ref())
        {
            self.status = printable(&error.to_string());
            return false;
        }
        let mut messages = Vec::new();
        if self.links.dirty() {
            let config = self.network_config().ok().map(|(_, config)| config);
            if let Err(error) = self.links.save(control, config.as_ref()) {
                self.status = printable(&format!("{error:#}"));
                return false;
            }
            messages.push("Saved FTN links and subscriptions; no restart needed.".to_owned());
        }
        if let Some(archivers) = self
            .archivers
            .as_mut()
            .filter(|archivers| archivers.dirty())
        {
            let saved = control.lock().and_then(|_lock| archivers.save(|| Ok(())));
            if let Err(error) = saved {
                self.status = printable(&format!("{error:#}"));
                return false;
            }
            messages.push(format!("Saved {}.", display_name(&archivers.file)));
        }
        if let Some(events) = self.events.as_mut().filter(|events| events.dirty()) {
            let saved = control.lock().and_then(|_lock| events.save(|| Ok(())));
            if let Err(error) = saved {
                self.status = printable(&format!("{error:#}"));
                return false;
            }
            messages.push(format!("Saved {}.", display_name(&events.file)));
        }
        if let Some(squish) = self.squish.as_mut().filter(|squish| squish.dirty()) {
            let saved = control.lock().and_then(|_lock| squish.save(|| Ok(())));
            if let Err(error) = saved {
                self.status = printable(&format!("{error:#}"));
                return false;
            }
            messages.push(format!("Saved {}.", display_name(&squish.file)));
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
            Action::RemoveLink(link) => {
                if let Err(error) = self.links.remove_link(link) {
                    self.status = printable(&error.to_string());
                }
            }
            Action::DeleteSquishLine(index) => {
                if let Some(squish) = &mut self.squish
                    && let Err(error) = squish.set(Some(index), None)
                {
                    self.status = printable(&error.to_string());
                }
            }
            Action::DeleteBinkpPeer(index) => {
                self.apply(|draft, control| {
                    draft.set_line(
                        control,
                        &menus::BINKP_PEER,
                        &Scope::System,
                        Some(index),
                        None,
                    )
                });
            }
            Action::DeleteSubscription(index) => {
                if let Err(error) = self.links.remove_subscription(index) {
                    self.status = printable(&error.to_string());
                }
            }
            Action::DeleteDoor(_) | Action::DeleteEvent(_) => self.door_confirm(action),
            action => self.confirm_record(action),
        }
        self.clamp();
    }

    /// Keeps the cursor on an existing row after the list changed.
    fn clamp(&mut self) {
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
                if value.is_none() {
                    self.status = "A value is required.".into();
                    return false;
                }
                let done = self
                    .apply(|draft, control| draft.set_line(control, setting, scope, *row, value));
                if done && row.is_none() {
                    let last = self.lines(setting, scope).len().saturating_sub(1);
                    if let Some(window) = self.stack.last_mut() {
                        *cursor(window) = last;
                    }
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
            Target::PacketPassword(link) => {
                let replacement = (!text.trim().is_empty()).then_some(text.trim());
                match self.links.set_packet_password(*link, replacement) {
                    Ok(()) => true,
                    Err(error) => {
                        self.status = printable(&error.to_string());
                        false
                    }
                }
            }
            Target::LinkGroups(link) => match self.links.set_groups(*link, text.trim()) {
                Ok(()) => true,
                Err(error) => {
                    self.status = printable(&error.to_string());
                    false
                }
            },
            Target::LinkFlavour(link) => match self.links.set_flavour(*link, text.trim()) {
                Ok(()) => true,
                Err(error) => {
                    self.status = printable(&error.to_string());
                    false
                }
            },
            Target::NewLink => match self.links.add_link(text.trim()) {
                Ok(()) => true,
                Err(error) => {
                    self.status = printable(&error.to_string());
                    false
                }
            },
            Target::SquishLine(index) => self.commit_squish_input(*index, value),
            Target::BinkpPeer(index) => self.commit_binkp_peer(*index, text),
            Target::BinkpPassword(index) => self.commit_binkp_password(*index, text),
            Target::NewSubscription => match self.links.add_subscription(text.trim()) {
                Ok(()) => {
                    let last = self.links.last_subscription_row().unwrap_or_default();
                    if let Some(window) = self.stack.last_mut() {
                        *cursor(window) = last;
                    }
                    true
                }
                Err(error) => {
                    self.status = printable(&error.to_string());
                    false
                }
            },
            Target::NewDoor
            | Target::NewDoorProgram(_)
            | Target::DoorField(..)
            | Target::Event(_) => self.commit_door(text.trim(), target),
            target => self.commit_record(text.trim(), target),
        }
    }

    fn commit_squish_input(&mut self, index: Option<usize>, value: Option<&str>) -> bool {
        let Some(value) = value else {
            self.status = "A value is required.".into();
            return false;
        };
        let result = self.squish.as_mut().map_or_else(
            || Err(anyhow::anyhow!("Squish configuration unavailable")),
            |squish| squish.set(index, Some(value)),
        );
        match result {
            Ok(()) => {
                if index.is_none() {
                    let last = self.squish_count().saturating_sub(1);
                    if let Some(window) = self.stack.last_mut() {
                        *cursor(window) = last;
                    }
                }
                true
            }
            Err(error) => {
                self.status = printable(&error.to_string());
                false
            }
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
                match &target {
                    Target::Setting(setting, scope) => {
                        if self.apply(|draft, control| {
                            draft.set(control, setting, scope, value.as_deref())
                        }) {
                            return;
                        }
                    }
                    Target::DoorField(..) => {
                        if self.commit_door(value.as_deref().unwrap_or_default(), &target) {
                            return;
                        }
                    }
                    Target::AddEntry(records, row) => {
                        let how = if cursor == 0 {
                            Add::Area
                        } else {
                            Add::Division
                        };
                        self.dialog = Some(input(
                            format!("New {} name", if cursor == 0 { "area" } else { "division" }),
                            String::new(),
                            Target::NewEntry(records, *row, how),
                        ));
                        return;
                    }
                    _ => return,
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

    fn binkp_peers(&self) -> Vec<imp_config::binkp::Peer> {
        self.draft
            .as_ref()
            .and_then(|draft| imp_config::MaxCtlSettings::parse(&draft.config).ok())
            .map_or_else(Vec::new, |settings| settings.v4.binkp.peers)
    }

    fn commit_binkp_peer(&mut self, index: Option<usize>, text: &str) -> bool {
        let words: Vec<_> = text.split_whitespace().collect();
        if words.len() != 2 {
            self.status = "Enter an FTN address and endpoint (or -).".into();
            return false;
        }
        let password = index
            .and_then(|row| {
                self.binkp_peers()
                    .get(row)
                    .and_then(|peer| peer.password().map(str::to_owned))
            })
            .unwrap_or_else(|| "-".into());
        self.set_binkp_peer(index, words[0], words[1], &password)
    }

    fn commit_binkp_password(&mut self, index: usize, text: &str) -> bool {
        let peers = self.binkp_peers();
        let Some(peer) = peers.get(index) else {
            self.status = "No binkp peer selected.".into();
            return false;
        };
        let password = if text.is_empty() { "-" } else { text };
        if password != "-"
            && (!(1..=128).contains(&password.len())
                || !password.bytes().all(|byte| byte.is_ascii_graphic()))
        {
            self.status = "Use 1 to 128 printable ASCII characters without spaces.".into();
            return false;
        }
        self.set_binkp_peer(
            Some(index),
            &peer.address.to_string(),
            peer.endpoint.as_deref().unwrap_or("-"),
            password,
        )
    }

    fn set_binkp_peer(
        &mut self,
        index: Option<usize>,
        address: &str,
        endpoint: &str,
        password: &str,
    ) -> bool {
        let line = [address, endpoint, password]
            .iter()
            .map(|value| crate::source::argument(value))
            .collect::<anyhow::Result<Vec<_>>>();
        let Ok(line) = line else {
            self.status = "Invalid binkp peer value.".into();
            return false;
        };
        let done = self.apply(|draft, control| {
            draft.set_line(
                control,
                &menus::BINKP_PEER,
                &Scope::System,
                index,
                Some(&line.join(" ")),
            )
        });
        if !done {
            self.status =
                "Invalid binkp peer settings; check address, endpoint and password.".into();
        }
        done
    }

    fn squish_count(&self) -> usize {
        self.squish.as_ref().map_or(0, |squish| squish.list().len())
    }

    fn squish_line(&self, index: usize) -> Option<String> {
        self.squish.as_ref()?.list().get(index).cloned()
    }

    fn network_config(
        &self,
    ) -> anyhow::Result<(
        imp_config::areafix::Settings,
        imp_config::squish::SquishConfig,
    )> {
        let draft = self
            .draft
            .as_ref()
            .context("Configuration is unavailable")?;
        let settings = imp_config::MaxCtlSettings::parse(&draft.config)
            .map_err(|error| anyhow::anyhow!("Check control settings at {}", error.location))?;
        let paths = imp_config::system_resolver(&draft.config, Some(&settings))?;
        let squish_path = settings.v4.binkp.squish.as_deref().unwrap_or("squish.cfg");
        let squish = match &self.squish {
            Some(squish) => squish.parsed(&paths)?,
            None => imp_config::squish::SquishConfig::load(&paths, squish_path)?,
        };
        Ok((settings.v4.areafix, squish))
    }

    fn open_subscriptions(&mut self, force: bool) {
        match self.network_config() {
            Ok((settings, config)) => match self.links.refresh_lists(&settings, &config, force) {
                Ok(count) if count > 0 => {
                    self.status = format!("Queued {count} AreaFix list request(s).");
                }
                Ok(_) => {}
                Err(error) => self.status = printable(&error.to_string()),
            },
            Err(error) => self.status = printable(&error.to_string()),
        }
    }

    fn open_squish(&mut self) -> bool {
        let Some(config) = self.draft.as_ref().map(|draft| &draft.config) else {
            return false;
        };
        if self.squish.as_ref().is_some_and(Squish::dirty) {
            return true;
        }
        match Squish::open(config) {
            Ok(squish) => {
                self.squish = Some(squish);
                true
            }
            Err(error) => {
                self.status = printable(&format!("{error:#}"));
                false
            }
        }
    }

    fn link_input(&mut self, field: LinkInput) {
        let row = cursor_of(self.stack.last());
        if row >= self.link_count() {
            return;
        }
        let (title, text, secret, target) = match field {
            LinkInput::PacketPassword => (
                "Packet password",
                String::new(),
                true,
                Target::PacketPassword(row),
            ),
            LinkInput::Groups => (
                "FTN access groups",
                self.links
                    .list
                    .as_ref()
                    .ok()
                    .and_then(|links| links.get(row))
                    .map_or_else(String::new, |link| link.groups.clone()),
                false,
                Target::LinkGroups(row),
            ),
            LinkInput::Flavour => (
                "Delivery flavour (normal/crash/hold/direct/immediate)",
                self.links
                    .list
                    .as_ref()
                    .ok()
                    .and_then(|links| links.get(row))
                    .map_or_else(String::new, |link| {
                        format!("{:?}", link.flavour).to_ascii_lowercase()
                    }),
                false,
                Target::LinkFlavour(row),
            ),
        };
        self.dialog = Some(Dialog::Input {
            title: title.into(),
            text,
            secret,
            target,
        });
    }
}

fn input(title: impl Into<String>, text: String, target: Target) -> Dialog {
    Dialog::Input {
        title: title.into(),
        text,
        secret: false,
        target,
    }
}

/// The options of a flag pick and which are chosen. Values the editor does
/// not know are kept as extra chosen options so saving never drops them.
fn flags(options: &[&str], current: &str) -> (Vec<String>, Vec<bool>) {
    let values: Vec<&str> = current.split_whitespace().collect();
    let mut labels: Vec<String> = options
        .iter()
        .map(|&option| option_label(option).to_owned())
        .collect();
    let mut chosen: Vec<bool> = options
        .iter()
        .map(|option| values.iter().any(|value| option_matches(option, value)))
        .collect();
    for value in values {
        if !options.iter().any(|option| option_matches(option, value)) {
            labels.push(value.to_owned());
            chosen.push(true);
        }
    }
    (labels, chosen)
}

fn cursor(window: &mut Window) -> &mut usize {
    match window {
        Window::Menu(_, row)
        | Window::Records(_, row)
        | Window::Record(.., row)
        | Window::Areas(_, row)
        | Window::Division(.., row)
        | Window::Archivers(row)
        | Window::Archiver(_, row)
        | Window::Lines(.., row)
        | Window::Doors(row)
        | Window::Door(_, row)
        | Window::Events(row)
        | Window::Squish(row)
        | Window::BinkpPeers(row)
        | Window::Links(row)
        | Window::Subscriptions(row)
        | Window::Check(row) => row,
    }
}

fn cursor_of(window: Option<&Window>) -> usize {
    match window {
        Some(
            Window::Menu(_, row)
            | Window::Records(_, row)
            | Window::Record(.., row)
            | Window::Areas(_, row)
            | Window::Division(.., row)
            | Window::Archivers(row)
            | Window::Archiver(_, row)
            | Window::Lines(.., row)
            | Window::Doors(row)
            | Window::Door(_, row)
            | Window::Events(row)
            | Window::Squish(row)
            | Window::BinkpPeers(row)
            | Window::Links(row)
            | Window::Subscriptions(row)
            | Window::Check(row),
        ) => *row,
        None => 0,
    }
}

#[cfg(test)]
mod tests;
