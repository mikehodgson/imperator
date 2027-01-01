//! Record lists: named blocks, area lists with divisions, and archivers.

use crate::archivers::{self, Archivers};
use crate::blocks::{Add, DIVISION_FIELDS, What};

use super::{Action, App, Dialog, Target, Window, input, printable};

impl App {
    /// Opens the archiver file the first time its window is shown.
    pub(super) fn open_archivers(&mut self) -> bool {
        if self.archivers.is_some() {
            return true;
        }
        let Some(draft) = &self.draft else {
            return true;
        };
        match Archivers::open(&draft.config) {
            Ok(archivers) => {
                self.archivers = Some(archivers);
                true
            }
            Err(error) => {
                self.status = printable(&format!("{error:#}"));
                false
            }
        }
    }

    /// The window that Enter opens from a record list.
    pub(super) fn open_record(&self) -> Option<Window> {
        let draft = self.draft.as_ref()?;
        match self.stack.last()? {
            Window::Records(records, row) => (*row < draft.blocks(records.kind).len())
                .then_some(Window::Record(records, *row, 0)),
            Window::Areas(records, row) => match draft.entries(records.kind).get(*row)?.what {
                What::Area(index) => Some(Window::Record(records, index, 0)),
                What::Begin => Some(Window::Division(records, *row, 0)),
                What::End => None,
            },
            Window::Archivers(row) => {
                (*row < self.archivers.as_ref()?.names().len()).then_some(Window::Archiver(*row, 0))
            }
            Window::Doors(row) => (*row < self.doors().len()).then_some(Window::Door(*row, 0)),
            _ => None,
        }
    }

    /// The input dialog Enter opens on a record's name or a field that is
    /// not a typed setting.
    pub(super) fn record_input(&self) -> Option<Dialog> {
        let draft = self.draft.as_ref()?;
        match self.stack.last()? {
            Window::Record(records, index, 0) => Some(input(
                format!("Rename {}", records.noun),
                draft.blocks(records.kind).get(*index)?.clone(),
                Target::Rename(records, *index),
            )),
            Window::Division(records, entry, field) => Some(input(
                DIVISION_FIELDS.get(*field)?.to_owned(),
                draft.division(records.kind, *entry)?.get(*field)?.clone(),
                Target::DivisionField(records, *entry, *field),
            )),
            Window::Archiver(index, row) => {
                let archivers = self.archivers.as_ref()?;
                Some(match row.checked_sub(1) {
                    None => input(
                        "Rename archiver",
                        archivers.names().get(*index)?.clone(),
                        Target::RenameArchiver(*index),
                    ),
                    Some(field) => {
                        let (keyword, label, _) = archivers::FIELDS.get(field)?;
                        input(
                            *label,
                            archivers.value(*index, keyword).unwrap_or_default(),
                            Target::ArchiverField(*index, keyword),
                        )
                    }
                })
            }
            _ => self.door_input(),
        }
    }

    pub(super) fn add_record(&mut self) {
        self.dialog = match self.stack.last() {
            Some(Window::Records(records, _)) => Some(input(
                format!("New {} name", records.noun),
                String::new(),
                Target::NewBlock(records, None, false),
            )),
            Some(Window::Areas(records, row)) => {
                let row = self
                    .draft
                    .as_ref()
                    .is_some_and(|draft| *row < draft.entries(records.kind).len())
                    .then_some(*row);
                Some(Dialog::Pick {
                    title: "Add".into(),
                    options: vec!["Area".into(), "Division".into()],
                    cursor: 0,
                    chosen: None,
                    target: Target::AddEntry(records, row),
                })
            }
            Some(Window::Archivers(_)) => Some(input(
                "New archiver name",
                String::new(),
                Target::NewArchiver(None, false),
            )),
            _ => self.door_add(),
        };
    }

    pub(super) fn copy(&mut self) {
        let Some(draft) = &self.draft else { return };
        self.dialog = match self.stack.last() {
            Some(Window::Records(records, row)) => {
                draft.blocks(records.kind).get(*row).map(|name| {
                    input(
                        format!("Copy {} as", printable(name)),
                        String::new(),
                        Target::NewBlock(records, Some(*row), true),
                    )
                })
            }
            Some(Window::Areas(records, row)) => draft
                .entries(records.kind)
                .get(*row)
                .filter(|entry| matches!(entry.what, What::Area(_)))
                .map(|entry| {
                    input(
                        format!("Copy {} as", printable(&entry.name)),
                        String::new(),
                        Target::NewEntry(records, Some(*row), Add::Copy),
                    )
                }),
            Some(Window::Archivers(row)) => self
                .archivers
                .as_ref()
                .and_then(|archivers| archivers.names().get(*row).cloned())
                .map(|name| {
                    input(
                        format!("Copy {} as", printable(&name)),
                        String::new(),
                        Target::NewArchiver(Some(*row), true),
                    )
                }),
            _ => None,
        };
    }

