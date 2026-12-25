//! Door profiles and scheduled events.

use anyhow::Context as _;
use imp_config::MaxCtlSettings;

use crate::doors::{self, Door, Field};
use crate::events::Events;

use super::{Action, App, Dialog, Target, Window, input, printable};

impl App {
    /// Opens the events file the first time its window is shown.
    pub(super) fn open_events(&mut self) -> bool {
        if self.events.is_some() {
            return true;
        }
        let Some(draft) = &self.draft else {
            return true;
        };
        match Events::open(&draft.config) {
            Ok(events) => {
                self.events = Some(events);
                true
            }
            Err(error) => {
                self.status = printable(&format!("{error:#}"));
                false
            }
        }
    }

    pub(super) fn doors(&self) -> Vec<Door> {
        self.draft.as_ref().map_or_default(doors::list)
    }

    fn door_field(&self, index: usize, row: usize) -> Option<(Door, Field)> {
        let door = self.doors().into_iter().nth(index)?;
        let field = *door.fields().get(row)?;
        Some((door, field))
    }

    pub(super) fn door_rows(&self, window: &Window) -> Vec<String> {
        match window {
            Window::Doors(_) => {
                let doors = self.doors();
                let width = doors.iter().map(|door| door.name.len()).max().unwrap_or(0);
                doors
                    .iter()
                    .map(|door| {
                        format!(
                            "{:<width$}  {:<6}  {}",
                            printable(&door.name),
                            door.mode,
                            printable(&door.program)
                        )
                    })
                    .collect()
            }
            Window::Door(index, _) => {
                let Some(door) = self.doors().into_iter().nth(*index) else {
                    return Vec::new();
                };
                let fields = door.fields();
                let width = fields
                    .iter()
                    .map(|field| field.label().len())
                    .max()
                    .unwrap_or(0);
                fields
                    .iter()
                    .map(|&field| {
                        let value = door.get(field);
                        let value = if value.is_empty() {
                            "(none)".into()
                        } else {
                            printable(&value)
                        };
                        format!("{:<width$}  {value}", field.label())
                    })
                    .collect()
            }
            Window::Events(_) => self
                .events
                .as_ref()
                .map_or_default(Events::list)
                .iter()
                .map(|line| printable(line))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub(super) fn door_labels(&self, index: usize) -> Vec<String> {
        self.door_field(index, 0)
            .map_or_default(|(door, _)| door.fields())
            .iter()
            .map(|field| field.label().into())
            .collect()
    }

    pub(super) fn door_title(&self, window: &Window) -> String {
        match window {
            Window::Door(index, _) => format!(
                "Door: {}",
                self.doors()
                    .get(*index)
                    .map_or_default(|door| printable(&door.name))
            ),
            Window::Events(_) => "Scheduled Events".into(),
            _ => "Door Profiles".into(),
        }
    }

    /// The dialog Enter opens in a door or the event list.
    pub(super) fn door_input(&self) -> Option<Dialog> {
        match self.stack.last()? {
            Window::Door(index, row) => {
                let (door, field) = self.door_field(*index, *row)?;
                let target = || Target::DoorField(*index, field);
                let pick = |options: Vec<String>, chosen| Dialog::Pick {
                    title: field.label().into(),
                    cursor: options
                        .iter()
                        .position(|option| *option == door.get(field))
                        .unwrap_or(0),
                    options,
                    chosen,
                    target: target(),
                };
                Some(match field {
                    Field::Mode => pick(doors::MODES.map(String::from).to_vec(), None),
                    Field::Drop => pick(
                        doors::drops(&door.mode)
                            .iter()
                            .map(|&drop| drop.into())
                            .collect(),
                        None,
                    ),
                    Field::Share => pick(
                        doors::SHARED.map(String::from).to_vec(),
                        Some(
                            doors::SHARED
                                .iter()
                                .map(|field| door.share.iter().any(|shared| shared == field))
                                .collect(),
                        ),
                    ),
                    _ => input(field.label(), door.get(field), target()),
                })
            }
            Window::Events(row) => {
                let text = self.events.as_ref()?.list().get(*row)?.clone();
                Some(input("Event", text, Target::Event(Some(*row))))
            }
            _ => None,
        }
    }

    pub(super) fn door_add(&self) -> Option<Dialog> {
        match self.stack.last()? {
            Window::Doors(_) => Some(input("New door name", String::new(), Target::NewDoor)),
            Window::Events(_) => Some(input("New event", String::new(), Target::Event(None))),
            _ => None,
        }
    }

    pub(super) fn door_delete(&mut self) -> Option<(String, Action)> {
        match *self.stack.last()? {
            Window::Doors(row) => {
                let door = self.doors().into_iter().nth(row)?;
                Some((
                    format!("Delete door {}?", printable(&door.name)),
                    Action::DeleteDoor(row),
                ))
            }
            Window::Door(index, row) => {
                let (_, field) = self.door_field(index, row)?;
                if matches!(field, Field::Fossil | Field::Args | Field::Share) {
                    self.set_door(index, field, "");
                }
                None
            }
            Window::Events(row) if row < self.events.as_ref()?.list().len() => {
                Some(("Delete this event?".into(), Action::DeleteEvent(row)))
            }
            _ => None,
        }
    }

    pub(super) fn door_confirm(&mut self, action: Action) {
        match action {
            Action::DeleteDoor(index) => {
                self.apply(|draft, control| {
                    let door = doors::list(draft)
                        .into_iter()
                        .nth(index)
                        .context("That door no longer exists")?;
                    door.delete(draft, control)
                });
            }
            Action::DeleteEvent(row) => {
                self.set_event(Some(row), None);
            }
            _ => {}
        }
    }

    fn set_door(&mut self, index: usize, field: Field, value: &str) -> bool {
        self.apply(|draft, control| {
            let old = doors::list(draft)
                .into_iter()
                .nth(index)
                .context("That door no longer exists")?;
            let mut door = old.clone();
            door.set(field, value)?;
            door.save(draft, control, Some(&old))
        })
    }

    fn set_event(&mut self, row: Option<usize>, value: Option<&str>) -> bool {
        let (Some(draft), Some(events)) = (&self.draft, &mut self.events) else {
            return false;
        };
        let changed = MaxCtlSettings::parse(&draft.config)
            .map_err(|error| anyhow::anyhow!("Check control settings at {}", error.location))
            .and_then(|settings| events.set(row, value, &settings));
        match changed {
            Ok(()) => true,
            Err(error) => {
                self.status = printable(&error.to_string());
                false
            }
        }
    }

    /// Applies a door or event input or pick.
    pub(super) fn commit_door(&mut self, text: &str, target: &Target) -> bool {
        match target {
            Target::NewDoor => {
                if text.is_empty() {
                    self.status = "A name is required.".into();
                    return false;
                }
                self.dialog = Some(input(
                    "Program to run",
                    String::new(),
                    Target::NewDoorProgram(text.to_owned()),
                ));
                true
            }
            Target::NewDoorProgram(name) => {
                let mut row = 0;
                let added = self.apply(|draft, control| {
                    row = doors::list(draft).len();
                    Door::new(name, text).save(draft, control, None)
                });
                if added && let Some(window) = self.stack.last_mut() {
                    *super::cursor(window) = row;
                }
                added
            }
            Target::DoorField(index, field) => self.set_door(*index, *field, text),
            Target::Event(row) => {
                if text.is_empty() {
                    self.status = "A value is required; F1 in the list explains the format.".into();
                    return false;
                }
                let added = self.set_event(*row, Some(text));
                let last = self
                    .events
                    .as_ref()
                    .map_or(0, |events| events.list().len().saturating_sub(1));
                if added
                    && row.is_none()
                    && let Some(window) = self.stack.last_mut()
                {
                    *super::cursor(window) = last;
                }
                added
            }
            _ => false,
        }
    }
}
