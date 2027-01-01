//! Window rows, titles, hints, and rendering.

use std::path::{Path, PathBuf};

use imp_config::{Diagnostic, Severity};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Block, Clear, List, ListState, Paragraph, Wrap};

use crate::archivers::{self, Archivers};
use crate::blocks::{DIVISION_FIELDS, What};
use crate::menus::{Item, Menu};
use crate::model::{Kind, Scope, Setting};
use crate::references::References;

use super::{App, Dialog, SAVE, Target, Window, cursor_of};

fn pair(label: &str, value: &str, width: usize) -> String {
    format!("{label:<width$}  {}", printable(value))
}

fn width<'a>(labels: impl Iterator<Item = &'a str>) -> usize {
    labels.map(str::len).max().unwrap_or(0)
}

impl App {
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
            Kind::Lines | Kind::Options(_) => match draft.lines(setting, scope).len() {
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
    pub(super) fn labels(&self, index: usize) -> Vec<String> {
        match &self.stack[index] {
            Window::Menu(menu, _) => menu
                .items
                .iter()
                .map(|(label, _)| (*label).into())
                .collect(),
            Window::Record(records, ..) => std::iter::once("Name")
                .chain(records.fields.iter().map(|setting| setting.label))
                .map(Into::into)
                .collect(),
            Window::Division(..) => DIVISION_FIELDS.iter().map(|&label| label.into()).collect(),
            Window::Archiver(..) => std::iter::once("Name")
                .chain(archivers::FIELDS.iter().map(|field| field.1))
                .map(Into::into)
                .collect(),
            Window::Door(door, _) => self.door_labels(*door),
            _ => self.rows(index),
        }
    }

    pub(super) fn rows(&self, index: usize) -> Vec<String> {
        match &self.stack[index] {
            Window::Menu(menu, _) => self.menu_rows(menu),
            Window::Records(records, _) => {
                let Some(draft) = &self.draft else {
                    return Vec::new();
                };
                let names = draft.blocks(records.kind);
                let width = width(names.iter().map(String::as_str));
                let first = &records.fields[0];
                names
                    .iter()
                    .enumerate()
                    .map(|(block, name)| {
                        let value = self.value(first, &Scope::Block(records.kind, block));
                        format!("{:<width$}  {} {value}", printable(name), first.label)
                    })
                    .collect()
            }
            Window::Record(records, block, _) => {
                let scope = Scope::Block(records.kind, *block);
                let name = self
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.blocks(records.kind).get(*block).cloned())
                    .unwrap_or_default();
                let width = width(records.fields.iter().map(|setting| setting.label));
                std::iter::once(pair("Name", &name, width))
                    .chain(
                        records.fields.iter().map(|setting| {
                            pair(setting.label, &self.value(setting, &scope), width)
                        }),
                    )
                    .collect()
            }
            Window::Areas(records, _) => self.area_rows(records.kind),
            Window::Division(records, entry, _) => {
                let values = self
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.division(records.kind, *entry))
                    .unwrap_or_default();
                let width = width(DIVISION_FIELDS.iter().copied());
                DIVISION_FIELDS
                    .iter()
                    .zip(&values)
                    .map(|(label, value)| pair(label, value, width))
                    .collect()
            }
            Window::Archivers(_) => self
                .archivers
                .as_ref()
                .map_or_default(Archivers::names)
                .iter()
                .map(|name| printable(name))
                .collect(),
            Window::Archiver(archiver, _) => self.archiver_rows(*archiver),
            Window::Lines(_, setting, scope, _) => self
                .lines(setting, scope)
                .iter()
                .map(|line| printable(line))
                .collect(),
            Window::Squish(_) => self.squish.as_ref().map_or_else(Vec::new, |squish| {
                squish
                    .preview()
                    .iter()
                    .map(|line| printable(line))
                    .collect()
            }),
            Window::BinkpPeers(_) => self.binkp_rows(),
            Window::Subscriptions(_) => self.subscription_rows(),
            window @ (Window::Doors(_) | Window::Door(..) | Window::Events(_)) => {
                self.door_rows(window)
            }

            Window::Links(_) => self.link_rows(),
            Window::Check(_) => {
                let check = self.check();
                let entry = self.entry();
                let base = entry.parent().unwrap_or(Path::new(""));
                if check.diagnostics.is_empty() {
                    vec!["No problems found.".into()]
                } else {
                    check
                        .by_file()
                        .into_iter()
                        .flat_map(|(_, diagnostics)| {
                            diagnostics
                                .into_iter()
                                .map(|diagnostic| diagnostic_line(diagnostic, base))
                        })
                        .collect()
                }
            }
        }
    }

    fn subscription_rows(&self) -> Vec<String> {
        match &self.links.subscriptions {
            Ok(_) => self
                .links
                .display_rows()
                .into_iter()
                .map(|row| match row {
                    crate::links::SubscriptionRow::Status(status) => printable(&status),
                    crate::links::SubscriptionRow::Echo {
                        tag,
                        address,
                        checked,
                    } => format!(
                        "[{}] {tag:<24}  {}",
                        if checked { 'x' } else { ' ' },
                        printable(&address)
                    ),
                })
                .collect(),
            Err(error) => vec![printable(&error.to_string())],
        }
    }

    fn binkp_rows(&self) -> Vec<String> {
        self.binkp_peers()
            .iter()
            .map(|peer| {
                format!(
                    "{}  {}  session password: {}",
                    peer.address,
                    printable(peer.endpoint.as_deref().unwrap_or("inbound only")),
                    if peer.password().is_some() {
                        "set"
                    } else {
                        "UNSECURED"
                    }
                )
            })
            .collect()
    }

    fn menu_rows(&self, menu: &Menu) -> Vec<String> {
        let width = width(menu.items.iter().map(|(label, _)| *label));
        menu.items
            .iter()
            .map(|(label, item)| match item {
                Item::Setting(scope, setting) => pair(label, &self.value(setting, scope), width),
                Item::Check => {
                    let check = self.check();
                    pair(
                        label,
                        &format!(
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

    fn archiver_rows(&self, archiver: usize) -> Vec<String> {
        let Some(archivers) = &self.archivers else {
            return Vec::new();
        };
        let name = archivers.names().get(archiver).cloned().unwrap_or_default();
        let width = width(archivers::FIELDS.iter().map(|field| field.1));
        std::iter::once(pair("Name", &name, width))
            .chain(archivers::FIELDS.iter().map(|(keyword, label, _)| {
                let value = archivers
                    .value(archiver, keyword)
                    .unwrap_or_else(|| "(not set)".into());
                pair(label, &value, width)
            }))
            .collect()
    }

    fn area_rows(&self, kind: imp_config::SectionKind) -> Vec<String> {
        let Some(draft) = &self.draft else {
            return Vec::new();
        };
        let entries = draft.entries(kind);
        let short = |name: &str| name.rsplit('.').next().unwrap_or(name).to_owned();
        let width = entries
            .iter()
            .map(|entry| entry.depth * 2 + short(&entry.name).len() + 2)
            .max()
            .unwrap_or(0);
        entries
            .iter()
            .map(|entry| {
                let indent = "  ".repeat(entry.depth);
                let name = printable(&short(&entry.name));
                let text = match entry.what {
                    What::Area(_) => format!("{indent}{name}"),
                    What::Begin => format!("{indent}[{name}]"),
                    What::End => format!("{indent}[end {name}]"),
                };
                if entry.description.is_empty() {
                    text
                } else {
                    format!("{text:<width$}  {}", printable(&entry.description))
                }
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
                    let groups = if link.groups.is_empty() {
                        "no groups".to_owned()
                    } else {
                        printable(&link.groups)
                    };
                    format!(
                        "{:<20}  AreaFix: {state:<7} Packet: {:<7} {}  {}  auto-create: {}",
                        printable(&link.address.to_string()),
                        if link.credentials.packet.is_some() {
                            "set"
                        } else {
                            "not set"
                        },
                        format!("{:?}", link.flavour).to_ascii_lowercase(),
                        groups,
                        if link.auto_create { "yes" } else { "no" },
                    )
                })
                .collect(),
            Err(error) => vec![printable(&error.to_string())],
        }
    }

    fn title(&self, index: usize) -> String {
        let named = |noun: &str, name: Option<String>| {
            let mut chars = noun.chars();
            let noun: String = chars
                .next()
                .map(|first| first.to_ascii_uppercase())
                .into_iter()
                .chain(chars)
                .collect();
            format!("{noun}: {}", printable(&name.unwrap_or_default()))
        };
        match &self.stack[index] {
            Window::Menu(menu, _) => menu.title.into(),
            Window::Records(records, _) | Window::Areas(records, _) => records.title.into(),
            Window::Record(records, block, _) => named(
                records.noun,
                self.draft
                    .as_ref()
                    .and_then(|draft| draft.blocks(records.kind).get(*block).cloned()),
            ),
            Window::Division(records, entry, _) => named(
                "division",
                self.draft.as_ref().and_then(|draft| {
                    draft
                        .entries(records.kind)
                        .get(*entry)
                        .map(|entry| entry.name.clone())
                }),
            ),
            Window::Archivers(_) => "Archivers".into(),
            Window::Archiver(archiver, _) => named(
                "archiver",
                self.archivers
                    .as_ref()
                    .and_then(|archivers| archivers.names().get(*archiver).cloned()),
            ),
            Window::Lines(label, ..) => (*label).into(),
            window @ (Window::Doors(_) | Window::Door(..) | Window::Events(_)) => {
                self.door_title(window)
            }
            Window::Links(_) => "FTN Links".into(),
            Window::Squish(_) => "Squish Configuration".into(),
            Window::BinkpPeers(_) => "Binkp Peers".into(),
            Window::Subscriptions(_) => "FTN Echo Subscriptions".into(),
            Window::Check(_) => "Configuration Check".into(),
        }
    }

    fn entry(&self) -> PathBuf {
        self.control.as_ref().map_or_else(
            || self.opened.entry.clone(),
            |control| control.entry().to_owned(),
        )
    }

    pub(crate) fn draw(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        let path = self.entry();
        let changed = if self.dirty() { " [changed]" } else { "" };
        let prefix = " Imperator Configuration - ";
        let room = usize::from(area.width)
            .saturating_sub(prefix.chars().count() + changed.chars().count() + 3);
        frame.render_widget(
            Block::bordered().title(
                ratatui::text::Line::from(format!(
                    "{prefix}{}{changed} ",
                    tail(&printable(&path.display().to_string()), room)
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
            (None, Some(Window::Doors(_) | Window::Events(_) | Window::Squish(_))) => {
                "Enter: Edit  Ins: Add  Del: Remove  Esc: Back  F1: Help"
            }
            (None, Some(Window::Subscriptions(_))) => {
                "Enter/Space: Toggle  Ins: Add  Del: Remove  F5: Refresh lists  Esc: Back"
            }
            (None, Some(Window::Door(..))) => "Enter: Edit  Del: Clear  Esc: Back  F1: Help",
            (None, Some(Window::Records(..) | Window::Archivers(_))) => {
                "Enter: Edit  Ins: Add  F5: Copy  Del: Remove  Esc: Back  F1: Help"
            }
            (None, Some(Window::Areas(..))) => {
                "Enter: Edit  Ins: Add  F5: Copy  Del: Remove  [ ]: Move  Esc: Back  F1: Help"
            }
            (None, Some(Window::Lines(..))) => {
                "Enter: Edit  Ins: Add  Del: Remove  [ ]: Move  Esc: Back  F1: Help"
            }
            (None, Some(Window::Links(_))) => {
                "Enter: AreaFix password  p: Packet  g: Groups  f: Flavour  a: Auto-create  Ins: Add  Del: Clear  x: Remove"
            }
            (None, Some(Window::BinkpPeers(_))) => {
                "Enter: Edit address/endpoint  p: Session password  Ins: Add  Del: Remove"
            }
            (None, Some(Window::Check(_))) => "Up/Down: Scroll  Esc: Back  F1: Help",
            (None, Some(Window::Division(..))) => "Enter: Edit  Esc: Back  F1: Help",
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

/// The label of the highlighted row, used as a dialog title.
pub(super) fn label(window: Option<&Window>) -> &'static str {
    match window {
        Some(Window::Menu(menu, row)) => menu.items.get(*row).map_or("", |item| item.0),
        Some(Window::Record(records, _, row)) => row
            .checked_sub(1)
            .and_then(|field| records.fields.get(field))
            .map_or("Name", |setting| setting.label),
        Some(Window::Lines(label, ..)) => label,
        _ => "",
    }
}

pub(super) fn help(window: Option<&Window>) -> &'static str {
    match window {
        Some(Window::Records(..)) => {
            "Enter edits the highlighted entry. Ins adds one, F5 copies the highlighted entry, \
             and Del removes it. An entry still in use elsewhere cannot be removed."
        }
        Some(Window::Record(..) | Window::Archiver(..)) => {
            "Enter edits a value; the first row renames the entry. Del restores the default."
        }
        Some(Window::Areas(..)) => {
            "Enter edits an area or division. Ins adds an area or division after the highlighted \
             row (inside a division when its first row is highlighted), F5 copies an area, and \
             Del removes it; removing a division keeps its areas. [ and ] (or Ctrl+Up and \
             Ctrl+Down) move the highlighted row. A copied message area gets its own message \
             base and no EchoMail tag."
        }
        Some(Window::Division(..)) => {
            "A division groups areas under one name. Its access, display file, and description \
             apply when callers browse the area list."
        }
        Some(Window::Archivers(_)) => {
            "Archivers pack and unpack offline-reader packets and file attaches. They are saved \
             to the archiver file named under File Options > Offline reader."
        }
        Some(Window::Lines(..)) => {
            "Enter edits an entry. Ins adds one at the end and Del removes it. [ and ] (or \
             Ctrl+Up and Ctrl+Down) move the highlighted entry."
        }
        Some(Window::Doors(_)) => {
            "Door profiles name the programs that menus run with Xtern_Run (@name) and that \
             the Leaving and Returning display files can call. Enter edits a door, Ins adds \
             one, and Del removes it with its shared-data and FOSSIL lines. A door still used \
             by a menu cannot be removed."
        }
        Some(Window::Door(..)) => {
            "Enter edits a value. Changing the mode offers only the drop files that mode \
             supports; dosbox adds the DOS directory, COM port, DOS command, and FOSSIL rows. \
             Del clears the arguments, shared data, or FOSSIL driver."
        }
        Some(Window::Events(_)) => crate::events::HELP,
        Some(Window::Links(_)) => {
            "Enter sets the AreaFix password. p sets/clears the packet password, g edits access \
             groups, f sets delivery flavour, and a toggles auto-create. Ins adds a link; x \
             removes it with its subscriptions. Passwords are never shown; saved SQLite changes \
             need no restart."
        }
        Some(Window::Squish(_)) => {
            "Edit one `squish.cfg` statement per row. Existing comments and sidecar files are \
             retained; every edit is checked by the Squish parser before it is staged. Password \
             statements are masked."
        }
        Some(Window::BinkpPeers(_)) => {
            "Ins adds a peer; enter its FTN address and host:port, or - for inbound-only pickup. \
             A new peer starts UNSECURED; p sets its masked session password, and clearing it \
             makes it UNSECURED again. Enter edits the address and endpoint. \
             The session password is separate from packet and AreaFix passwords. Dial-out peers \
             are polled explicitly with imp-tools binkp; the listener accepts incoming sessions. Restart \
             impd after saving."
        }
        Some(Window::Subscriptions(_)) => {
            "AreaFix lists are requested from configured uplinks and cached in SQLite. \
             Enter or Space stages a subscription toggle; save confirms changes and queues only \
             changed commands. Esc discards staged subscription changes. F5 refreshes lists; \
             cached areas remain usable while a request is pending or has failed."
        }
        Some(Window::Check(_)) => {
            "Errors and warnings from the same checks as impctl config check. Parser text is \
             hidden because it may contain credentials."
        }
        _ => {
            "Up/Down or a letter selects, Enter opens, and Esc goes back. Leaving a changed \
             section asks whether to save. Saved control files take effect when impd restarts."
        }
    }
}

fn draw_dialog(frame: &mut Frame<'_>, dialog: &Dialog) {
    let (title, lines, selected): (&str, Vec<String>, Option<usize>) = match dialog {
        Dialog::Input {
            title,
            text,
            secret,
            target,
        } => {
            let shown = if *secret
                || matches!(target, Target::SquishLine(_)) && crate::squish::password_line(text)
            {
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

/// Formats a check row, showing files under the configuration directory by relative path.
pub(crate) fn diagnostic_line(diagnostic: &Diagnostic, base: &Path) -> String {
    let kind = match diagnostic.severity {
        Severity::Info => "Ignored",
        Severity::Warning => "Warning",
        Severity::Error => "Error",
    };
    let at = &diagnostic.location;
    let file = at.file.strip_prefix(base).unwrap_or(&at.file);
    let location = printable(&format!("{}:{}:{}", file.display(), at.line, at.column));
    if References::is_safe_message(&diagnostic.message) {
        format!("{kind} {location}: {}", diagnostic.message)
    } else {
        format!("{kind} {location}")
    }
}

pub(crate) fn printable(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

/// Keeps the end of `text`, marking a cut with `…`, so it fits in `room` columns.
fn tail(text: &str, room: usize) -> String {
    let len = text.chars().count();
    if len <= room {
        return text.to_owned();
    }
    let keep = room.saturating_sub(1);
    let mut cut: String = text.chars().skip(len - keep).collect();
    cut.insert(0, '…');
    cut
}