    pub(super) fn delete_record(&mut self) -> Option<(String, Action)> {
        let draft = self.draft.as_ref()?;
        match self.stack.last()? {
            Window::Records(records, row) => {
                let name = draft.blocks(records.kind).get(*row)?.clone();
                Some((
                    format!("Delete {} {}?", records.noun, printable(&name)),
                    Action::DeleteBlock(records, *row),
                ))
            }
            Window::Areas(records, row) => {
                let entry = draft.entries(records.kind).get(*row)?.clone();
                let message = match entry.what {
                    What::Area(_) => format!("Delete area {}?", printable(&entry.name)),
                    _ => format!(
                        "Remove division {}? Its areas move up a level.",
                        printable(&entry.name)
                    ),
                };
                Some((message, Action::DeleteEntry(records, *row)))
            }
            Window::Archivers(row) => {
                let name = self.archivers.as_ref()?.names().get(*row)?.clone();
                Some((
                    format!("Delete archiver {}?", printable(&name)),
                    Action::DeleteArchiver(*row),
                ))
            }
            Window::Archiver(index, row) if *row > 0 => {
                let (keyword, ..) = archivers::FIELDS.get(row - 1)?;
                let (index, keyword) = (*index, *keyword);
                self.archive(|archivers| archivers.set(index, keyword, None));
                None
            }
            _ => self.door_delete(),
        }
    }

    pub(super) fn confirm_record(&mut self, action: Action) {
        match action {
            Action::DeleteBlock(records, index) => {
                self.apply(|draft, control| draft.delete_block(control, records.kind, index));
            }
            Action::DeleteEntry(records, row) => {
                self.apply(|draft, control| draft.delete_entry(control, records.kind, row));
            }
            Action::DeleteArchiver(index) => {
                self.archive(|archivers| archivers.delete(index));
            }
            Action::DeleteLine(..)
            | Action::ClearPassword(_)
            | Action::RemoveLink(_)
            | Action::DeleteSquishLine(_)
            | Action::DeleteBinkpPeer(_)
            | Action::DeleteSubscription(_)
            | Action::DeleteDoor(_)
            | Action::DeleteEvent(_) => {}
        }
    }

    fn archive(&mut self, change: impl FnOnce(&mut Archivers) -> anyhow::Result<()>) -> bool {
        let Some(archivers) = &mut self.archivers else {
            return false;
        };
        match change(archivers) {
            Ok(()) => true,
            Err(error) => {
                self.status = printable(&error.to_string());
                false
            }
        }
    }

    /// Applies a record input; on success the cursor follows the record.
    pub(super) fn commit_record(&mut self, text: &str, target: &Target) -> bool {
        let mut row = None;
        let done = match *target {
            Target::NewBlock(records, from, copy) => self.apply(|draft, control| {
                row = Some(draft.add_block(control, records.kind, text, from, copy)?);
                Ok(())
            }),
            Target::Rename(records, index) => {
                self.apply(|draft, control| draft.rename_block(control, records.kind, index, text))
            }
            Target::NewEntry(records, at, how) => self.apply(|draft, control| {
                row = Some(draft.add_entry(control, records.kind, at, text, how)?);
                Ok(())
            }),
            Target::DivisionField(records, entry, field) => self.apply(|draft, control| {
                draft.set_division(control, records.kind, entry, field, text)
            }),
            Target::NewArchiver(from, copy) => self.archive(|archivers| {
                row = Some(archivers.add(text, from, copy)?);
                Ok(())
            }),
            Target::RenameArchiver(index) => {
                self.archive(|archivers| archivers.rename(index, text))
            }
            Target::ArchiverField(index, keyword) => self.archive(|archivers| {
                archivers.set(index, keyword, Some(text).filter(|text| !text.is_empty()))
            }),
            _ => false,
        };
        if let (Some(row), Some(window)) = (row, self.stack.last_mut()) {
            *super::cursor(window) = row;
        }
        done
    }

    /// Moves an area-list row or a list line up or down.
    pub(super) fn move_entry(&mut self, up: bool) {
        let mut moved = 0;
        let changed = match self.stack.last() {
            Some(&Window::Areas(records, row)) => self.apply(|draft, control| {
                moved = draft.move_entry(control, records.kind, row, up)?;
                Ok(())
            }),
            Some(&Window::Lines(_, setting, scope, row)) => self.apply(|draft, control| {
                moved = draft.move_line(control, setting, &scope, row, up)?;
                Ok(())
            }),
            _ => return,
        };
        if changed && let Some(window) = self.stack.last_mut() {
            *super::cursor(window) = moved;
        }
    }
}
